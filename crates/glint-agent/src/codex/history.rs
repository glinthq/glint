//! Past Codex threads of a project: listed, read back into a [`Thread`],
//! renamed and archived.
//!
//! Codex keeps its threads itself and answers for them over the same server a
//! chat talks to (`thread/list`, `thread/read`, …), so each call here starts a
//! server, asks and lets it go. That takes a moment (a fraction of a second):
//! callers run these off the UI thread.

use std::collections::HashSet;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant, UNIX_EPOCH};

use glint_platform::process::{Spawn as _, kill_tree};
use serde_json::{Value, json};

use super::client_info;
use super::items;
use crate::agent::Agent;
use crate::effect::Effect;
use crate::goal::Goal;
use crate::history::{ChatFolder, SessionSummary, in_folder, newest_first};
use crate::paths;
use crate::process::ProgramError;
use crate::process::find_codex;
use crate::search;
use crate::thread::Thread;

/// How long one answer may take.
const PATIENCE: Duration = Duration::from_secs(20);

/// A server started for one question or two.
struct Call {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    next: u64,
    /// How long one answer may take.
    patience: Duration,
}

impl Call {
    /// Starts `codex app-server` in `cwd` and shakes hands.
    fn open(program: &str, cwd: &Path) -> io::Result<Self> {
        Self::open_as(program, cwd, None)
    }

    /// [`Call::open`] with `profile`'s account: its `CODEX_HOME`.
    fn open_as(program: &str, cwd: &Path, profile: Option<&crate::Profile>) -> io::Result<Self> {
        Self::open_within(program, cwd, profile, PATIENCE)
    }

    /// [`Call::open_as`], waiting at most `patience` for each answer.
    fn open_within(
        program: &str,
        cwd: &Path,
        profile: Option<&crate::Profile>,
        patience: Duration,
    ) -> io::Result<Self> {
        let path = find_codex(program).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                ProgramError::not_found(crate::Agent::Codex, program),
            )
        })?;
        let mut command = glint_platform::command(path);
        // As a chat starts it: the `PATH` the app gives for its folder.
        crate::program_path::apply(&mut command, Some(cwd));
        command
            .arg("app-server")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let env = crate::profile::env(profile);
        crate::profile::make_folders(&env);
        command.envs(env);
        let cwd = paths::plain(cwd);
        if cwd.is_dir() {
            command.current_dir(cwd);
        }
        let mut child = command.spawn_alone()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("no stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("no stdout"))?;
        let (sender, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        let mut call = Self {
            child,
            stdin,
            lines,
            next: 0,
            patience,
        };
        call.request("initialize", client_info())?;
        call.send(&json!({ "method": "initialized" }))?;
        Ok(call)
    }

    fn send(&mut self, message: &Value) -> io::Result<()> {
        writeln!(self.stdin, "{message}")?;
        self.stdin.flush()
    }

    /// Sends a request and waits for its answer (what the server tells or
    /// asks meanwhile is not for us).
    fn request(&mut self, method: &str, params: Value) -> io::Result<Value> {
        self.next += 1;
        let id = self.next;
        self.send(&json!({ "id": id, "method": method, "params": params }))?;
        let deadline = Instant::now() + self.patience;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = self
                .lines
                .recv_timeout(left)
                .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "Codex did not answer"))?;
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if message.get("method").is_some()
                || message.get("id").and_then(Value::as_u64) != Some(id)
            {
                continue;
            }
            return match message.get("error") {
                Some(error) => Err(io::Error::other(
                    error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("the request failed")
                        .to_string(),
                )),
                None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
            };
        }
    }
}

/// Codex's plan windows for `profile`'s account: `account/rateLimits/read`'s answer from a server
/// started for it alone, with the profile's `CODEX_HOME`, so Glint reads none of Codex's own files.
/// Each answer may take `patience`; the server is ended when this returns, answered or not.
/// Blocking.
pub fn rate_limits(
    program: &str,
    profile: Option<&crate::Profile>,
    patience: Duration,
) -> io::Result<Value> {
    // No project: the server runs in the system's temporary folder.
    let mut call = Call::open_within(program, &std::env::temp_dir(), profile, patience)?;
    call.request("account/rateLimits/read", json!({}))
}

