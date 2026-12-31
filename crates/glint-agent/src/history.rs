//! Past conversations: Claude Code keeps every session of a project as a JSONL
//! transcript under `~/.claude/projects/<the project path, dashed>/`. This
//! lists them (title, when) and loads one into a [`Thread`], so a chat can be
//! reopened and continued with `--resume`. For a list of chats it also
//! filters by title ([`title_matches`]) and renames a chat the way Claude Code's `/rename` does
//! ([`rename`]).

use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

use glint_platform::Platform;
use serde_json::Value;

use crate::agent::Agent;
use crate::attachment::{self, Attachment, AttachmentKind};
use crate::goal::GoalRecord;
use crate::paths;
use crate::protocol::{self, Incoming, UserBlock};
use crate::thread::{EntryKind, Thread};
use crate::workflow::TaskEnded;

/// A recorded session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionSummary {
    pub id: String,
    /// Its name, else the first thing the person asked.
    pub title: String,
    pub modified: SystemTime,
    /// Claude Code's transcript; for Codex, the file it keeps the thread in
    /// (which only Codex reads).
    pub path: PathBuf,
    /// Whose session it is.
    pub agent: Agent,
    /// The folder the chat worked in: the project's, or a linked worktree of its
    /// repository (empty when listed straight from a transcript folder).
    pub folder: PathBuf,
    /// For a chat of a linked worktree, its branch (or short commit), which Past
    /// Chats shows after the title; `None` for the project folder's own chats.
    pub branch: Option<String>,
    /// The profile whose account recorded it, by id; `None`: the agent's default profile. Opened
    /// again, it resumes with that profile.
    pub profile: Option<String>,
    /// The name of the other machine the chat works on ("Home PC"). Its agent's transcript is
    /// there: `path` is then Glint's own record of the chat, and `id` that record's
    /// ([`crate::remote_chat`]).
    pub machine: Option<String>,
}

/// A folder whose chats Past Chats lists: the project's, or one of the linked worktrees of its
/// repository, whoever made it (Glint, Claude Code's `--worktree`, Codex, `git worktree add` by
/// hand).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatFolder {
    /// The folder agents were started in.
    pub path: PathBuf,
    /// The worktree's branch, or its short commit when it is detached; `None`
    /// for the project folder.
    pub branch: Option<String>,
}

impl ChatFolder {
    /// The project's own folder.
    pub fn project(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
            branch: None,
        }
    }

    /// A linked worktree on `branch`.
    pub fn worktree(path: &Path, branch: &str) -> Self {
        Self {
            path: path.to_path_buf(),
            branch: Some(branch.to_string()),
        }
    }
}

/// `summaries` of `folder`, each knowing it.
pub(crate) fn in_folder(
    summaries: impl IntoIterator<Item = SessionSummary>,
    folder: &ChatFolder,
) -> impl Iterator<Item = SessionSummary> {
    summaries.into_iter().map(move |mut summary| {
        summary.folder = folder.path.clone();
        summary.branch = folder.branch.clone();
        summary
    })
}

/// The chats of several folders together: newest first, each once, at most
/// `limit`.
pub(crate) fn newest_first(mut all: Vec<SessionSummary>, limit: usize) -> Vec<SessionSummary> {
    all.sort_by_key(|summary| std::cmp::Reverse(summary.modified));
    let mut seen = std::collections::HashSet::new();
    all.retain(|summary| seen.insert((summary.agent, summary.id.clone())));
    all.truncate(limit);
    all
}

/// The directory of `cwd`'s transcripts: every character of the path that is
/// not a letter or a digit becomes `-` (`/Users/me/proj` is `-Users-me-proj`,
/// `C:\Users\me\proj` is `C--Users-me-proj`).
pub fn project_dir(cwd: &Path) -> Option<PathBuf> {
    let encoded = project_name(&cwd.display().to_string(), Platform::native());
    Some(crate::profile::config_dir()?.join("projects").join(encoded))
}

/// The name of the folder Claude Code keeps the transcripts of the project at
/// `cwd` in, on `platform`.
fn project_name(cwd: &str, platform: Platform) -> String {
    // The CLI names the folder after the working folder it was started in,
    // which is never the `\\?\C:\…` form a canonical Windows path has: with
    // the prefix left on, the name would start with `----` and match nothing.
    paths::strip_verbatim(cwd, platform)
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// How much of a transcript's start and end is read to find its title.
const HEAD: u64 = 256 * 1024;
const TAIL: u64 = 128 * 1024;

/// Whether a chat titled `title` is found by `query`: every word of the query
/// appears in the title, in any order and case.
pub fn title_matches(title: &str, query: &str) -> bool {
    let title = title.to_lowercase();
    query
        .split_whitespace()
        .all(|word| title.contains(&word.to_lowercase()))
}

/// Names a chat, as Claude Code's `/rename` does: a `custom-title` line at the
/// end of its transcript, which [`list`] (and the CLI) take as its title from
/// then on. The transcript keeps its time: a new name is no new message, and the lists put
/// a chat by it.
pub fn rename(summary: &SessionSummary, title: &str) -> std::io::Result<()> {
    let title = title.trim();
    if title.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "a chat needs a name",
        ));
    }
    let line = serde_json::json!({
        "type": "custom-title",
        "customTitle": title,
        "sessionId": summary.id,
    })
    .to_string();
    let mut file = OpenOptions::new()
        .read(true)
        .append(true)
        .open(&summary.path)?;
    // A transcript cut off mid-line keeps its last line apart from ours.
    let metadata = file.metadata()?;
    let length = metadata.len();
    let mut last = *b"\n";
    if length > 0 {
        file.seek(SeekFrom::Start(length - 1))?;
        file.read_exact(&mut last)?;
    }
    let separator = if last[0] == b'\n' { "" } else { "\n" };
    // Not `use Write`: its `by_ref` would clash with `Read`'s below.
    std::io::Write::write_all(&mut file, format!("{separator}{line}\n").as_bytes())?;
    // The name is kept whether or not the file system takes the time back.
    if let Ok(modified) = metadata.modified() {
        file.set_modified(modified).ok();
    }
    Ok(())
}

