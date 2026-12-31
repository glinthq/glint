//! What Glint keeps here of a chat whose agent runs on another machine. The agent's own transcript
//! is there, and there it stays; so that the chat opens, and is found, with that machine off, each
//! such chat has a record of its own in Glint's data folder.
//!
//! A record is two files: `<id>.json` says which chat it is ([`Head`]) and is all a list reads;
//! `<id>.jsonl` holds the chat itself, a line for each time it was kept, with what had changed
//! since the line before. A line names the place in the agent's output it goes up to, so a chat
//! taken up again ([`crate::Session::reopen`]) repeats nothing of it and misses nothing.
//!
//! Files are written in one thread, in order: nothing here waits for the disk but [`Record::load`],
//! [`list`] and [`flush`], which are for other threads than the one that draws.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::agent::Agent;
use crate::history::SessionSummary;
use crate::mode::PermissionMode;
use crate::models::{ModelInfo, SlashCommand};
use crate::queue::Queue;
use crate::thread::{ChangeMark, Changed, Entry, EntryId, Thread};

/// How long a chat with nothing to do keeps its agent, and with it a place, on the other machine.
pub const IDLE_FOR: Duration = Duration::from_secs(30 * 60);

/// Where a chat works on the other machine, in that machine's words.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct There {
    /// The machine's id in `glint.machines`.
    pub machine: String,
    /// Its name as the chat last knew it ("Home PC"), for when it is no longer there.
    pub name: String,
    /// The project's clone.
    pub project: String,
    /// The chat's worktree.
    pub worktree: String,
    /// The folder of the worktree the agent works in: the worktree, or the subfolder that is the
    /// project here.
    pub cwd: String,
    /// The chat's branch (`glint/fix-the-caret-blink`).
    pub branch: String,
    /// The branch it was made from (`main`).
    pub base: String,
    /// The commit it was made at.
    pub start: String,
    /// What became of the worktree; `None` while the chat works in it.
    pub over: Option<Over>,
}

/// How a chat's worktree on another machine ended. No agent is started in it any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Over {
    /// It was removed.
    Removed,
    /// Its folder was not there when it was looked for.
    Gone,
    /// The chat gave it up while the machine did not answer: its folder is still there.
    Left,
}

/// Which chat a record is of: what a list shows of it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Head {
    /// The agent's name ([`Agent::as_str`]).
    pub agent: String,
    /// The first words of the chat.
    pub title: String,
    /// The title the person gave it instead.
    pub renamed: Option<String>,
    /// Where it works there.
    pub there: There,
    /// The chat's folder here: the project, or its subfolder.
    #[serde(with = "crate::saved::path")]
    pub folder: PathBuf,
    /// The account it runs with: a profile's id, none for the agent's default one.
    pub profile: Option<String>,
    /// The agent's own id of the conversation.
    pub session: Option<String>,
    /// The session on the other machine the agent may still run in.
    pub runs_in: Option<String>,
    /// Whether the agent was at work when this was written.
    pub busy: bool,
    /// When the chat last changed, in milliseconds since 1970.
    pub modified: u64,
}

impl Head {
    /// The agent the chat is with; `None` for one this Glint does not run on other machines.
    pub fn agent(&self) -> Option<Agent> {
        Agent::from_name(&self.agent).filter(|agent| !agent.speaks_acp())
    }

    /// What the chat is called.
    pub fn title(&self) -> &str {
        self.renamed.as_deref().unwrap_or(&self.title)
    }

    /// When the chat last changed.
    pub fn modified(&self) -> SystemTime {
        UNIX_EPOCH
            .checked_add(Duration::from_millis(self.modified))
            .unwrap_or(UNIX_EPOCH)
    }
}