impl Drop for Call {
    fn drop(&mut self) {
        kill_tree(&mut self.child);
        if let Err(error) = self.child.wait() {
            log::warn!("could not wait for a process: {error}");
        }
    }
}

/// A thread of `thread/list` as the history shows it.
fn summary(thread: &Value) -> Option<SessionSummary> {
    let field = |key: &str| thread.get(key).and_then(Value::as_str).unwrap_or_default();
    let id = field("id");
    // Its name, else the first line of what the person asked first.
    let title = match field("name").trim() {
        "" => crate::skills::words(field("preview").trim())
            .lines()
            .next()
            .unwrap_or_default(),
        name => name.lines().next().unwrap_or_default(),
    };
    let updated = thread
        .get("updatedAt")
        .or_else(|| thread.get("createdAt"))
        .and_then(Value::as_u64)?;
    (!id.is_empty() && !title.is_empty()).then(|| SessionSummary {
        id: id.to_string(),
        title: title.to_string(),
        modified: UNIX_EPOCH + Duration::from_secs(updated),
        path: PathBuf::from(field("path")),
        agent: Agent::Codex,
        folder: PathBuf::new(),
        branch: None,
        profile: None,
        machine: None,
    })
}

/// The threads of a `thread/list` answer.
fn summaries(result: &Value) -> impl Iterator<Item = SessionSummary> {
    let threads = result.get("data").and_then(Value::as_array);
    threads.into_iter().flatten().filter_map(summary)
}

/// A thread of `thread/read` (with its turns) as a conversation: idle,
/// nothing pending.
pub(crate) fn rebuilt(thread: &Value, cwd: &Path) -> Thread {
    let now = Instant::now();
    let mut rebuilt = Thread::with_agent(Agent::Codex);
    let session = thread.get("id").and_then(Value::as_str).unwrap_or_default();
    for effect in items::recorded(thread, cwd) {
        match effect {
            Effect::Message(message) => rebuilt.apply(message, now),
            Effect::Denied(id) => rebuilt.deny_tool(&id),
            Effect::Revise(id, input) => rebuilt.revise_tool(&id, input),
            Effect::Retool(id, name, input) => rebuilt.retool_tool(&id, name, input),
            Effect::Point { at, .. } => {
                let after = rebuilt.last_entry();
                rebuilt.add_mark(after, session, &at);
            }
            Effect::Joined => rebuilt.last_message_joined(),
        }
    }
    rebuilt.loaded(now);
    rebuilt
}

/// The Codex threads of `folders` (the project and its linked worktrees) that the default profile
/// and each Codex profile of `profiles` recorded, newest first, at most `limit`, each knowing its
/// folder and its profile. `program` is `glint.agent.codexPath`. The error is why Codex could not
/// list the default profile's (Chats says so); one other profile Codex cannot list leaves the rest
/// listed.
pub fn list_folders_of(
    program: &str,
    profiles: &[crate::Profile],
    folders: &[ChatFolder],
    limit: usize,
) -> io::Result<Vec<SessionSummary>> {
    let mut all = try_list_folders_as(program, None, folders, limit)?;
    for profile in profiles.iter().filter(|p| p.agent == Agent::Codex) {
        match try_list_folders_as(program, Some(profile), folders, limit) {
            Ok(listed) => all.extend(listed),
            Err(error) => log::debug!("codex: could not list {}'s threads: {error}", profile.id),
        }
    }
    Ok(newest_first(all, limit))
}