/// The sessions recorded for `cwd`, newest first, at most `limit`.
pub fn list(cwd: &Path, limit: usize) -> Vec<SessionSummary> {
    list_folders(&[ChatFolder::project(cwd)], limit)
}

/// The sessions recorded for each of `folders` (the project and its linked
/// worktrees), newest first, at most `limit`, each knowing its folder.
pub fn list_folders(folders: &[ChatFolder], limit: usize) -> Vec<SessionSummary> {
    crate::profile::config_dir()
        .map(|dir| list_folders_under(&dir.join("projects"), folders, limit))
        .unwrap_or_default()
}

/// The sessions of each of `folders` that the default profile and each Claude Code profile of
/// `profiles` recorded, newest first, at most `limit`: each knows its profile, which opening it
/// resumes with. A profile of another agent is passed over.
pub fn list_folders_of(
    profiles: &[crate::Profile],
    folders: &[ChatFolder],
    limit: usize,
) -> Vec<SessionSummary> {
    let mut all = list_folders(folders, limit);
    for profile in profiles.iter().filter(|p| p.agent == Agent::Claude) {
        let mut listed = list_folders_under(&profile.folder.join("projects"), folders, limit);
        for summary in &mut listed {
            summary.profile = Some(profile.id.clone());
        }
        all.extend(listed);
    }
    newest_first(all, limit)
}

/// The directory of `cwd`'s transcripts in `profile`'s folder ([`project_dir`] for the default
/// profile).
pub fn project_dir_of(profile: Option<&crate::Profile>, cwd: &Path) -> Option<PathBuf> {
    match profile {
        None => project_dir(cwd),
        Some(profile) => {
            let encoded = project_name(&cwd.display().to_string(), Platform::native());
            Some(profile.folder.join("projects").join(encoded))
        }
    }
}

/// [`list_folders`] with Claude Code's folder of projects at `projects`.
fn list_folders_under(
    projects: &Path,
    folders: &[ChatFolder],
    limit: usize,
) -> Vec<SessionSummary> {
    let all = folders
        .iter()
        .flat_map(|folder| {
            let name = project_name(&folder.path.display().to_string(), Platform::native());
            in_folder(list_in(&projects.join(name), limit), folder)
        })
        .collect();
    newest_first(all, limit)
}

/// What [`transcripts`] found.
#[derive(Debug, Default)]
pub struct EveryTranscript {
    /// The transcripts, newest first, each knowing its folder.
    pub sessions: Vec<SessionSummary>,
    /// Every folder's transcripts were looked at: none could not be read (a folder that has none is
    /// no failure). Only then do [`Self::sessions`] name every Claude Code chat of the folders, so
    /// that the text Glint kept of a chat they leave out may go.
    pub whole: bool,
}

/// Every transcript of `folders` (the project and its linked worktrees), newest first, each knowing
/// its folder, found without reading a line of them: search reads the text of every chat of a
/// project, not only of the newest the lists show, and reads each again only when its file changed.
/// The titles are empty: [`crate::search`] reads a chat's title with its text.
pub fn transcripts(folders: &[ChatFolder]) -> EveryTranscript {
    crate::profile::config_dir()
        .map(|dir| transcripts_under(&dir.join("projects"), folders))
        .unwrap_or_default()
}

/// [`transcripts`] with Claude Code's folder of projects at `projects`.
pub(crate) fn transcripts_under(projects: &Path, folders: &[ChatFolder]) -> EveryTranscript {
    let mut all: Vec<SessionSummary> = Vec::new();
    let mut whole = true;
    for folder in folders {
        let name = project_name(&folder.path.display().to_string(), Platform::native());
        let dir = projects.join(name);
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            // No folder of transcripts: Claude Code has no chat there.
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                log::debug!(
                    "could not look at the transcripts in {}: {error}",
                    dir.display()
                );
                whole = false;
                continue;
            }
        };
        let mut found = Vec::new();
        for entry in entries {
            // A transcript that cannot be looked at may be there.
            let Ok(entry) = entry else {
                whole = false;
                continue;
            };
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "jsonl") {
                continue;
            }
            let Ok(modified) = entry.metadata().and_then(|metadata| metadata.modified()) else {
                whole = false;
                continue;
            };
            // A name that is not text names no chat Glint knows.
            let Some(id) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            found.push(SessionSummary {
                id: id.to_string(),
                title: String::new(),
                modified,
                path,
                agent: Agent::Claude,
                folder: PathBuf::new(),
                branch: None,
                profile: None,
                machine: None,
            });
        }
        all.extend(in_folder(found, folder));
    }
    all.sort_by_key(|summary| std::cmp::Reverse(summary.modified));
    let mut seen = std::collections::HashSet::new();
    all.retain(|summary| seen.insert(summary.id.clone()));
    EveryTranscript {
        sessions: all,
        whole,
    }
}

/// The sessions in a transcript directory, newest first.
pub fn list_in(dir: &Path, limit: usize) -> Vec<SessionSummary> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let is_transcript = path.extension().is_some_and(|ext| ext == "jsonl");
            let modified = entry.metadata().ok()?.modified().ok()?;
            is_transcript.then_some((modified, path))
        })
        .collect();
    files.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    files
        .into_iter()
        .filter_map(|(modified, path)| {
            let id = path.file_stem()?.to_str()?.to_string();
            let title = title(&path)?;
            Some(SessionSummary {
                id,
                title,
                modified,
                path,
                agent: Agent::Claude,
                folder: PathBuf::new(),
                branch: None,
                profile: None,
                machine: None,
            })
        })
        .take(limit)
        .collect()
}