/// What was written to the agent and the other machine has not said it has: it goes again, from
/// where that machine stopped, when a chat is taken up.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Written {
    /// How many bytes the machine had before the first of `lines`.
    base: u64,
    lines: Vec<Line>,
    /// The machine has said what it has since the agent was started or taken up: lines go to it as
    /// they are written. Until then they wait here.
    #[serde(skip)]
    open: bool,
}

/// A line for the agent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Line {
    text: String,
    /// The person's message it carries.
    message: Option<EntryId>,
}

impl Line {
    /// Its bytes on the way there, with its end.
    fn len(&self) -> u64 {
        self.text.len() as u64 + 1
    }
}

impl Written {
    /// Another agent is started: nothing was written to it yet.
    pub(crate) fn begin(&mut self) {
        *self = Self::default();
    }

    /// Keeps `text`, which carries `message` of the person's if it does, and returns it when it can
    /// go now.
    pub(crate) fn push(&mut self, text: String, message: Option<EntryId>) -> Option<String> {
        let goes = self.open.then(|| text.clone());
        self.lines.push(Line { text, message });
        goes
    }

    /// The machine has `bytes` of what was written by now. Returns what it is still to be given,
    /// the first time it says so.
    pub(crate) fn took(&mut self, bytes: u64) -> Vec<Vec<u8>> {
        let has = |line: &Line, base: u64| base + line.len() <= bytes;
        while let Some(line) = self.lines.first().filter(|line| has(line, self.base)) {
            self.base += line.len();
            self.lines.remove(0);
        }
        // More than was known of here: lines written after the chat was last kept.
        if self.lines.is_empty() {
            self.base = bytes;
        }
        if std::mem::replace(&mut self.open, true) {
            return Vec::new();
        }
        let part = usize::try_from(bytes.saturating_sub(self.base)).unwrap_or(usize::MAX);
        let mut rest: Vec<Vec<u8>> = self
            .lines
            .iter()
            .map(|line| line.text.as_bytes().iter().copied().chain(*b"\n").collect())
            .collect();
        if let Some(first) = rest.first_mut() {
            first.drain(..part.min(first.len()));
        }
        rest
    }

    /// Takes out the person's messages the machine has not said it has, oldest first.
    pub(crate) fn take_messages(&mut self) -> Vec<EntryId> {
        let messages = self.lines.iter().filter_map(|line| line.message).collect();
        self.lines.retain(|line| line.message.is_none());
        messages
    }
}

/// How the chat's session stands beside its thread, as it is kept with it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct State {
    /// The session on the other machine the agent may still run in.
    pub(crate) runs_in: Option<String>,
    /// Whether the machine has had that session.
    pub(crate) reached: bool,
    /// How far in its output the chat is.
    pub(crate) at: u64,
    pub(crate) written: Written,
    /// Messages Codex's server had not been given.
    pub(crate) early: Vec<EntryId>,
    pub(crate) resume: Option<String>,
    pub(crate) mode: PermissionMode,
    pub(crate) model: String,
    pub(crate) effort: Option<String>,
    pub(crate) fast: Option<bool>,
    pub(crate) ultracode: Option<bool>,
    pub(crate) allowed: Vec<String>,
    pub(crate) allowed_dirs: Vec<String>,
    pub(crate) agents: BTreeSet<String>,
    pub(crate) background: Option<Vec<String>>,
    pub(crate) queue: Queue,
    pub(crate) carried: Option<String>,
    pub(crate) next_request: u64,
    pub(crate) initialize_request: Option<String>,
}

/// One line of a record: what the chat had come to, against the line before.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Commit {
    /// How many entries the thread had.
    pub(crate) count: usize,
    /// Those that changed or came, by their index.
    pub(crate) entries: Vec<(usize, Entry)>,
    /// The thread but for its entries.
    pub(crate) thread: Value,
    pub(crate) state: State,
    /// What the agent offers, when that changed.
    pub(crate) commands: Option<Vec<SlashCommand>>,
    pub(crate) models: Option<Vec<ModelInfo>>,
}