/// The threads of `folders` that `profile`'s account recorded (`None`: the default profile),
/// newest first, at most `limit`, each knowing its folder and the profile. One server answers
/// for all of them, started in the first. An error is why Codex could not list them: it would
/// not start, or it refused the project folder's list. Codex that is not installed lists
/// nothing, and that is no failure; a linked worktree Codex cannot list leaves the others
/// listed.
pub fn try_list_folders_as(
    program: &str,
    profile: Option<&crate::Profile>,
    folders: &[ChatFolder],
    limit: usize,
) -> io::Result<Vec<SessionSummary>> {
    let Some(first) = folders.first() else {
        return Ok(Vec::new());
    };
    // The folders as other programs name them (see [`paths::plain`]): Codex is
    // started in one and asked about each by that name.
    let mut call = match Call::open_as(program, &paths::plain(&first.path), profile) {
        Ok(call) => call,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut all = Vec::new();
    for (index, folder) in folders.iter().enumerate() {
        let cwd = paths::plain(&folder.path);
        match call.request(
            "thread/list",
            json!({ "cwd": cwd, "limit": limit, "sortKey": "updated_at" }),
        ) {
            Ok(result) => all.extend(in_folder(summaries(&result), folder).map(|mut summary| {
                summary.profile = profile.map(|profile| profile.id.clone());
                summary
            })),
            Err(error) if index == 0 => return Err(error),
            Err(error) => {
                log::debug!(
                    "codex: could not list threads of {}: {error}",
                    cwd.display()
                );
            }
        }
    }
    Ok(newest_first(all, limit))
}

/// How many threads one page of [`list_every`] asks for.
const PAGE: usize = 100;

/// Pages of each folder [`list_every`] asks for at most: a Codex that names a new page after
/// so many is not listed past them, and the folder is named [`EveryThread::short`].
const EVERY_PAGE: usize = 1_000;

/// What [`list_every`] listed.
#[derive(Debug, Default)]
pub struct EveryThread {
    /// The threads, newest first, each knowing its folder.
    pub threads: Vec<SessionSummary>,
    /// The folders Codex stopped answering for partway, whose cursors went round to a page
    /// already asked, or that still named a next page after a thousand: their older threads
    /// are not in [`Self::threads`].
    pub short: Vec<PathBuf>,
}

/// Every Codex thread recorded for each of `folders`, not only the newest a list shows (the chat
/// search covers them all): page after page, each asked with the cursor the one before gave, newest
/// first, each knowing its folder. One server answers for all of them, started in the first. Codex
/// that is not installed lists nothing, and that is no failure; a folder whose list fails partway
/// keeps the pages that came, and is named [`EveryThread::short`]. A page with no thread that names
/// another is no end; an empty cursor names no page; each cursor is asked once, so cursors that go
/// round end the list.
pub fn list_every(program: &str, folders: &[ChatFolder]) -> io::Result<EveryThread> {
    let Some(first) = folders.first() else {
        return Ok(EveryThread::default());
    };
    let mut call = match Call::open(program, &paths::plain(&first.path)) {
        Ok(call) => call,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(EveryThread::default());
        }
        Err(error) => return Err(error),
    };
    let mut all = Vec::new();
    let mut short = Vec::new();
    for folder in folders {
        let cwd = paths::plain(&folder.path);
        let mut cursor: Option<String> = None;
        // The cursors this folder's pages were asked with: one asked again would go round
        // for ever.
        let mut asked = HashSet::new();
        for _ in 0..EVERY_PAGE {
            let mut params = json!({ "cwd": cwd, "limit": PAGE, "sortKey": "updated_at" });
            if let Some(cursor) = &cursor {
                params["cursor"] = json!(cursor);
            }
            let result = match call.request("thread/list", params) {
                Ok(result) => result,
                Err(error) => {
                    log::debug!(
                        "codex: could not list threads of {}: {error}",
                        cwd.display()
                    );
                    short.push(folder.path.clone());
                    cursor = None;
                    break;
                }
            };
            all.extend(in_folder(summaries(&result), folder));
            cursor = result
                .get("nextCursor")
                .and_then(Value::as_str)
                .filter(|next| !next.is_empty())
                .map(str::to_string);
            let Some(next) = &cursor else {
                break;
            };
            if !asked.insert(next.clone()) {
                break;
            }
        }
        // Codex still names a page this listing is not going to ask: the threads past it
        // were not listed.
        if cursor.is_some() {
            short.push(folder.path.clone());
        }
    }
    Ok(EveryThread {
        threads: newest_first(all, usize::MAX),
        short,
    })
}