fn text_of(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter(|part| part.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// What a person typed, if this transcript line is that.
fn prompt_of(line: &Value) -> Option<String> {
    if line.get("type").and_then(Value::as_str) != Some("user")
        || line.get("isMeta").and_then(Value::as_bool) == Some(true)
        || line.get("isSidechain").and_then(Value::as_bool) == Some(true)
        || line.get("isCompactSummary").and_then(Value::as_bool) == Some(true)
        || line.get("toolUseResult").is_some()
    {
        return None;
    }
    let text = text_of(line.get("message")?.get("content"));
    // Not the skill that went with them.
    let text = crate::skills::words(text.trim());
    (!text.is_empty() && !text.starts_with('<') && !text.starts_with("Caveat:"))
        .then(|| text.to_string())
}

fn first_line(text: &str, max: usize) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    if line.chars().count() > max {
        let cut: String = line.chars().take(max - 1).collect();
        format!("{}…", cut.trim_end())
    } else {
        line.to_string()
    }
}

/// A transcript's title: the last name given to it, else its first prompt.
/// `None` for transcripts without a person's message (subagent sidechains,
/// empty sessions).
pub(crate) fn title(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut name = None;
    // Names are appended as the session goes: look at the end.
    if len > 0 {
        let start = len.saturating_sub(TAIL);
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut tail = Vec::new();
        if let Err(error) = file.by_ref().take(TAIL).read_to_end(&mut tail) {
            log::warn!("could not read: {error}");
        }
        let tail = String::from_utf8_lossy(&tail);
        for line in tail.lines().rev() {
            if !line.contains("\"custom-title\"")
                && !line.contains("\"ai-title\"")
                && !line.contains("\"summary\"")
            {
                continue;
            }
            let Ok(value) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let found = ["customTitle", "aiTitle", "summary"]
                .into_iter()
                .filter_map(|key| value.get(key).and_then(Value::as_str))
                .find(|title| !title.trim().is_empty());
            if let Some(found) = found {
                name = Some(first_line(found, 80));
                break;
            }
        }
    }
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut prompt = None;
    let mut read = 0u64;
    for line in BufReader::new(file.by_ref()).lines() {
        let Ok(line) = line else { break };
        read += line.len() as u64 + 1;
        if line.contains("\"type\":\"user\"")
            && let Ok(value) = serde_json::from_str::<Value>(&line)
            && let Some(text) = prompt_of(&value)
        {
            prompt = Some(first_line(&text, 80));
            break;
        }
        if read > HEAD {
            break;
        }
    }
    // A session nobody typed in is not a chat to reopen.
    let prompt = prompt?;
    Some(name.unwrap_or(prompt))
}

/// Where the pictures of a transcript's messages are written for the chat to
/// show: the transcript holds them as base64, the chat shows files.
fn picture_cache(transcript: &Path) -> PathBuf {
    let session = transcript
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "session".to_string());
    std::env::temp_dir()
        .join("glint-agent-history")
        .join(session)
}

/// The pictures a recorded message carries, each written to `cache` once
/// (`image-<n>.<ext>`, counting through the transcript with `count`).
fn recorded_pictures(message: &Value, cache: &Path, count: &mut usize) -> Vec<Attachment> {
    let Some(parts) = message.get("content").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut pictures = Vec::new();
    for part in parts {
        if part.get("type").and_then(Value::as_str) != Some("image") {
            continue;
        }
        let Some(source) = part.get("source") else {
            continue;
        };
        let data = source.get("data").and_then(Value::as_str);
        let extension = source
            .get("media_type")
            .and_then(Value::as_str)
            .and_then(attachment::image_extension);
        let (Some(data), Some(extension)) = (data, extension) else {
            continue;
        };
        *count += 1;
        let path = cache.join(format!("image-{count}.{extension}"));
        // Written by an earlier load: the same picture has the same length.
        let written = std::fs::metadata(&path)
            .is_ok_and(|file| file.len() == attachment::base64_len(data) as u64);
        if !written {
            let saved = attachment::base64_decode(data).and_then(|bytes| {
                std::fs::create_dir_all(cache).ok()?;
                std::fs::write(&path, bytes).ok()
            });
            if saved.is_none() {
                continue;
            }
        }
        pictures.push(Attachment {
            path,
            kind: AttachmentKind::Image,
        });
    }
    pictures
}

/// Loads a transcript into a thread (idle, nothing pending). What went with a
/// person's message comes back with it: its pictures (see [`picture_cache`])
/// and the files and folders referenced at its end.
pub fn load(path: &Path) -> std::io::Result<Thread> {
    read(path, true)
}