impl Commit {
    /// What the thread has come to since `mark`, for the record.
    pub(crate) fn of(
        thread: &Thread,
        mark: Option<ChangeMark>,
        state: State,
        commands: Option<Vec<SlashCommand>>,
        models: Option<Vec<ModelInfo>>,
    ) -> Self {
        let entries = thread.entries();
        let changed = match mark.map_or(Changed::All, |mark| thread.changed_since(mark)) {
            Changed::All => (0..entries.len()).collect(),
            Changed::Entries(changed) => changed,
        };
        let rest = serde_json::to_value(thread).unwrap_or_else(|error| {
            log::error!("a chat on another machine is not kept whole: {error}");
            Value::Null
        });
        Self {
            count: entries.len(),
            entries: changed
                .into_iter()
                .filter_map(|index| Some((index, entries.get(index)?.clone())))
                .collect(),
            thread: rest,
            state,
            commands,
            models,
        }
    }
}

/// A chat as its record has it, for [`crate::Session::reopen`].
pub struct Kept {
    /// Where the record is.
    pub(crate) record: Record,
    /// Which chat it is.
    pub head: Head,
    /// What was said.
    pub(crate) thread: Thread,
    pub(crate) state: State,
    pub(crate) commands: Vec<SlashCommand>,
    pub(crate) models: Vec<ModelInfo>,
}

impl Kept {
    /// What was said in the chat.
    pub fn thread(&self) -> &Thread {
        &self.thread
    }
}

/// Why a record could not be read.
#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    /// Its file could not be read.
    #[error("Could not read {path}: {source}", path = .path.display())]
    Read {
        /// The file.
        path: PathBuf,
        /// What the system said.
        source: io::Error,
    },
    /// Its file is not what Glint writes.
    #[error("{path} is damaged: {source}", path = .path.display())]
    Damaged {
        /// The file.
        path: PathBuf,
        /// Where it stops making sense.
        source: serde_json::Error,
    },
    /// It is of an agent this Glint does not run on other machines.
    #[error("{path} is of an agent Glint does not run on another machine: {agent}", path = .path.display())]
    Agent {
        /// The file.
        path: PathBuf,
        /// The agent it names.
        agent: String,
    },
}

/// The record of one chat: where its files are.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Record {
    folder: PathBuf,
    id: String,
}

/// What a head's file ends with.
const HEAD: &str = "json";
/// What a chat's file ends with.
const LOG: &str = "jsonl";

impl Record {
    /// The record of a new chat, in the folder all of them are in.
    pub fn new(folder: &Path) -> Self {
        Self {
            folder: folder.to_path_buf(),
            id: crate::protocol::message_uuid(),
        }
    }

    /// The record whose chat's file is `file` ([`Record::file`]); `None` for another file.
    pub fn of(file: &Path) -> Option<Self> {
        if file.extension()? != LOG {
            return None;
        }
        Some(Self {
            folder: file.parent()?.to_path_buf(),
            id: file.file_stem()?.to_str()?.to_owned(),
        })
    }

    /// The chat's stable id: the agent's own changes with the conversation it goes on in.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The file with the chat.
    pub fn file(&self) -> PathBuf {
        self.folder.join(format!("{}.{LOG}", self.id))
    }

    fn head_file(&self) -> PathBuf {
        self.folder.join(format!("{}.{HEAD}", self.id))
    }

    /// A name for the next session of the chat's agent on the other machine. No two are the same:
    /// what an old one still says is never taken for the new one's.
    pub(crate) fn session(&self) -> String {
        let part = |id: &str| id.split('-').next().unwrap_or_default().to_owned();
        let one = part(&crate::protocol::message_uuid());
        format!("{SESSIONS}{}-{one}", self.id)
    }