/// Reads the thread `id` of `profile`'s account back (`None`: the default profile); the next
/// message continues it.
pub fn load_as(
    program: &str,
    profile: Option<&crate::Profile>,
    id: &str,
    cwd: &Path,
) -> io::Result<Thread> {
    // The folder as other programs name it (see [`paths::plain`]): Codex is
    // started in it and asked about it by that name.
    let cwd = &paths::plain(cwd);
    let mut call = Call::open_as(program, cwd, profile)?;
    let result = call.request(
        "thread/read",
        json!({ "threadId": id, "includeTurns": true }),
    )?;
    let thread = result
        .get("thread")
        .ok_or_else(|| io::Error::other("Codex returned no thread"))?;
    let mut thread = rebuilt(thread, cwd);
    // A goal still set is known again. A Codex without goals knows none.
    match call.request("thread/goal/get", json!({ "threadId": id })) {
        Ok(answer) => thread.set_goal(answer.get("goal").and_then(Goal::of_codex)),
        Err(error) => log::debug!("codex: the thread's goal was not read: {error}"),
    }
    Ok(thread)
}

/// The text search reads of each of the threads `ids`: each as `thread/read` gives it with its
/// turns, as reopening a chat reads it, all through one server started in `cwd`. Each thread has
/// its own answer: one Codex cannot read leaves the others read.
pub fn threads_text(
    program: &str,
    cwd: &Path,
    ids: &[String],
) -> Vec<(String, io::Result<Vec<search::Part>>)> {
    let cwd = paths::plain(cwd);
    let mut call = match Call::open(program, &cwd) {
        Ok(call) => Some(call),
        Err(error) => {
            log::debug!("codex: could not start to read threads: {error}");
            None
        }
    };
    ids.iter()
        .map(|id| {
            let Some(server) = call.as_mut() else {
                return (id.clone(), Err(io::Error::other("Codex did not start")));
            };
            let text = server
                .request(
                    "thread/read",
                    json!({ "threadId": id, "includeTurns": true }),
                )
                .and_then(|result| {
                    let thread = result
                        .get("thread")
                        .ok_or_else(|| io::Error::other("Codex returned no thread"))?;
                    Ok(search::thread_parts(&rebuilt(thread, &cwd)))
                });
            // A server that stopped answering is not asked again: each question would wait
            // as long.
            if text
                .as_ref()
                .is_err_and(|error| error.kind() == io::ErrorKind::TimedOut)
            {
                call = None;
            }
            (id.clone(), text)
        })
        .collect()
}

/// Names the thread `id`.
pub fn rename(program: &str, id: &str, title: &str, cwd: &Path) -> io::Result<()> {
    let title = title.trim();
    if title.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a chat needs a name",
        ));
    }
    Call::open(program, cwd)?
        .request("thread/name/set", json!({ "threadId": id, "name": title }))
        .map(|_| ())
}