/// Reads a transcript into a thread, as [`load`] does; with `pictures`, the pictures of
/// the person's messages are written out for the chat to show them (search needs only the
/// text, and leaves them).
pub(crate) fn read(path: &Path, pictures: bool) -> std::io::Result<Thread> {
    let file = File::open(path)?;
    let mut thread = Thread::new();
    let now = Instant::now();
    let cache = picture_cache(path);
    let mut count = 0;
    // The CLI notes the session's running cost when a process ends; a
    // resumed session goes on counting from the last note.
    let mut session_cost = None;
    let mut goals = GoalLines::default();
    for line in BufReader::new(file).lines() {
        let line = line?;
        if line.contains("\"type\":\"cost-state\"") {
            if let Ok(value) = serde_json::from_str::<Value>(&line)
                && let Some(total) = value.get("totalCostUSD").and_then(Value::as_f64)
            {
                session_cost = Some(total);
            }
            continue;
        }
        // Where the conversation was compacted: the agent no longer has what is above it, as a live
        // chat shows it.
        if line.contains("\"compact_boundary\"") {
            if let Ok(value) = serde_json::from_str::<Value>(&line)
                && value.get("type").and_then(Value::as_str) == Some("system")
                && value.get("subtype").and_then(Value::as_str) == Some("compact_boundary")
                && value.get("isSidechain").and_then(Value::as_bool) != Some(true)
            {
                let metadata = value
                    .get("compactMetadata")
                    .or_else(|| value.get("compact_metadata"))
                    .unwrap_or(&Value::Null);
                let field = |camel: &str, snake: &str| {
                    metadata.get(camel).or_else(|| metadata.get(snake)).cloned()
                };
                thread.apply(
                    Incoming::Compacted(protocol::Compaction {
                        trigger: field("trigger", "trigger")
                            .and_then(|v| v.as_str().map(str::to_string)),
                        pre_tokens: field("preTokens", "pre_tokens").and_then(|v| v.as_u64()),
                    }),
                    now,
                );
            }
            continue;
        }
        // A background task's end: every one is queued here, one the person stopped only here.
        if line.contains("\"type\":\"queue-operation\"")
            && line.contains("<task-notification>")
            && let Ok(value) = serde_json::from_str::<Value>(&line)
            && value.get("type").and_then(Value::as_str) == Some("queue-operation")
        {
            if let Some(ended) = value
                .get("content")
                .and_then(Value::as_str)
                .and_then(TaskEnded::from_transcript)
            {
                thread.apply(Incoming::TaskEnded(ended), now);
            }
            continue;
        }
        // What became of the goal.
        if let Some((record, at)) = goals.read(&line) {
            thread.goal_recorded(record, at);
            continue;
        }
        // Skip the bulky bookkeeping lines without parsing them.
        if !line.contains("\"type\":\"user\"") && !line.contains("\"type\":\"assistant\"") {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if value.get("isSidechain").and_then(Value::as_bool) == Some(true)
            || value.get("isMeta").and_then(Value::as_bool) == Some(true)
        {
            continue;
        }
        // A compaction's summary opens from its notice.
        if value.get("isCompactSummary").and_then(Value::as_bool) == Some(true) {
            if let Some(message) = value.get("message") {
                let mut summary = protocol::user_message(message, None, None, false, false);
                summary.is_compact_summary = true;
                thread.apply(Incoming::User(summary), now);
            }
            continue;
        }
        let Some(message) = value.get("message") else {
            continue;
        };
        match value.get("type").and_then(Value::as_str) {
            Some("assistant") => {
                // API failures are recorded as synthetic messages: not a reply.
                if value.get("isApiErrorMessage").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                thread.apply(
                    Incoming::Assistant(protocol::assistant_message(message, None, None)),
                    now,
                );
            }
            Some("user") => {
                let mut user = protocol::user_message(
                    message,
                    value.get("toolUseResult").cloned(),
                    None,
                    false,
                    false,
                );
                if pictures {
                    user.attachments = recorded_pictures(message, &cache, &mut count);
                }
                // References are relative to where the session ran.
                if let Some(cwd) = value.get("cwd").and_then(Value::as_str) {
                    for block in &mut user.blocks {
                        if let UserBlock::Text(text) = block {
                            let (rest, files) = attachment::take_mentions(text, Path::new(cwd));
                            *text = rest;
                            user.attachments.extend(files);
                        }
                    }
                }
                let last = thread.last_entry();
                thread.apply(Incoming::User(user), now);
                // A message of the person's goes by its uuid in the record: the chat goes back to
                // it, and Claude Code puts its files back to it, by that.
                if let Some(entry) = thread.last_entry().filter(|entry| Some(*entry) != last)
                    && thread
                        .entries()
                        .last()
                        .is_some_and(|last| matches!(last.kind, EntryKind::User { .. }))
                    && let Some(uuid) = value.get("uuid").and_then(Value::as_str)
                {
                    thread.name_message(entry, uuid.to_string());
                }
            }
            _ => {}
        }
    }
    thread.loaded(now);
    thread.set_session_cost(session_cost);
    Ok(thread)
}

/// Finds the lines of a transcript that say what became of the goal.
#[derive(Default)]
struct GoalLines {
    /// The words of the API's error, when the last message is one.
    error: Option<String>,
}

impl GoalLines {
    /// What the next line of the transcript says of the goal, and when it was written.
    fn read(&mut self, line: &str) -> Option<(GoalRecord, SystemTime)> {
        let goal = line.contains("\"goal_status\"");
        let message = line.contains("\"type\":\"user\"") || line.contains("\"type\":\"assistant\"");
        let failed = message && line.contains("\"isApiErrorMessage\":true");
        if message && !failed {
            self.error = None;
        }
        if !goal && !failed {
            return None;
        }
        let value: Value = serde_json::from_str(line).ok()?;
        if value.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            return None;
        }
        match value.get("type").and_then(Value::as_str) {
            Some("assistant") if failed => {
                self.error = Some(text_of(value.pointer("/message/content")));
                None
            }
            Some("attachment") => {
                let record = GoalRecord::of(value.get("attachment")?, self.error.take())?;
                let at = value
                    .get("timestamp")
                    .and_then(Value::as_str)
                    .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                    .map_or_else(SystemTime::now, SystemTime::from);
                Some((record, at))
            }
            _ => None,
        }
    }
}

/// The last word of the transcript at `path` on the chat's goal (`None`: it has none).
pub(crate) fn last_goal(path: &Path) -> std::io::Result<Option<GoalRecord>> {
    let mut goals = GoalLines::default();
    let mut last = None;
    for line in BufReader::new(File::open(path)?).lines() {
        if let Some((record, _)) = goals.read(&line?) {
            last = Some(record);
        }
    }
    Ok(last)
}