    /// Which chat this is. Blocking.
    pub fn head(&self) -> Result<Head, RecordError> {
        let path = self.head_file();
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|source| RecordError::Damaged { path, source }),
            Err(source) => Err(RecordError::Read { path, source }),
        }
    }

    /// Reads the chat, with all that was kept of it up to now. Blocking.
    pub fn load(&self) -> Result<Kept, RecordError> {
        // It may have come back from the Trash.
        write(Job::Open(self.clone()));
        flush();
        let head = self.head()?;
        let agent = head.agent().ok_or_else(|| RecordError::Agent {
            path: self.head_file(),
            agent: head.agent.clone(),
        })?;
        let path = self.file();
        let bytes = std::fs::read(&path).map_err(|source| RecordError::Read {
            path: path.clone(),
            source,
        })?;
        let last = fold(&bytes, &path);
        let entries = last.entries.into_iter().map(|(_, entry)| entry).collect();
        let thread = Thread::kept(last.thread, entries, agent)
            .map_err(|source| RecordError::Damaged { path, source })?;
        Ok(Kept {
            record: self.clone(),
            head,
            thread,
            state: last.state,
            commands: last.commands.unwrap_or_default(),
            models: last.models.unwrap_or_default(),
        })
    }

    /// The chat as a list of past chats has it; `None` for an agent this Glint does not run on
    /// other machines.
    pub fn summary(&self, head: &Head) -> Option<SessionSummary> {
        Some(SessionSummary {
            id: self.id.clone(),
            title: head.title().to_owned(),
            modified: head.modified(),
            path: self.file(),
            agent: head.agent()?,
            folder: head.folder.clone(),
            branch: Some(head.there.branch.clone()),
            profile: head.profile.clone(),
            machine: Some(head.there.name.clone()),
        })
    }

    /// Gives the chat the title `title`, its first words again when that is empty.
    pub fn rename(&self, title: &str) {
        let title = Some(title.trim().to_owned()).filter(|title| !title.is_empty());
        self.change(move |head| head.renamed = title);
    }

    /// Changes what the head says.
    fn change(&self, change: impl FnOnce(&mut Head) + Send + 'static) {
        write(Job::Head(self.clone(), Box::new(change)));
    }

    /// Nothing more is written of the chat, whatever its session still has to say: it is on its way
    /// to the Trash. Returns its files, once they are whole. Blocking.
    pub fn let_go(&self) -> [PathBuf; 2] {
        write(Job::LetGo(self.clone()));
        flush();
        [self.file(), self.head_file()]
    }

    /// Keeps what the chat has come to, and which chat it is when that changed.
    pub(crate) fn keep(&self, commit: Commit, head: Option<Head>) {
        write(Job::Keep(self.clone(), Box::new(commit)));
        if let Some(head) = head {
            // The person's title is not the chat's to change.
            self.change(move |kept| {
                let renamed = kept.renamed.take();
                *kept = Head { renamed, ..head };
            });
        }
    }
}

/// What the names of the sessions chats run in on another machine begin with; a task's begin with
/// the task's name.
const SESSIONS: &str = "chat-";

/// The id of the record of the chat that runs in the session `name`; `None`: it is no chat's.
pub fn record_of(name: &str) -> Option<&str> {
    let (record, _) = name.strip_prefix(SESSIONS)?.rsplit_once('-')?;
    Some(record)
}

/// Whether the chat `id` has a record in `folder`, one that cannot be read included. Blocking.
pub fn has(folder: &Path, id: &str) -> bool {
    // What is not known to be gone is there.
    let is_there = |ending| {
        let file = folder.join(format!("{id}.{ending}"));
        !matches!(file.try_exists(), Ok(false))
    };
    is_there(LOG) || is_there(HEAD)
}