/// Archives the thread `id`: it leaves the list, and Codex can bring it back
/// (`codex` keeps archived threads apart, it does not delete them).
pub fn archive(program: &str, id: &str, cwd: &Path) -> io::Result<()> {
    Call::open(program, cwd)?
        .request("thread/archive", json!({ "threadId": id }))
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_chat::Folder;
    use crate::thread::EntryKind;
    use crate::tools::{self, ToolBody};
    // The stand-in server is a shell script.
    #[cfg(unix)]
    use {
        crate::fake::{self, codex as server},
        crate::search::Who,
    };

    /// What the stand-in in `dir` was asked, in order. Each server starts with `initialize`.
    #[cfg(unix)]
    fn asked(dir: &Path) -> Vec<(String, Value)> {
        let lines = fake::received(dir);
        let lines = lines.iter().map(|line| serde_json::from_str(line));
        lines
            .map(|line: Result<Value, _>| line.expect("JSON"))
            .filter(|line| line["method"] != "initialized")
            .map(|line| {
                let method = line["method"].as_str().expect("a method");
                (method.to_owned(), line["params"].clone())
            })
            .collect()
    }

    /// A thread read back is the chat it was: what was said, what was done, one place for a review
    /// Codex ran (its request is not the person's, and its result, which Codex says once more,
    /// shows once), and a picture as its live turn had it. It keeps where each finished turn ended,
    /// so the chat can go back there: a message sent while a turn ran joined that turn and has no
    /// point of its own, and a turn still running named none.
    #[test]
    #[rustfmt::skip]
    fn a_recorded_thread() {
        let dir = Folder::new("codex-recorded");
        let file = dir.join("ig_1.png");
        std::fs::write(&file, b"png").expect("the picture");
        let said = |text: &str| json!({"type": "userMessage", "id": text, "content": [{"type": "text", "text": text, "text_elements": []}]});
        let reply = |text: &str| json!({"type": "agentMessage", "id": text, "text": text, "phase": "final_answer"});
        let picture = |id: &str, path: &Path| json!({"type": "imageGeneration", "id": id, "status": "completed",
            "revisedPrompt": "A lighthouse", "failure": null, "savedPath": path, "result": "aGk="});
        let thread = json!({"id": "th-1", "turns": [
            {"id": "turn-1", "status": "completed", "items": [
                said("What is in note.txt?"),
                {"type": "reasoning", "id": "rs1", "summary": ["Looking at the file"], "content": []},
                {"type": "commandExecution", "id": "exec-1", "command": "/bin/zsh -lc 'cat note.txt'", "cwd": *dir, "status": "completed",
                    "commandActions": [{"type": "read", "command": "cat note.txt", "name": "note.txt", "path": dir.join("note.txt")}],
                    "aggregatedOutput": "hello\n", "exitCode": 0},
                reply("It says hello.")]},
            {"id": "turn-2", "status": "completed", "items": [
                said("Draw a lighthouse"), picture("ig-1", &file), said("Two of them"), picture("ig-2", &dir.join("gone.png")), reply("Here.")]},
            {"id": "turn-3", "status": "completed", "items": [
                {"type": "enteredReviewMode", "id": "r1", "review": "current changes"},
                said("Review the current code changes"),
                {"type": "exitedReviewMode", "id": "r2", "review": "No bugs found."},
                reply("No bugs found.")]},
            {"id": "turn-4", "status": "completed", "items": [said("Are you sure?"), reply("No bugs found.")]},
            {"id": "turn-5", "status": "inProgress", "items": [said("Thanks")]},
        ]});
        let rebuilt = rebuilt(&thread, &dir);
        assert_eq!(rebuilt.agent(), Agent::Codex);
        assert!(!rebuilt.is_running());
        assert_eq!(rebuilt.title(), Some("What is in note.txt?"));
        let shown = rebuilt.entries().iter().map(|entry| match &entry.kind {
            EntryKind::User { text, .. } => text.clone(),
            EntryKind::Thinking { text, .. } => format!("({text})"),
            EntryKind::Text { text, .. } => format!("· {text}"),
            EntryKind::Tool(tool) => format!("> {}", tools::describe(tool, Some(&dir)).title),
            other => format!("{other:?}"),
        });
        assert_eq!(shown.collect::<Vec<_>>(), [
            "What is in note.txt?", "(Looking at the file)", "> Read note.txt", "· It says hello.",
            "Draw a lighthouse", "> Made a picture", "Two of them", "> Made a picture", "· Here.",
            "> Reviewed: current changes", "· No bugs found.",
            "Are you sure?", "· No bugs found.",
            "Thanks",
        ]);
        // A picture is its file, and with no such file its bytes.
        let drawn = |id: &str| {
            let tool = rebuilt.tool(id).expect("the picture");
            (tools::describe(tool, None).body, tools::picture_bytes(tool))
        };
        assert_eq!(drawn("ig-1"), (ToolBody::Picture(Some(file.display().to_string())), None));
        assert_eq!(drawn("ig-2"), (ToolBody::Picture(None), Some("aGk=")));

        let messages = rebuilt.entries().iter().filter(|entry| matches!(entry.kind, EntryKind::User { .. }));
        let messages: Vec<_> = messages.map(|entry| entry.id).collect();
        let [first, draw, two, sure, thanks] = messages[..] else {
            panic!("five messages: {messages:?}")
        };
        assert!(rebuilt.starts_turn(first));
        assert_eq!(rebuilt.mark_for(Some(draw)), Some(("th-1", "turn-1")));
        assert!(!rebuilt.starts_turn(two), "it joined the second turn");
        assert_eq!(rebuilt.turn_start(two), Some(draw));
        assert_eq!(rebuilt.mark_for(Some(sure)), Some(("th-1", "turn-3")));
        assert_eq!(rebuilt.mark_for(Some(thanks)), Some(("th-1", "turn-4")));
        assert_eq!(rebuilt.mark_for(None), None, "the running turn named none");
    }

    /// The whole way, against a stand-in server: a thread is read, named and archived, each
    /// call a conversation of its own.
    #[cfg(unix)]
    #[test]
    fn a_thread_is_read_renamed_and_archived() {
        let dir = Folder::new("codex-one-thread");
        let read = r#"{"thread":{"id":"th-1","turns":[{"id":"turn-1","status":"completed","items":[
            {"type":"userMessage","id":"u1","content":[{"type":"text","text":"Fix the caret"}]},
            {"type":"agentMessage","id":"m1","text":"Fixed."}]}]}}"#;
        let answers = [
            ("thread/read", read),
            ("thread/name/set", "{}"),
            ("thread/archive", "{}"),
        ];
        let script = server::responder(&dir, &answers).expect("the script");
        let program = script.display().to_string();
        let thread = load_as(&program, None, "th-1", &dir).expect("the thread");
        assert_eq!(thread.agent(), Agent::Codex);
        assert!(matches!(
            thread.entries(),
            [said, reply]
                if matches!(&said.kind, EntryKind::User { text, .. } if text == "Fix the caret")
                && matches!(&reply.kind, EntryKind::Text { text, .. } if text == "Fixed.")
        ));
        rename(&program, "th-1", " The caret ", &dir).expect("renamed");
        rename(&program, "th-1", "  ", &dir).expect_err("a name is needed");
        archive(&program, "th-1", &dir).expect("archived");
        let hello = ("initialize", client_info());
        let sent = [
            hello.clone(),
            (
                "thread/read",
                json!({"threadId": "th-1", "includeTurns": true}),
            ),
            // A goal still set is known again.
            ("thread/goal/get", json!({"threadId": "th-1"})),
            hello.clone(),
            (
                "thread/name/set",
                json!({"threadId": "th-1", "name": "The caret"}),
            ),
            hello,
            ("thread/archive", json!({"threadId": "th-1"})),
        ];
        let sent = sent.map(|(method, params)| (method.to_owned(), params));
        assert_eq!(asked(&dir), sent);
    }

    /// The search covers every thread of a folder, not only the newest a list shows: page after
    /// page, each asked with the cursor the one before gave, all through one server. A page with no
    /// thread that names another is no end, an empty cursor names no page, and a cursor it was
    /// asked with before ends the folder's list there. A folder whose list stopped before its end
    /// is named: older threads of it were not listed, and the text kept of them stays.
    #[cfg(unix)]
    #[test]
    #[rustfmt::skip]
    fn every_thread_is_listed_page_by_page() {
        // The cursor a page is asked with, the days of its threads (`None`: an error), and the
        // page it names.
        type Page = (&'static str, Option<&'static [u64]>, Option<&'static str>);
        // A folder, its pages, and whether its list stops short.
        let folders: [(&str, &[Page], bool); 5] = [
            ("plain", &[("", Some(&[9, 8]), Some("a2")), ("a2", Some(&[4]), Some("a3")), ("a3", Some(&[1]), None)], false),
            ("breaks", &[("", Some(&[7]), Some("b2")), ("b2", None, None)], true),
            ("empty-page", &[("", Some(&[6]), Some("c2")), ("c2", Some(&[]), Some("c3")), ("c3", Some(&[3]), None)], false),
            ("goes-round", &[("", Some(&[5]), Some("d2")), ("d2", Some(&[2]), Some("d3")), ("d3", Some(&[0]), Some("d2"))], true),
            ("empty-cursor", &[("", Some(&[10]), Some(""))], false),
        ];
        let dir = Folder::new("codex-every");
        let mut answers = Vec::new();
        for (folder, pages, _) in folders {
            std::fs::create_dir_all(dir.join(folder)).expect("the folder");
            for (cursor, days, next) in pages {
                let method = match *cursor {
                    "" => format!(r#"thread/list"*"cwd":"*/{folder}"#),
                    cursor => format!(r#"thread/list"*"cursor":"{cursor}"#),
                };
                let thread = |day: &u64| json!({"id": day.to_string(), "name": "A thread", "updatedAt": day});
                let answer = match days {
                    Some(days) => json!({"data": days.iter().map(thread).collect::<Vec<_>>(), "nextCursor": next}).to_string(),
                    None => r#"null,"error":{"code":-32000,"message":"broken"}"#.to_string(),
                };
                answers.push((method, answer));
            }
        }
        // The stand-in takes the first case that fits: a folder's first page comes last.
        answers.sort_by_key(|(method, _)| !method.contains("cursor\":"));
        let answers: Vec<(&str, &str)> = answers.iter().map(|(method, answer)| (&**method, &**answer)).collect();
        let script = server::responder(&dir, &answers).expect("the script");
        let asks = folders.map(|(folder, ..)| ChatFolder::project(&dir.join(folder)));

        let every = list_every(&script.display().to_string(), &asks).expect("listed");
        let listed = every.threads.iter().map(|row| (&*row.id, row.folder.strip_prefix(&*dir).expect("a folder of it")));
        let listed: Vec<(&str, &str)> = listed.map(|(id, folder)| (id, folder.to_str().expect("a name"))).collect();
        assert_eq!(listed, [
            ("10", "empty-cursor"), ("9", "plain"), ("8", "plain"), ("7", "breaks"), ("6", "empty-page"), ("5", "goes-round"),
            ("4", "plain"), ("3", "empty-page"), ("2", "goes-round"), ("1", "plain"), ("0", "goes-round"),
        ], "every thread of each folder, newest first");
        let short = folders.iter().filter(|(.., short)| *short);
        assert_eq!(every.short, short.map(|(folder, ..)| dir.join(folder)).collect::<Vec<_>>());
        let sent = asked(&dir);
        let cursors: Vec<&str> = sent.iter().map(|(method, params)| match &**method {
            "thread/list" => params["cursor"].as_str().unwrap_or_default(),
            other => other,
        }).collect();
        let pages = folders.iter().flat_map(|(_, pages, _)| pages.iter().map(|(cursor, ..)| *cursor));
        assert_eq!(cursors, std::iter::once("initialize").chain(pages).collect::<Vec<_>>(), "each page once");
        // Codex that is not installed lists nothing, and that is no failure.
        let none = list_every("/nonexistent/codex", &asks).expect("no failure");
        assert!(none.threads.is_empty() && none.short.is_empty());
    }

    /// The text of many threads comes from `thread/read` with their turns, all through one server;
    /// a thread Codex cannot read leaves the others read.
    #[cfg(unix)]
    #[test]
    fn threads_text_through_one_server() {
        let dir = Folder::new("codex-threads-text");
        let answers = [
            (
                r#"thread/read"*"threadId":"th-1"#,
                r#"{"thread":{"id":"th-1","turns":[{"id":"turn-1","status":"completed","items":[
                    {"type":"userMessage","id":"u1","content":[{"type":"text","text":"Fix the caret"}]},
                    {"type":"reasoning","id":"r1","summary":["Thinking about words"],"content":[]},
                    {"type":"commandExecution","id":"c1","command":"cargo test","cwd":"/p","status":"completed","commandActions":[],"aggregatedOutput":"output words","exitCode":0},
                    {"type":"agentMessage","id":"m1","text":"The **caret** is fixed."}]}]}}"#,
            ),
            (
                r#"thread/read"*"threadId":"th-3"#,
                r#"{"thread":{"id":"th-3","turns":[{"id":"turn-1","status":"completed","items":[
                    {"type":"userMessage","id":"u1","content":[{"type":"text","text":"Zoom the viewer"}]}]}]}}"#,
            ),
        ];
        let script = server::responder(&dir, &answers).expect("the script");
        let ids = ["th-1", "th-2", "th-3"].map(String::from);
        let read = threads_text(&script.display().to_string(), &dir, &ids);
        let texts: Vec<_> = read
            .iter()
            .map(|(id, parts)| {
                let parts = parts.as_ref().ok().map(|parts| {
                    let parts = parts.iter().map(|part| (part.who, &*part.text));
                    parts.collect::<Vec<_>>()
                });
                (&**id, parts)
            })
            .collect();
        let first = vec![
            (Who::Person, "Fix the caret"),
            (Who::Agent, "The caret is fixed."),
        ];
        let third = vec![(Who::Person, "Zoom the viewer")];
        let wanted = [("th-1", Some(first)), ("th-2", None), ("th-3", Some(third))];
        assert_eq!(texts, wanted);
        let whole = |id: &String| {
            let params = json!({"threadId": id, "includeTurns": true});
            ("thread/read".to_owned(), params)
        };
        let mut sent = vec![("initialize".to_owned(), client_info())];
        sent.extend(ids.iter().map(whole));
        assert_eq!(asked(&dir), sent, "one server for every thread");
    }

    /// One server lists the threads of the project folder and of each linked worktree, newest
    /// first; each row knows its folder and branch. A thread is titled by its name, else by the
    /// first line the person wrote, which in a chat that began with a skill is not what went to
    /// Codex; one with no id or no words is left out. Codex that is not installed has no past
    /// chats, and opening one names its setting.
    #[cfg(unix)]
    #[test]
    fn threads_of_every_worktree() {
        let dir = Folder::new("codex-worktrees");
        let project = dir.join("project");
        let worktree = project.join(".glint").join("worktrees").join("fix-it");
        std::fs::create_dir_all(&worktree).expect("the worktree");
        let in_worktree = json!({"data": [
            {"id": "w1", "name": "In the worktree", "preview": "zoom in", "updatedAt": 300, "path": "/c/w1.jsonl"},
        ]});
        let in_project = json!({"data": [
            {"id": "p1", "name": "", "preview": "Fix the caret\nIt jumps.", "updatedAt": 100, "path": "/c/p1.jsonl"},
            {"id": "p2", "preview": "The person called a skill: /implement 12\n\n<skill name=\"implement\">\nText", "updatedAt": 400, "path": "/c/p2.jsonl"},
            {"id": "", "name": "no id", "updatedAt": 500},
            {"id": "blank", "name": " ", "preview": "", "updatedAt": 500},
        ]});
        let its = format!(r#"thread/list","params":{{"cwd":"{}"#, worktree.display());
        let answers = [
            (&*its, &*in_worktree.to_string()),
            ("thread/list", &*in_project.to_string()),
        ];
        let script = server::responder(&dir, &answers).expect("the script");
        let folders = [
            ChatFolder::project(&project),
            ChatFolder::worktree(&worktree, "glint/fix-it"),
        ];
        let rows = list_folders_of(&script.display().to_string(), &[], &folders, 10);
        let row = |id: &str, title: &str, at: u64, folder: &ChatFolder| SessionSummary {
            id: id.into(),
            title: title.into(),
            modified: UNIX_EPOCH + Duration::from_secs(at),
            path: format!("/c/{id}.jsonl").into(),
            agent: Agent::Codex,
            folder: folder.path.clone(),
            branch: folder.branch.clone(),
            profile: None,
            machine: None,
        };
        let wanted = [
            row("p2", "/implement 12", 400, &folders[0]),
            row("w1", "In the worktree", 300, &folders[1]),
            row("p1", "Fix the caret", 100, &folders[0]),
        ];
        assert_eq!(rows.expect("a list"), wanted);
        let of = |folder: &Path| {
            let params = json!({"cwd": folder, "limit": 10, "sortKey": "updated_at"});
            ("thread/list".to_owned(), params)
        };
        let hello = ("initialize".to_owned(), client_info());
        assert_eq!(asked(&dir), [hello, of(&project), of(&worktree)]);

        let missing = "/nonexistent/codex-xyz";
        let none = list_folders_of(missing, &[], &folders, 10).expect("no failure");
        assert_eq!(none, []);
        let error = load_as(missing, None, "t1", &project).err();
        let error = error.expect("no Codex").to_string();
        assert!(error.contains("codexPath"), "{error}");
    }
}