/// The entry of the transcript at `path` that comes just before the message `uuid` (its
/// `parentUuid`), where a session that goes back to that message starts: `Ok(Some(None))` for the
/// session's first message, `Ok(None)` when the transcript does not have the message.
pub fn parent_of(path: &Path, uuid: &str) -> std::io::Result<Option<Option<String>>> {
    let file = File::open(path)?;
    let named = format!("\"uuid\":\"{uuid}\"");
    for line in BufReader::new(file).lines() {
        let line = line?;
        // Most lines are not the message: only one that names it is parsed.
        if uuid.is_empty() || !line.contains(&named) {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if value.get("uuid").and_then(Value::as_str) != Some(uuid) {
            continue;
        }
        let parent = value
            .get("parentUuid")
            .and_then(Value::as_str)
            .filter(|parent| !parent.is_empty())
            .map(str::to_string);
        return Ok(Some(parent));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thread::{EntryKind, ToolStatus};

    fn dir(name: &str) -> PathBuf {
        let dir = glint_platform::temp::run_dir(&format!("glint-agent-{name}"));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const SESSION: &str = r#"{"type":"file-history-snapshot","messageId":"x","snapshot":{}}
{"type":"user","isMeta":true,"message":{"role":"user","content":"<local-command-caveat>Caveat</local-command-caveat>"},"uuid":"u0"}
{"type":"user","message":{"role":"user","content":"Add a dark mode toggle\nto the settings page"},"uuid":"u1","sessionId":"s"}
{"type":"assistant","message":{"id":"m1","role":"assistant","content":[{"type":"thinking","thinking":"Find the theme code"}]},"uuid":"a1"}
{"type":"assistant","message":{"id":"m1","role":"assistant","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"rg -l Theme"}}]},"uuid":"a2"}
{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"app/layout.tsx"}]},"toolUseResult":{"stdout":"app/layout.tsx","stderr":""},"uuid":"u2"}
{"type":"assistant","isSidechain":true,"message":{"id":"side","role":"assistant","content":[{"type":"text","text":"subagent chatter"}]},"uuid":"a3"}
{"type":"assistant","message":{"id":"m2","role":"assistant","content":[{"type":"text","text":"Added a `ModeToggle`."}]},"uuid":"a4"}
{"type":"custom-title","customTitle":"Dark mode toggle","sessionId":"s"}
"#;

    /// A reopened chat names the person's messages by their uuids in the transcript and shows where
    /// the conversation was compacted; the entry before a message is its `parentUuid` (none for the
    /// first), and a message the transcript does not have is told apart.
    #[test]
    fn a_message_s_place_in_the_record() {
        let dir = dir("parent");
        let path = dir.join("s.jsonl");
        std::fs::write(
            &path,
            r#"{"type":"user","message":{"role":"user","content":"first"},"uuid":"u1","parentUuid":null,"sessionId":"s"}
{"type":"assistant","message":{"id":"m1","role":"assistant","content":[{"type":"text","text":"one"}]},"uuid":"a1","parentUuid":"u1"}
{"type":"system","subtype":"turn_duration","uuid":"d1","parentUuid":"a1"}
{"type":"user","message":{"role":"user","content":"second"},"uuid":"u2","parentUuid":"d1","sessionId":"s"}
{"type":"assistant","message":{"id":"m2","role":"assistant","content":[{"type":"text","text":"two"}]},"uuid":"a2","parentUuid":"u2"}
{"type":"system","subtype":"compact_boundary","content":"Conversation compacted","uuid":"c1","parentUuid":null,"logicalParentUuid":"a2"}
{"type":"user","isCompactSummary":true,"message":{"role":"user","content":"a summary"},"uuid":"u3","parentUuid":"c1"}
{"type":"user","message":{"role":"user","content":"third"},"uuid":"u4","parentUuid":"u3","sessionId":"s"}
"#,
        )
        .unwrap();
        assert_eq!(
            parent_of(&path, "u1").unwrap(),
            Some(None),
            "the first message"
        );
        assert_eq!(parent_of(&path, "u2").unwrap(), Some(Some("d1".into())));
        assert_eq!(parent_of(&path, "u4").unwrap(), Some(Some("u3".into())));
        assert_eq!(parent_of(&path, "u9").unwrap(), None, "not in it");
        parent_of(&dir.join("gone.jsonl"), "u1").unwrap_err();

        let thread = load(&path).unwrap();
        let messages: Vec<(&str, Option<&str>)> = thread
            .entries()
            .iter()
            .filter_map(|entry| match &entry.kind {
                EntryKind::User { text, .. } => {
                    Some((text.as_str(), thread.message_uuid(entry.id)))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            messages,
            [
                ("first", Some("u1")),
                ("second", Some("u2")),
                ("third", Some("u4"))
            ]
        );
        let notices: Vec<&str> = thread
            .entries()
            .iter()
            .filter_map(|entry| match &entry.kind {
                EntryKind::Notice { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(notices, ["Conversation compacted"]);
        let second = thread.entries()[2].id;
        let third = thread.entries().last().unwrap().id;
        assert!(thread.compacted_since(Some(second)));
        assert!(!thread.compacted_since(Some(third)));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Search reads every transcript of its folders, the newest first. One folder that cannot be
    /// looked at leaves the list not whole, so the text Glint kept of that folder's chats is not
    /// taken for deleted. A folder without chats is no failure.
    #[test]
    fn every_transcript_of_the_folders() {
        let root = dir("transcripts");
        let projects = root.join("projects");
        let [listed, empty, blocked] = ["listed", "empty", "blocked"].map(|name| root.join(name));
        let place = |folder: &Path| {
            let path = folder.display().to_string();
            projects.join(project_name(&path, Platform::native()))
        };
        std::fs::create_dir_all(place(&listed)).unwrap();
        for name in ["old.jsonl", "new.jsonl", "notes.txt"] {
            std::fs::write(place(&listed).join(name), "{}\n").unwrap();
        }
        let old = File::options()
            .write(true)
            .open(place(&listed).join("old.jsonl"));
        let an_hour_ago = SystemTime::now() - std::time::Duration::from_secs(3600);
        old.unwrap().set_modified(an_hour_ago).unwrap();
        // A file where the folder's own would be.
        std::fs::write(place(&blocked), "").unwrap();

        for (second, whole) in [(&empty, true), (&blocked, false)] {
            let folders = [ChatFolder::project(&listed), ChatFolder::project(second)];
            let every = transcripts_under(&projects, &folders);
            let found: Vec<(&str, &Path)> = every
                .sessions
                .iter()
                .map(|summary| (summary.id.as_str(), summary.folder.as_path()))
                .collect();
            assert_eq!(found, [("new", listed.as_path()), ("old", &listed)]);
            assert_eq!(every.whole, whole, "{}", second.display());
        }
        std::fs::remove_dir_all(&root).ok();
    }

    /// The folder Claude Code keeps a project's chats in, by the project's path.
    #[test]
    fn a_project_is_named_after_its_path() {
        let unix = "/Users/me/New Life/ide_2";
        for (path, platform, name) in [
            (unix, Platform::Mac, "-Users-me-New-Life-ide-2"),
            (unix, Platform::Linux, "-Users-me-New-Life-ide-2"),
            (
                r"C:\Users\me\New Life\ide_2",
                Platform::Windows,
                "C--Users-me-New-Life-ide-2",
            ),
            // The same folders, as `canonicalize` writes them.
            (
                r"\\?\C:\Users\me\New Life\ide_2",
                Platform::Windows,
                "C--Users-me-New-Life-ide-2",
            ),
            (
                r"\\?\UNC\server\share\proj",
                Platform::Windows,
                "--server-share-proj",
            ),
            (
                r"\\server\share\proj",
                Platform::Windows,
                "--server-share-proj",
            ),
        ] {
            assert_eq!(project_name(path, platform), name, "{path}");
        }
        let dir = project_dir(Path::new(unix)).unwrap();
        assert!(
            dir.ends_with("projects/-Users-me-New-Life-ide-2"),
            "{dir:?}"
        );
    }

    #[test]
    fn lists_sessions_newest_first_with_titles() {
        let dir = dir("list");
        std::fs::write(dir.join("aaa.jsonl"), SESSION).unwrap();
        // No name: the first prompt is the title.
        let unnamed: String = SESSION
            .lines()
            .filter(|line| !line.contains("custom-title"))
            .map(|line| format!("{line}\n"))
            .collect();
        std::fs::write(dir.join("bbb.jsonl"), unnamed).unwrap();
        // No person's message at all: not listed.
        std::fs::write(
            dir.join("ccc.jsonl"),
            "{\"type\":\"assistant\",\"isSidechain\":true,\"message\":{\"id\":\"x\",\"content\":[]}}\n",
        )
        .unwrap();
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        // Begun with a skill that Glint sent as text: named by the person's words, not by what went
        // with them.
        let skill = dir.join(".agents/skills/build");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(skill.join("SKILL.md"), "Compile it.").unwrap();
        let skills = crate::skills::read(&dir, None, true);
        let sent = skills[0].message("/build now", "now", true);
        let line = serde_json::json!({
            "type": "user", "uuid": "u1", "message": {"role": "user", "content": sent},
        });
        std::fs::write(dir.join("ddd.jsonl"), format!("{line}\n")).unwrap();
        let now = SystemTime::now();
        // Opened for writing: Windows changes a file's times only through a
        // handle that may write its attributes.
        let touch = |name: &str, at: SystemTime| {
            File::options()
                .write(true)
                .open(dir.join(name))
                .unwrap()
                .set_modified(at)
                .unwrap();
        };
        for (ago, name) in [(0, "bbb.jsonl"), (60, "aaa.jsonl"), (120, "ddd.jsonl")] {
            touch(name, now - std::time::Duration::from_secs(ago));
        }

        let sessions = list_in(&dir, 10);
        let titles: Vec<(&str, &str)> = sessions
            .iter()
            .map(|s| (s.id.as_str(), s.title.as_str()))
            .collect();
        assert_eq!(
            titles,
            [
                ("bbb", "Add a dark mode toggle"),
                ("aaa", "Dark mode toggle"),
                ("ddd", "/build now"),
            ]
        );
        assert_eq!(list_in(&dir, 1).len(), 1);
        assert!(list_in(&dir.join("missing"), 10).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn loads_a_transcript() {
        let dir = dir("load");
        let path = dir.join("s.jsonl");
        std::fs::write(&path, SESSION).unwrap();
        let mut thread = load(&path).unwrap();
        let kinds: Vec<&str> = thread
            .entries()
            .iter()
            .map(|entry| match &entry.kind {
                EntryKind::User { .. } => "user",
                EntryKind::Thinking { .. } => "thinking",
                EntryKind::Tool(_) => "tool",
                EntryKind::Text { .. } => "text",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["user", "thinking", "tool", "text"]);
        assert_eq!(thread.title(), Some("Add a dark mode toggle"));
        let tool = thread.tool("t1").unwrap();
        assert_eq!(tool.status, ToolStatus::Done);
        assert!(tool.duration.is_none(), "recorded steps have no timing");
        assert!(!thread.is_running());
        assert_eq!(thread.cost_usd(), 0.);
        // No note says what it cost, so its next turn shows the chat's price and none of its own.
        thread.push_user("go", Vec::new(), Instant::now());
        let result = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":10,"total_cost_usd":26.0}"#;
        thread.apply(crate::protocol::parse(result).unwrap(), Instant::now());
        let costs = |entry: &crate::Entry| match &entry.kind {
            EntryKind::TurnEnd(end) => Some((end.cost_usd, end.session_cost_usd)),
            _ => None,
        };
        let turns: Vec<_> = thread.entries().iter().filter_map(costs).collect();
        assert_eq!(turns, [(None, Some(26.))]);
        // It counts on from what its last note says it cost.
        let note =
            |cost: f64| serde_json::json!({"type": "cost-state", "totalCostUSD": cost}).to_string();
        std::fs::write(&path, format!("{SESSION}{}\n{}\n", note(12.5), note(25.75))).unwrap();
        assert_eq!(load(&path).unwrap().cost_usd(), 25.75);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn titles_match_every_word_of_a_query() {
        assert!(title_matches("Rename the config loader", ""));
        assert!(title_matches("Rename the config loader", "config"));
        assert!(title_matches("Rename the config loader", "LOADER rename"));
        assert!(!title_matches("Rename the config loader", "config keymap"));
        assert!(title_matches("Почини тесты", "тесты"));
    }

    #[test]
    fn a_renamed_chat_keeps_its_name() {
        let dir = dir("rename");
        // The last line was cut off without its newline.
        let unfinished = SESSION.trim_end_matches('\n');
        std::fs::write(dir.join("ccc.jsonl"), unfinished).unwrap();
        let an_hour_ago = SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options()
            .write(true)
            .open(dir.join("ccc.jsonl"))
            .and_then(|file| file.set_modified(an_hour_ago))
            .unwrap();
        let summary = list_in(&dir, 10).remove(0);
        assert_eq!(summary.title, "Dark mode toggle");
        rename(&summary, "  Theme switch \"v2\"  ").unwrap();
        let renamed = list_in(&dir, 10).remove(0);
        assert_eq!(renamed.title, "Theme switch \"v2\"");
        assert_eq!(renamed.modified, summary.modified, "no new message");
        // Every line is still a line of its own, ours included.
        let text = std::fs::read_to_string(dir.join("ccc.jsonl")).unwrap();
        assert!(text.ends_with('\n'));
        for line in text.lines() {
            assert!(serde_json::from_str::<Value>(line).is_ok(), "{line}");
        }
        // Renamed again: the last name wins; an empty one is refused.
        rename(&renamed, "Theme switch").unwrap();
        assert_eq!(list_in(&dir, 10)[0].title, "Theme switch");
        assert!(rename(&renamed, "   ").is_err());
        assert_eq!(list_in(&dir, 10)[0].title, "Theme switch");
        // The conversation is all still there.
        let thread = load(&dir.join("ccc.jsonl")).unwrap();
        assert!(thread.entries().len() >= 3);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_loaded_message_has_what_went_with_it() {
        let dir = dir("load-attachments");
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("notes.md"), "# hi").unwrap();
        let cwd = dir.display().to_string();
        let picture = attachment::base64(b"\x89PNG one");
        let other = attachment::base64(b"RIFF two");
        let line = |content: Value| {
            serde_json::json!({"type": "user", "cwd": cwd, "sessionId": "s",
                "message": {"role": "user", "content": content}})
            .to_string()
        };
        let image = |media_type: &str, data: &str| {
            serde_json::json!({"type": "image",
                "source": {"type": "base64", "media_type": media_type, "data": data}})
        };
        let transcript = [
            // As Glint sends it: the text with the references, then the pictures.
            line(serde_json::json!([
                {"type": "text", "text": "What is this?\n\n@notes.md @src/"},
                image("image/png", &picture),
            ])),
            // As the Claude Code app records it: the pictures first.
            line(serde_json::json!([
                image("image/webp", &other),
                {"type": "text", "text": "and this one"},
            ])),
            // The app's note about where it kept the picture is not a message.
            serde_json::json!({"type": "user", "isMeta": true, "cwd": cwd,
                "message": {"role": "user", "content": [
                    {"type": "text", "text": "[Image: source: /tmp/images/1.webp]"}]}})
            .to_string(),
            // Pictures alone.
            line(serde_json::json!([image("image/png", &picture)])),
            // A reference inside a sentence stays text; so does a picture in a
            // format the chat cannot write out.
            line(serde_json::json!([
                {"type": "text", "text": "Why does @notes.md say hi?"},
                image("image/x-unknown", &picture),
            ])),
            line(serde_json::json!("plain words")),
        ]
        .join("\n");
        let path = dir.join("pictures-test.jsonl");
        std::fs::write(&path, transcript).unwrap();
        let cache = picture_cache(&path);
        std::fs::remove_dir_all(&cache).ok();

        let users = |thread: &Thread| -> Vec<(String, Vec<Attachment>)> {
            thread
                .entries()
                .iter()
                .filter_map(|entry| match &entry.kind {
                    EntryKind::User { text, attachments } => {
                        Some((text.clone(), attachments.clone()))
                    }
                    _ => None,
                })
                .collect()
        };
        let thread = load(&path).unwrap();
        let loaded = users(&thread);
        let texts: Vec<&str> = loaded.iter().map(|(text, _)| text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "What is this?",
                "and this one",
                "",
                "Why does @notes.md say hi?",
                "plain words"
            ]
        );
        let picture_at = |name: &str| Attachment {
            path: cache.join(name),
            kind: AttachmentKind::Image,
        };
        // The picture first, then what the text referenced.
        assert_eq!(
            loaded[0].1,
            [
                picture_at("image-1.png"),
                Attachment::from_path(&dir.join("notes.md")),
                Attachment::from_path(&dir.join("src")),
            ]
        );
        assert_eq!(loaded[0].1[2].kind, AttachmentKind::Folder);
        assert_eq!(loaded[1].1, [picture_at("image-2.webp")]);
        assert_eq!(loaded[2].1, [picture_at("image-3.png")]);
        assert!(loaded[3].1.is_empty() && loaded[4].1.is_empty());
        // The files hold the pictures themselves.
        assert_eq!(
            std::fs::read(cache.join("image-1.png")).unwrap(),
            b"\x89PNG one"
        );
        assert_eq!(
            std::fs::read(cache.join("image-2.webp")).unwrap(),
            b"RIFF two"
        );

        // A second load finds them written and leaves them alone.
        let written = std::fs::metadata(cache.join("image-1.png"))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(users(&load(&path).unwrap()), loaded);
        assert_eq!(
            std::fs::metadata(cache.join("image-1.png"))
                .unwrap()
                .modified()
                .unwrap(),
            written
        );
        std::fs::remove_dir_all(&cache).ok();
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The chats of the project folder and of each of its linked worktrees, one Claude Code made
    /// with `--worktree` included, newest first, each row knowing its folder and branch.
    #[test]
    fn chats_of_every_worktree() {
        let projects = dir("worktree-projects");
        let project = Path::new("/work").join("glint");
        let ours = project.join(".glint").join("worktrees").join("fix-it");
        let claudes = project.join(".claude").join("worktrees").join("bold-otter");
        let folders = [
            ChatFolder::project(&project),
            ChatFolder::worktree(&ours, "glint/fix-it"),
            ChatFolder::worktree(&claudes, "worktree-bold-otter"),
        ];
        let write = |folder: &Path, id: &str, asked: &str, secs: u64| {
            let dir = projects.join(project_name(
                &folder.display().to_string(),
                Platform::native(),
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(format!("{id}.jsonl"));
            std::fs::write(
                &path,
                format!(
                    "{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":\"{asked}\"}},\"uuid\":\"u1\",\"sessionId\":\"{id}\"}}\n"
                ),
            )
            .unwrap();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
                .unwrap();
        };
        write(&project, "p1", "In the project", 100);
        write(&ours, "w1", "In our worktree", 300);
        write(&claudes, "c1", "In Claude's worktree", 200);
        // A folder that is not asked about stays out.
        write(&project.join("elsewhere"), "x1", "Elsewhere", 400);

        let rows = list_folders_under(&projects, &folders, 10);
        let seen: Vec<(&str, &str, &Path, Option<&str>)> = rows
            .iter()
            .map(|row| {
                (
                    row.id.as_str(),
                    row.title.as_str(),
                    row.folder.as_path(),
                    row.branch.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                (
                    "w1",
                    "In our worktree",
                    ours.as_path(),
                    Some("glint/fix-it")
                ),
                (
                    "c1",
                    "In Claude's worktree",
                    claudes.as_path(),
                    Some("worktree-bold-otter")
                ),
                ("p1", "In the project", project.as_path(), None),
            ]
        );
        assert!(rows.iter().all(|row| row.agent == Agent::Claude));
        assert_eq!(list_folders_under(&projects, &folders, 2).len(), 2);
        std::fs::remove_dir_all(&projects).ok();
    }

    #[test]
    fn a_workflow_ends_as_its_notification_says() {
        let dir = dir("workflow");
        let path = dir.join("s.jsonl");
        let call = r#"{"type":"user","message":{"role":"user","content":"greet me"},"uuid":"u1"}
{"type":"assistant","message":{"id":"m1","role":"assistant","content":[{"type":"tool_use","id":"t1","name":"Workflow","input":{"script":"export const meta = {name: 'greet', description: 'Say hello'}"}}]},"uuid":"a1"}
{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"Workflow launched in background. Task ID: w1"}]},"toolUseResult":{"status":"async_launched","taskId":"w1","workflowName":"greet"},"uuid":"u2"}
"#;
        let words = |status: &str, more: &str| {
            format!(
                "<task-notification>\n<task-id>w1</task-id>\n<tool-use-id>t1</tool-use-id>\n<status>{status}</status>\n<summary>Dynamic workflow \"Say hello\" {status}</summary>\n{more}</task-notification>"
            )
        };
        let as_message = |words: &str| serde_json::json!({"type": "user", "message": {"role": "user", "content": words}, "uuid": "u3"});
        let as_queued = |words: &str| serde_json::json!({"type": "queue-operation", "operation": "enqueue", "content": words});
        let view = |tail: String| {
            std::fs::write(&path, format!("{call}{tail}\n")).unwrap();
            let thread = load(&path).unwrap();
            assert!(!thread.has_running_workflow() && !thread.is_running());
            // The notification is no message of the person's.
            let said = thread
                .entries()
                .iter()
                .filter(|entry| matches!(entry.kind, EntryKind::User { .. }))
                .count();
            assert_eq!(said, 1);
            let tool = thread.tool("t1").unwrap();
            let run = tool.workflow.clone().unwrap();
            let view = crate::tools::describe(tool, None);
            (view.title, view.detail, run.result)
        };
        let done = words(
            "completed",
            "<result>hello &lt;twice&gt;</result>\n<usage><duration_ms>2060</duration_ms></usage>\n",
        );
        for tail in [
            as_message(&done).to_string(),
            format!("{}\n{}", as_queued(&done), as_message(&done)),
        ] {
            assert_eq!(
                view(tail),
                (
                    "Ran workflow: greet".to_string(),
                    Some("2s".to_string()),
                    Some("hello <twice>".to_string())
                )
            );
        }
        // One the person stopped is only in the queue's record.
        assert_eq!(
            view(as_queued(&words("killed", "")).to_string()),
            ("Stopped workflow: greet".to_string(), None, None)
        );
        assert_eq!(
            view(String::new()),
            ("Stopped workflow: greet".to_string(), None, None)
        );
    }
}