/// The records in `folder`, the newest first, each with its head. One that cannot be read is left
/// out. Blocking.
pub fn list(folder: &Path) -> Vec<(Record, Head)> {
    flush();
    let mut found: Vec<(Record, Head)> = match std::fs::read_dir(folder) {
        Ok(files) => files
            .flatten()
            .filter_map(|file| Record::of(&file.path()))
            .filter_map(|record| match record.head() {
                Ok(head) => Some((record, head)),
                Err(error) => {
                    log::warn!("a chat on another machine is left out: {error}");
                    None
                }
            })
            .collect(),
        // No chat was sent to another machine yet.
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => {
            log::warn!("could not read {}: {error}", folder.display());
            Vec::new()
        }
    };
    found.sort_by_key(|(_, head)| std::cmp::Reverse(head.modified));
    found
}

/// The chats on other machines among `records` whose folder here is one of `folders`, the newest
/// first, as a list of past chats has them. Blocking.
pub fn past(records: &Path, folders: &[PathBuf]) -> Vec<SessionSummary> {
    list(records)
        .into_iter()
        .filter(|(_, head)| folders.contains(&head.folder))
        .filter_map(|(record, head)| record.summary(&head))
        .collect()
}

/// Waits until everything handed over so far is on the disk.
pub fn flush() {
    let (done, wait) = mpsc::channel();
    write(Job::Flush(done));
    // Closed without a word: there is no writer, and nothing to wait for.
    wait.recv().ok();
}

/// The lines of a record put together: the last one, with every entry.
fn fold(bytes: &[u8], path: &Path) -> Commit {
    let mut whole = Commit::default();
    for (number, line) in bytes.split(|byte| *byte == b'\n').enumerate() {
        if line.is_empty() {
            continue;
        }
        let commit: Commit = match serde_json::from_slice(line) {
            Ok(commit) => commit,
            // The last one was cut short by a crash; one in the middle is lost.
            Err(error) => {
                log::warn!("{}: line {}: {error}", path.display(), number + 1);
                continue;
            }
        };
        whole.entries.truncate(commit.count);
        for (at, entry) in commit.entries {
            match whole.entries.get_mut(at) {
                Some((_, old)) => *old = entry,
                None => whole.entries.push((whole.entries.len(), entry)),
            }
        }
        whole.count = whole.entries.len();
        whole.thread = commit.thread;
        whole.state = commit.state;
        whole.commands = commit.commands.or(whole.commands);
        whole.models = commit.models.or(whole.models);
    }
    whole
}

/// What the writing thread is asked to do.
enum Job {
    Keep(Record, Box<Commit>),
    Head(Record, Box<dyn FnOnce(&mut Head) + Send>),
    LetGo(Record),
    Open(Record),
    Flush(Sender<()>),
}

/// Hands `job` to the writing thread.
fn write(job: Job) {
    static WRITER: OnceLock<Option<Sender<Job>>> = OnceLock::new();
    let writer = WRITER.get_or_init(|| {
        let (sender, jobs) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("glint-chat-records".into())
            .spawn(move || {
                let mut files = Files::default();
                for job in jobs {
                    files.run(job);
                }
            })
            .map(|_| sender)
            .inspect_err(|error| log::error!("chats on other machines are not kept: {error}"))
            .ok()
    });
    if let Some(writer) = writer {
        writer.send(job).ok();
    }
}

/// From this size on a chat's file is written anew when most of it is lines later ones replaced.
const LARGE: u64 = 1024 * 1024;

/// The files the writing thread has written.
#[derive(Default)]
struct Files {
    /// The size of each when it was last whole.
    whole: HashMap<Record, u64>,
    /// The chats that went to the Trash.
    gone: HashSet<Record>,
}

impl Files {
    fn run(&mut self, job: Job) {
        let done = match job {
            Job::Keep(record, _) | Job::Head(record, _) if self.gone.contains(&record) => Ok(()),
            Job::Keep(record, commit) => self
                .keep(&record, &commit)
                .map_err(|error| (record.file(), error)),
            Job::Head(record, change) => {
                change_head(&record, change).map_err(|error| (record.head_file(), error))
            }
            Job::LetGo(record) => {
                self.whole.remove(&record);
                self.gone.insert(record);
                Ok(())
            }
            Job::Open(record) => {
                self.gone.remove(&record);
                Ok(())
            }
            Job::Flush(done) => {
                // Who asked may have stopped waiting.
                done.send(()).ok();
                Ok(())
            }
        };
        if let Err((file, error)) = done {
            log::error!("could not write {}: {error}", file.display());
        }
    }

    fn keep(&mut self, record: &Record, commit: &Commit) -> io::Result<()> {
        let path = record.file();
        let known = self.whole.contains_key(record);
        if !known {
            std::fs::create_dir_all(&record.folder)?;
            end_with_a_line(&path)?;
        }
        let whole = *self.whole.entry(record.clone()).or_default();
        let mut line = serde_json::to_vec(commit)?;
        line.push(b'\n');
        let mut file = open(&path)?;
        file.write_all(&line)?;
        let size = file.metadata()?.len();
        drop(file);
        if size > LARGE && size / 2 > whole {
            let mut one = serde_json::to_vec(&fold(&std::fs::read(&path)?, &path))?;
            one.push(b'\n');
            replace(&path, &one)?;
            self.whole.insert(record.clone(), one.len() as u64);
        }
        Ok(())
    }
}

/// Opens a record's file to add to it. Only the person reads it: chats hold what they show.
fn open(path: &Path) -> io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)
}

/// Cuts what a crash left of a line at the end of `path`: the next one starts on its own.
fn end_with_a_line(path: &Path) -> io::Result<()> {
    let mut file = match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let size = file.metadata()?.len();
    if size == 0 {
        return Ok(());
    }
    let mut last = [0u8; 1];
    file.seek(SeekFrom::End(-1))?;
    file.read_exact(&mut last)?;
    if last == *b"\n" {
        return Ok(());
    }
    file.rewind()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let kept = bytes.iter().rposition(|byte| *byte == b'\n');
    file.set_len(kept.map_or(0, |at| at as u64 + 1))
}

fn change_head(record: &Record, change: impl FnOnce(&mut Head)) -> io::Result<()> {
    let mut head = match record.head() {
        Ok(head) => head,
        Err(RecordError::Read { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
            Head::default()
        }
        Err(error) => return Err(io::Error::other(error)),
    };
    change(&mut head);
    std::fs::create_dir_all(&record.folder)?;
    replace(&record.head_file(), &serde_json::to_vec_pretty(&head)?)
}

/// Writes `path` whole, or leaves it as it was.
fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let beside = path.with_extension("new");
    match std::fs::remove_file(&beside) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    open(&beside)?.write_all(bytes)?;
    std::fs::rename(&beside, path)
}

impl fmt::Display for Record {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.id)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use glint_platform::seeds;

    use super::*;
    use crate::protocol::parse;
    use crate::test_chat::Folder;

    /// Lines written, a machine that takes some of them, links that break and Glints that close in
    /// between: the machine has every byte once, in order.
    #[test]
    fn random_breaks_lose_and_double_no_byte() {
        seeds::run(
            "glint-agent",
            "random_breaks",
            seeds::DEFAULT_ITERATIONS,
            |rng| {
                let mut written = Written::default();
                let (mut all, mut has) = (Vec::new(), Vec::new());
                // What the link carries, and how much of it the machine has not told of.
                let mut wire: Vec<u8> = Vec::new();
                for step in 0..200 {
                    match rng.weighted(&[4, 6, 3, 1, 1]) {
                        0 => {
                            let line = format!("{step}:{}", "é".repeat(rng.below(9)));
                            all.extend(line.bytes().chain(*b"\n"));
                            if let Some(line) = written.push(line, None) {
                                wire.extend(line.bytes().chain(*b"\n"));
                            }
                        }
                        1 => has.extend(wire.drain(..rng.below(wire.len() + 1))),
                        2 if written.open => {
                            let told = has.len() - rng.below(3).min(has.len());
                            if told as u64 >= written.base {
                                assert_eq!(written.took(told as u64), Vec::<Vec<u8>>::new());
                            }
                        }
                        // The link broke and is back, or the next Glint took the session up: what was
                        // under way is lost, and the machine says what it has.
                        _ => {
                            wire.clear();
                            let kept = serde_json::to_vec(&written).expect("kept");
                            written = serde_json::from_slice(&kept).expect("read");
                            let rest = written.took(has.len() as u64);
                            wire.extend(rest.into_iter().flatten());
                        }
                    }
                }
                wire.clear();
                written.open = false;
                has.extend(written.took(has.len() as u64).into_iter().flatten());
                assert_eq!(has, all);
            },
        );
    }

    /// The thread as its record has it. A moment is read back on another clock.
    fn plain(thread: &Thread) -> Value {
        fn still(value: &mut Value) {
            match value {
                Value::Number(at) if at.as_u64().is_some_and(|at| at > 1_000_000_000_000) => {
                    *value = Value::Null;
                }
                Value::Array(values) => values.iter_mut().for_each(still),
                Value::Object(values) => values.values_mut().for_each(still),
                _ => {}
            }
        }
        let mut value = serde_json::json!([thread, thread.entries()]);
        still(&mut value);
        value
    }

    /// A chat goes on at random and is kept now and then; Glint dies in the middle of a line. What
    /// is read back is the chat as it was kept last.
    #[test]
    fn random_chats_are_read_back_as_they_were_kept() {
        let folder = Folder::new("records");
        seeds::run(
            "glint-agent",
            "random_chats",
            seeds::DEFAULT_ITERATIONS,
            |rng| {
                let record = Record::new(&folder);
                let mut files = Files::default();
                let mut thread = Thread::new();
                let mut mark = None;
                let mut kept = plain(&thread);
                let mut said: Vec<EntryId> = Vec::new();
                for step in 0..60 {
                    let now = Instant::now();
                    match rng.weighted(&[3, 6, 3, 2, 1, 1, 5, 1]) {
                        0 => said.push(thread.push_user(&format!("ask {step}"), Vec::new(), now)),
                        1 => {
                            let line = serde_json::json!({"type": "assistant", "message": {
                            "id": format!("m-{}", step / 3),
                            "content": [{"type": "text", "text": format!("line {step}")}]}});
                            thread.apply(parse(&line.to_string()).expect("a line"), now);
                        }
                        2 => {
                            let line = serde_json::json!({"type": "assistant", "message": {
                            "id": format!("t-{step}"), "content": [{"type": "tool_use",
                                "id": format!("tool-{step}"), "name": "Bash",
                                "input": {"command": "ls"}}]}});
                            thread.apply(parse(&line.to_string()).expect("a line"), now);
                        }
                        3 => {
                            let line = r#"{"type":"result","subtype":"success","duration_ms":5}"#;
                            thread.apply(parse(line).expect("a line"), now);
                        }
                        4 => thread.push_notice(crate::thread::Level::Info, format!("note {step}")),
                        5 => {
                            if let Some(entry) = said.pop() {
                                thread.take_back(entry, now);
                            }
                        }
                        6 => {
                            let commit = Commit::of(&thread, mark, State::default(), None, None);
                            files.keep(&record, &commit).expect("kept");
                            mark = Some(thread.change_mark());
                            kept = plain(&thread);
                        }
                        _ => {
                            if mark.is_none() {
                                continue;
                            }
                            // The next line was being written, and the next Glint reads what is there.
                            let mut bytes = std::fs::read(record.file()).expect("the record");
                            let line = bytes.split(|byte| *byte == b'\n').next();
                            let half = line.map(|line| line[..rng.below(line.len())].to_vec());
                            bytes.extend(half.unwrap_or_default());
                            std::fs::write(record.file(), &bytes).expect("half a line");
                            files = Files::default();
                            let last = fold(&bytes, &record.file());
                            let entries =
                                last.entries.into_iter().map(|(_, entry)| entry).collect();
                            thread =
                                Thread::kept(last.thread, entries, Agent::Claude).expect("read");
                            assert_eq!(plain(&thread), kept);
                            mark = Some(thread.change_mark());
                            said.retain(|entry| thread.is_message(*entry));
                        }
                    }
                }
            },
        );
    }

    /// A long chat's file does not grow with each time it is kept, and reads the same.
    #[test]
    fn a_long_chat_is_written_anew() {
        let folder = Folder::new("long-record");
        let record = Record::new(&folder);
        let mut files = Files::default();
        let mut thread = Thread::new();
        let mut mark = None;
        let words = "words ".repeat(40_000);
        for step in 0..12 {
            // One reply, which grows: each time it is kept whole.
            let line = serde_json::json!({"type": "assistant", "message": {"id": format!("m-{step}"),
                "content": [{"type": "text", "text": words}]}});
            thread.apply(parse(&line.to_string()).expect("a line"), Instant::now());
            let first = thread.entries()[0].id;
            thread.remove_entry(first);
            let commit = Commit::of(&thread, mark, State::default(), None, None);
            files.keep(&record, &commit).expect("kept");
            mark = Some(thread.change_mark());
        }
        let size = std::fs::metadata(record.file()).expect("the record").len();
        assert!(size <= LARGE + words.len() as u64 * 2, "{size}");
    }

    #[test]
    fn the_persons_title_stays() {
        let folder = Folder::new("record-title");
        let record = Record::new(&folder);
        let keeps = |title: &str| {
            let head = Head {
                agent: "claude".into(),
                title: title.into(),
                ..Head::default()
            };
            let commit = Commit::of(&Thread::new(), None, State::default(), None, None);
            record.keep(commit, Some(head));
            list(&folder).remove(0).1.title().to_owned()
        };
        assert_eq!(keeps("Fix the caret"), "Fix the caret");
        record.rename(" The caret ");
        assert_eq!(keeps("Fix the caret blink"), "The caret");
        record.rename("");
        assert_eq!(keeps("Fix the caret blink"), "Fix the caret blink");
        // Other files are nobody's record.
        std::fs::write(folder.join("notes.txt"), "").expect("a file");
        assert_eq!(list(&folder).len(), 1);
    }

    /// What the session of a chat in the Trash still says does not bring its record back; the chat
    /// put back from there goes on.
    #[test]
    fn a_chat_in_the_trash_is_not_written_again() {
        let folder = Folder::new("record-trash");
        let bin = Folder::new("record-trash-bin");
        let record = Record::new(&folder);
        let keep = |title: &str| {
            let head = Head {
                agent: "claude".into(),
                title: title.into(),
                ..Head::default()
            };
            let commit = Commit::of(&Thread::new(), None, State::default(), None, None);
            record.keep(commit, Some(head));
        };
        let titles = || -> Vec<String> {
            let listed = list(&folder).into_iter();
            listed.map(|(_, head)| head.title).collect()
        };
        keep("Fix the caret");
        let files = record.let_go();
        let there = files.clone().map(|file| {
            let name = file.file_name().expect("a name").to_owned();
            bin.join(name)
        });
        for (file, there) in files.iter().zip(&there) {
            std::fs::rename(file, there).expect("to the Trash");
        }
        keep("Its last words");
        assert_eq!(titles(), Vec::<String>::new());
        for (file, there) in files.iter().zip(&there) {
            std::fs::rename(there, file).expect("put back");
        }
        record.load().expect("the chat");
        assert_eq!(titles(), ["Fix the caret"]);
        keep("Fix the caret blink");
        assert_eq!(titles(), ["Fix the caret blink"]);
    }
}
