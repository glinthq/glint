//! A task that is on another machine.
//!
//! This machine holds the task: its folder stays where it is and stays the truth. The other
//! machine has a **copy** the agent there works with, in the clone's [`FOLDER`]: `task.json`, the
//! task's documents, [`ABOUT`] (who sent it) and [`JOURNAL`]. `Glint task …` in a copy checks the
//! command and makes it there as in any task, so an agent gets a refusal at once, and adds it to
//! the journal.
//!
//! [`exchange`] brings the two together, in this order: the documents, each compared with the
//! last exchanged version; the journal, whose new entries are made here through the same checked
//! commands; the task's state back, which [`receive`] puts in place there. The task's
//! `away.applied` is the number of the last entry its state has: it is written in one save with
//! what the entry did, so a stop at any moment neither loses an entry nor makes one twice. A stop
//! after a document went there and before that is known here can only make a later change of the
//! same lines on both sides a conflict, which keeps both versions.
//!
//! What comes from the other machine is not trusted to be well formed: a journal's line only ever
//! becomes one of the known commands, and a document's name is checked before it becomes a path.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::json::{self, Given, atomic};
use crate::{Error, MachineError, Result};

/// Where a clone keeps the copies of tasks other machines sent, beside its own tasks.
pub const FOLDER: &str = ".glint/guest-tasks";

/// The file in a copy that says whose task it is ([`About`]).
pub const ABOUT: &str = "guest.json";

/// The commands run in a copy, one JSON object a line. An entry's number is its line's, from 1.
pub const JOURNAL: &str = "journal.jsonl";

/// A document larger than this stays on its machine.
pub const MAX_DOCUMENT: u64 = 8 * 1024 * 1024;

/// A journal larger than this is not a journal an agent wrote.
const MAX_JOURNAL: usize = 32 * 1024 * 1024;

/// What the exchange remembers, in the folder it is given.
const REMEMBERED: &str = "exchange.json";

/// Whose task a copy is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    /// The key of the machine that sent the task.
    pub sender: String,
    /// The copy's id, new each time the task is put on a machine.
    pub guest: String,
    /// The name the sender has for the machine the copy is on.
    pub machine: String,
    /// The task's worktree there.
    pub checkout: String,
    /// How many folders the task's own is below the project on the sender: its links climb so
    /// many.
    pub depth: usize,
}

/// One command run in a copy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// When, in seconds since the Unix epoch.
    pub at: u64,
    /// Who (`claude builder`).
    pub actor: String,
    /// The stage the task was in for the agent.
    pub stage: String,
    /// The command (`["step", "2", "done"]`).
    pub args: Vec<String>,
    /// The text of the step the command names by number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
}

/// Whether `dir` is a copy of a task another machine holds.
pub fn is_copy(dir: &Path) -> bool {
    dir.join(ABOUT).is_file()
}

/// Whose copy `dir` is.
pub fn about(dir: &Path) -> Result<About> {
    let path = dir.join(ABOUT);
    let data = fs::read(&path).map_err(|e| Error::File(path.clone(), e))?;
    serde_json::from_slice(&data).map_err(|e| Error::Json(path, e))
}

/// Where a task is, when it is on another machine: the machine's id and the copy's.
pub fn away(document: &Value) -> Option<(&str, &str)> {
    let away = &document["away"];
    Some((away["machine"].as_str()?, away["guest"].as_str()?))
}

/// A new copy's id.
pub fn new_id() -> String {
    format!(
        "g-{}-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default(),
        std::process::id()
    )
}

/// The task of `here` is not in the copy it was taken to be in.
fn elsewhere(here: &Here) -> Error {
    Error::Refused(format!(
        "{} is no longer in the copy {} on {}",
        here.dir.display(),
        here.about.guest,
        here.about.machine
    ))
}

fn applied(document: &Value) -> u64 {
    document["away"]["applied"].as_u64().unwrap_or_default()
}

/// The journal's whole lines. What a stopped writer left without its end is not one yet; the next
/// writer ends it ([`append`]), and it is then a line that cannot be read, with a number of its own.
fn lines(journal: &[u8]) -> impl Iterator<Item = (u64, &[u8])> {
    let whole = journal
        .iter()
        .rposition(|b| *b == b'\n')
        .map_or(&journal[..0], |end| &journal[..end]);
    let empty = whole.is_empty() && !journal.starts_with(b"\n");
    whole
        .split(|b| *b == b'\n')
        .skip(usize::from(empty))
        .zip(1..)
        .map(|(line, n)| (n, line))
}

fn read_journal(dir: &Path) -> Result<Vec<u8>> {
    let path = dir.join(JOURNAL);
    match fs::read(&path) {
        Ok(data) => Ok(data),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(Error::File(path, e)),
    }
}

/// Adds `entry` after `journal`, what the file has now, and gives its number.
fn append(dir: &Path, journal: &[u8], entry: &Entry) -> Result<u64> {
    let path = dir.join(JOURNAL);
    if path.is_symlink() {
        return Err(Error::Refused(format!("{} is a link", path.display())));
    }
    let mut data = Vec::new();
    if !journal.is_empty() && !journal.ends_with(b"\n") {
        data.push(b'\n');
    }
    let before = lines(&[journal, &data].concat()).count();
    serde_json::to_writer(&mut data, entry).map_err(|e| Error::Json(path.clone(), e))?;
    data.push(b'\n');
    let write = || {
        let mut file = fs::File::options().create(true).append(true).open(&path)?;
        file.write_all(&data)?;
        file.sync_data()
    };
    write().map_err(|e| Error::File(path.clone(), e))?;
    Ok(before as u64 + 1)
}

/// Runs an agent's command in the copy `dir`: made in the copy, and added to its journal.
pub(crate) fn command(dir: &Path, args: &[&str], actor: &str) -> Result<()> {
    let _lock = json::lock(dir)?;
    let about = about(dir)?;
    let mut document = json::read(dir)?;
    let journal = read_journal(dir)?;
    let now = crate::activity::now();
    // A writer that stopped between the journal and the task left entries the task does not have.
    replay(dir, &mut document, &journal, &about, now);
    let entry = Entry {
        at: now,
        actor: actor.to_owned(),
        stage: document["stage"].as_str().unwrap_or_default().to_owned(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        step: match args {
            ["step", n, "done" | "open"] => n
                .parse::<usize>()
                .ok()
                .and_then(|n| document["steps"].get(n.checked_sub(1)?))
                .and_then(|step| step["text"].as_str())
                .map(str::to_owned),
            _ => None,
        },
    };
    let given = if let ["spec", path] = args {
        let file = in_checkout(Path::new(&about.checkout), json::project_document(path)?)?;
        if !file.is_file() {
            return Err(Error::Refused(format!(
                "Expected a Markdown file in the checkout: {}",
                file.display()
            )));
        }
        Given::Journal {
            step: None,
            depth: about.depth,
        }
    } else {
        Given::Typed
    };
    json::apply(dir, &mut document, args, actor, now, given)?;
    let number = append(dir, &journal, &entry)?;
    document["away"]["applied"] = json!(number);
    json::save(dir, &document)
}

/// `path` in `checkout`, when no link on the way leads out of it and it is no link itself.
fn in_checkout(checkout: &Path, path: &Path) -> Result<PathBuf> {
    let file = below(checkout, path)?;
    if file.is_symlink() {
        return Err(outside(path));
    }
    Ok(file)
}

fn outside(path: &Path) -> Error {
    Error::Refused(format!("{} is outside the checkout", path.display()))
}

/// `path` in `checkout`, when its folder is in it. The file itself may be a link, which is then
/// only ever replaced or left, never written through.
fn below(checkout: &Path, path: &Path) -> Result<PathBuf> {
    let file = checkout.join(path);
    let real = |path: &Path| {
        path.canonicalize()
            .map_err(|e| Error::File(path.to_path_buf(), e))
    };
    let inside = file
        .ancestors()
        .skip(1)
        .find(|folder| folder.exists())
        .map(real)
        .transpose()?
        .is_some_and(|folder| real(checkout).is_ok_and(|root| folder.starts_with(root)));
    if !inside {
        return Err(outside(path));
    }
    Ok(file)
}

/// Makes the journal's entries that `document` does not have yet. `dir` is the task's folder on
/// this machine: only the presence of its documents is asked. Returns whether there were any.
fn replay(dir: &Path, document: &mut Value, journal: &[u8], about: &About, now: u64) -> bool {
    let from = applied(document);
    let mut any = false;
    for (number, line) in lines(journal).filter(|(n, _)| *n > from) {
        any = true;
        if let Err(why) = replay_line(dir, document, line, about, now) {
            let event = json!({
                "task": document["number"], "at": now, "kind": "skipped",
                "machine": about.machine, "entry": number, "why": why,
            });
            push_event(document, event);
        }
        document["away"]["applied"] = json!(number);
    }
    any
}

fn push_event(document: &mut Value, event: Value) {
    if let Ok(events) = json::array(&mut document["activity"], "events") {
        events.push(event);
    }
}

/// What a journal may say a task was moved by: words, not a page.
fn short(text: &str, most: usize) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(most)
        .collect()
}

fn replay_line(
    dir: &Path,
    document: &mut Value,
    line: &[u8],
    about: &About,
    now: u64,
) -> Result<(), String> {
    let entry: Entry =
        serde_json::from_slice(line).map_err(|_| "The entry cannot be read.".to_owned())?;
    // An agent on Windows writes a path as Windows does.
    let path = match entry.args.as_slice() {
        [spec, path] if spec == "spec" => path.replace('\\', "/"),
        _ => String::new(),
    };
    let args = match entry.args.as_slice() {
        [spec, _] if spec == "spec" => vec!["spec", path.as_str()],
        args => args.iter().map(String::as_str).collect::<Vec<_>>(),
    };
    let actor = short(&entry.actor, 80);
    let at = entry.at.min(now);
    let set = match args.as_slice() {
        ["status", stage] => Some(*stage),
        ["ready"] => Some("ready"),
        ["reviewed"] => Some("reviewed"),
        _ => None,
    };
    if let Some(set) = set
        && document["stage"] != entry.stage.as_str()
    {
        let event = json!({
            "task": document["number"], "at": now, "kind": "late", "actor": actor,
            "machine": about.machine, "set": short(set, 40), "when": at,
            "stage": document["stage"],
        });
        push_event(document, event);
        return Ok(());
    }
    if let ["step", n, "done" | "open"] = args.as_slice()
        && n.parse::<usize>().is_ok()
        && let Some(step) = &entry.step
        && !document["steps"]
            .as_array()
            .is_some_and(|steps| steps.iter().any(|s| s["text"] == step.as_str()))
    {
        let event = json!({
            "task": document["number"], "at": now, "kind": "step-gone", "actor": actor,
            "machine": about.machine, "step": short(step, 400),
        });
        push_event(document, event);
        return Ok(());
    }
    let given = Given::Journal {
        step: entry.step.as_deref(),
        depth: about.depth,
    };
    json::apply(dir, document, &args, &actor, at, given).map_err(|e| e.to_string())
}

/// A document's bytes on their way: as text when they are, so a bundle can be read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Content {
    Text(String),
    Hex(String),
}

impl Content {
    fn new(data: &[u8]) -> Content {
        match std::str::from_utf8(data) {
            Ok(text) => Content::Text(text.to_owned()),
            Err(_) => Content::Hex(data.iter().map(|b| format!("{b:02x}")).collect()),
        }
    }

    fn bytes(&self) -> Result<Vec<u8>> {
        match self {
            Content::Text(text) => Ok(text.clone().into_bytes()),
            Content::Hex(hex) => hex
                .as_bytes()
                .chunks(2)
                .map(|pair| {
                    std::str::from_utf8(pair)
                        .ok()
                        .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                        .ok_or_else(|| Error::Refused("Expected hex in a document's bytes".into()))
                })
                .collect(),
        }
    }
}

/// Where a document of a task is.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Document {
    /// In the task's folder.
    Task(String),
    /// In the project, on the task's branch: a spec the task links.
    Project(String),
}

impl Document {
    fn name(&self) -> &str {
        match self {
            Document::Task(name) | Document::Project(name) => name,
        }
    }
}

/// A document sent to the other machine.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Sent {
    document: Document,
    /// `None`: it goes there too.
    content: Option<Content>,
    /// The mark of what the sender last saw there; anything else there stays.
    expected: Option<String>,
}

/// What [`receive`] is given: the task as the machine that holds it has it.
#[derive(Debug, Serialize, Deserialize)]
struct Bundle {
    about: About,
    /// The copy is new: whatever this sender left there before goes.
    place: bool,
    state: Value,
    documents: Vec<Sent>,
}

/// What [`receive`] answers.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Answer {
    /// The documents that had changed there since they were read, and so were left.
    kept: Vec<Document>,
}

/// A text or file by its length and a hash: enough to see that it changed.
fn mark(data: &[u8]) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in data {
        hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{}-{hash:016x}", data.len())
}

/// Whether a file of a task's folder goes between the machines: not the task's state, its locks or
/// what Glint keeps beside them, and only by a name every system can write.
fn is_document(name: &str) -> bool {
    let own = [
        json::FILE,
        json::LOCK,
        "task.json.owner",
        ABOUT,
        JOURNAL,
        crate::TASK_FILE,
    ];
    !own.iter().any(|file| name.eq_ignore_ascii_case(file))
        && !name.to_ascii_lowercase().ends_with(".tmp")
        && name.len() <= 200
        && name.split('/').count() <= 8
        && name.split('/').all(portable)
}

fn portable(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or_default().trim_end();
    let device = ["con", "prn", "aux", "nul"]
        .iter()
        .any(|name| stem.eq_ignore_ascii_case(name))
        || (stem.chars().count() == 4
            && ["com", "lpt"].iter().any(|port| {
                stem.get(..3)
                    .is_some_and(|start| start.eq_ignore_ascii_case(port))
            }));
    !part.is_empty()
        && !part.starts_with('.')
        && !part.ends_with(['.', ' '])
        && !device
        && !part
            .chars()
            .any(|c| c.is_control() || r#"<>:"|?*\"#.contains(c))
}

/// The documents of the task's folder `dir`, by name.
fn documents(dir: &Path) -> Result<Vec<String>> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) -> std::io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            let kind = entry.file_type()?;
            if kind.is_dir() && portable(&entry.file_name().to_string_lossy()) {
                walk(&entry.path(), &format!("{name}/"), out)?;
            } else if kind.is_file()
                && is_document(&name)
                && entry.metadata()?.len() <= MAX_DOCUMENT
            {
                out.push(name);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, "", &mut out).map_err(|e| Error::File(dir.to_path_buf(), e))?;
    out.sort();
    Ok(out)
}

fn read_file(path: &Path) -> Result<Option<Vec<u8>>> {
    // A link could name any file of this machine: it is no document.
    if path.is_symlink() {
        return Err(Error::Refused(format!("{} is a link", path.display())));
    }
    match fs::read(path) {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::File(path.to_path_buf(), e)),
    }
}

fn write_file(path: &Path, content: Option<&[u8]>) -> Result<()> {
    match content {
        Some(data) => {
            if let Some(folder) = path.parent() {
                fs::create_dir_all(folder).map_err(|e| Error::File(folder.to_path_buf(), e))?;
            }
            atomic(path, data)
        }
        None => match fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(Error::File(path.to_path_buf(), e))
            }
            _ => Ok(()),
        },
    }
}

/// Empties a copy's folder of what another copy left: its documents, the links among them, its
/// journal and its task.
fn clear(dir: &Path) -> Result<()> {
    fn links(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                out.push(entry.path());
            } else if kind.is_dir() {
                links(&entry.path(), out)?;
            }
        }
        Ok(())
    }
    let mut old: Vec<PathBuf> = documents(dir)?.iter().map(|name| dir.join(name)).collect();
    links(dir, &mut old).map_err(|e| Error::File(dir.to_path_buf(), e))?;
    old.extend([JOURNAL, json::FILE].map(|file| dir.join(file)));
    for path in old {
        write_file(&path, None)?;
    }
    Ok(())
}

/// The path of `document` under `dir`, a task's folder, or `checkout`, the project's. A link may be
/// there.
fn path_of(document: &Document, dir: &Path, checkout: &Path) -> Result<PathBuf> {
    match document {
        Document::Task(name) if is_document(name) => below(dir, Path::new(name)),
        Document::Project(name) if name.split('/').all(portable) => {
            below(checkout, json::project_document(name)?)
        }
        _ => Err(Error::Refused(format!(
            "{} is not a document of a task",
            document.name()
        ))),
    }
}

/// `Glint task receive`: puts the task as its machine sent it into the copy `dir`, under the
/// copy's lock, and makes again what the agent has done since. Returns what to print.
pub fn receive(dir: &Path, bundle: &[u8]) -> Result<String> {
    receive_with(dir, bundle, &|| Ok(()))
}

/// [`receive`], with `between` called between its steps: an error stops it there.
pub fn receive_with(dir: &Path, bundle: &[u8], between: &dyn Fn() -> Result<()>) -> Result<String> {
    let bundle: Bundle = serde_json::from_slice(bundle)
        .map_err(|e| Error::Json(PathBuf::from("Glint task receive"), e))?;
    json::check(&bundle.state)?;
    if dir.parent().is_none_or(|parent| !parent.ends_with(FOLDER)) {
        return Err(Error::Refused(format!(
            "{} is not a place for another machine's task",
            dir.display()
        )));
    }
    if bundle.place {
        fs::create_dir_all(dir).map_err(|e| Error::File(dir.to_path_buf(), e))?;
    }
    let there = if is_copy(dir) {
        Some(about(dir)?)
    } else {
        None
    };
    match &there {
        Some(there) if there.sender != bundle.about.sender => {
            return Err(Error::Refused(format!(
                "{} is a task another machine sent",
                dir.display()
            )));
        }
        Some(there) if !bundle.place && there.guest != bundle.about.guest => {
            return Err(Error::Refused(format!(
                "{} was sent to this machine again since: it is the copy {}, not {}",
                dir.display(),
                there.guest,
                bundle.about.guest
            )));
        }
        None if !bundle.place => {
            return Err(Error::Refused(format!(
                "{} is not a copy of a task",
                dir.display()
            )));
        }
        _ => {}
    }
    let _lock = json::lock(dir)?;
    // A copy that was placed whole already: its answer was lost on the way, and the agent may work.
    let again = there.is_some_and(|there| there.guest == bundle.about.guest);
    if bundle.place && !again {
        clear(dir)?;
        // A copy put there again goes on with its numbers: what the task has already of the one
        // that is gone keeps its lines here, empty.
        let had = usize::try_from(applied(&bundle.state)).unwrap_or(MAX_JOURNAL);
        if had > 0 {
            write_file(&dir.join(JOURNAL), Some(&vec![b'\n'; had.min(MAX_JOURNAL)]))?;
        }
        let about = serde_json::to_vec_pretty(&bundle.about)
            .map_err(|e| Error::Json(dir.join(ABOUT), e))?;
        atomic(&dir.join(ABOUT), &about)?;
    }
    between()?;
    let mut answer = Answer::default();
    for sent in &bundle.documents {
        let path = path_of(&sent.document, dir, Path::new(&bundle.about.checkout))?;
        let content = sent.content.as_ref().map(Content::bytes).transpose()?;
        let now = if !path.is_symlink() {
            read_file(&path)?
        } else if matches!(sent.document, Document::Task(_)) {
            // The agent linked a file of its worktree as the task's document. What is written here
            // replaces the link; the file it names stays as it is.
            fs::read(&path).ok()
        } else {
            answer.kept.push(sent.document.clone());
            continue;
        };
        if now == content {
            continue;
        }
        if now.as_deref().map(mark) != sent.expected {
            answer.kept.push(sent.document.clone());
            continue;
        }
        write_file(&path, content.as_deref())?;
        between()?;
    }
    let mut document = bundle.state;
    let journal = read_journal(dir)?;
    replay(
        dir,
        &mut document,
        &journal,
        &bundle.about,
        crate::activity::now(),
    );
    if !json::read(dir).is_ok_and(|now| now == document) {
        json::save(dir, &document)?;
    }
    serde_json::to_string(&answer).map_err(|e| Error::Json(dir.join(ABOUT), e))
}

/// A file on the other machine, as a listing has it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileThere {
    /// Its name in the listed folder, with `/`.
    pub name: String,
    /// Its size.
    pub len: u64,
    /// When it was written, in nanoseconds since the Unix epoch.
    pub modified: u64,
}

/// The machine a copy is on, as [`exchange`] reaches it. Every call may take a network's time.
pub trait Far {
    /// The files of the copy's folder.
    fn list(&self) -> Result<Vec<FileThere>, MachineError>;
    /// One file of the task's worktree, by its path in the project; `None` when it is not there.
    fn find(&self, path: &str) -> Result<Option<FileThere>, MachineError>;
    /// A file's bytes; `None` when it is not there any more.
    fn read(&self, file: &Document) -> Result<Option<Vec<u8>>, MachineError>;
    /// The journal's bytes.
    fn journal(&self) -> Result<Vec<u8>, MachineError>;
    /// Runs `Glint task receive` in the copy with `bundle` and returns what it printed.
    fn receive(&self, bundle: &[u8]) -> Result<Vec<u8>, MachineError>;
    /// Called between the steps of an exchange: an error stops it there, and the next one goes on.
    fn between(&self) -> Result<(), MachineError> {
        Ok(())
    }
}

/// What an exchange works on, on this machine.
#[derive(Clone, Debug)]
pub struct Here {
    /// The task's folder.
    pub dir: PathBuf,
    /// The project's folder.
    pub project: PathBuf,
    /// Where the exchange keeps what it remembers of this copy.
    pub kept: PathBuf,
    /// The mirror of the project's folder there: a spec the task links in the project is in it.
    pub mirror: PathBuf,
    /// Whose copy it is; [`exchange`] checks its id against the task's.
    pub about: About,
    /// The git that merges a document changed on both sides, as the project's git runs.
    pub git: glint_project::git::GitOptions,
}

impl Here {
    /// Waits until nothing else exchanges or places the task, and holds it until it is dropped.
    /// Beside [`Here::kept`], which goes when the task is placed again.
    fn alone(&self) -> Result<fs::File> {
        let path = self.kept.with_added_extension("lock");
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder).map_err(|e| Error::File(folder.to_path_buf(), e))?;
        }
        let open = || {
            let file = fs::File::options()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&path)?;
            file.lock()?;
            Ok(file)
        };
        open().map_err(|e| Error::File(path.clone(), e))
    }
}

/// What an exchange did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Exchanged {
    /// The task or a document of it changed here.
    pub here: bool,
    /// Something was sent there.
    pub there: bool,
}

/// What is remembered between two exchanges.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Remembered {
    /// Each file there as the listing had it when it was last read.
    seen: BTreeMap<String, FileThere>,
    /// The mark of the last state sent.
    sent: String,
    /// Documents being merged here: the version there that went into it becomes the kept one once
    /// the merged one is in place, which it is when it is no longer staged beside it.
    merging: BTreeSet<String>,
    /// When the last exchange ended, in seconds since the Unix epoch.
    at: u64,
}

/// The last exchanged documents and what goes with them.
struct Kept<'a> {
    here: &'a Here,
    remembered: Remembered,
}

impl Kept<'_> {
    fn load(here: &Here) -> Kept<'_> {
        // What cannot be read is as nothing: every file is then read and compared again.
        let remembered = fs::read(here.kept.join(REMEMBERED))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        Kept { here, remembered }
    }

    fn save(&self) -> Result<()> {
        let path = self.here.kept.join(REMEMBERED);
        let data = serde_json::to_vec_pretty(&self.remembered)
            .map_err(|e| Error::Json(path.clone(), e))?;
        write_file(&path, Some(&data))
    }

    fn base_path(&self, document: &Document) -> PathBuf {
        let folder = match document {
            Document::Task(_) => "task",
            Document::Project(_) => "project",
        };
        self.here
            .kept
            .join("base")
            .join(folder)
            .join(document.name())
    }

    fn base(&self, document: &Document) -> Result<Option<Vec<u8>>> {
        read_file(&self.base_path(document))
    }

    fn set_base(&self, document: &Document, content: Option<&[u8]>) -> Result<()> {
        write_file(&self.base_path(document), content)
    }
}

/// When the last exchange with a copy ended, from the folder it keeps things in.
pub fn last_exchange(kept: &Path) -> Option<std::time::SystemTime> {
    let data = fs::read(kept.join(REMEMBERED)).ok()?;
    let remembered: Remembered = serde_json::from_slice(&data).ok()?;
    (remembered.at > 0)
        .then(|| std::time::UNIX_EPOCH + std::time::Duration::from_secs(remembered.at))
}

/// Puts a new copy of the task on the machine and says in the task that it is there. `edit`
/// changes the task in the same save (its branch).
pub fn place(
    here: &Here,
    machine: &str,
    far: &dyn Far,
    edit: impl FnOnce(&mut Value) -> Result<()>,
) -> Result<()> {
    let _alone = here.alone()?;
    let away = json!({"machine": machine, "guest": here.about.guest, "applied": 0});
    put(here, machine, far, &away)?;
    json::update(&here.dir, |document| {
        edit(document)?;
        document["away"] = away;
        Ok(())
    })
}

/// Puts the copy the task is in there again: somebody removed it. It keeps its id and the numbers of
/// its journal, so nothing here changes, and when the answer is lost on its way the next exchange
/// goes on with the copy that is there.
pub fn place_again(here: &Here, far: &dyn Far) -> Result<()> {
    let _alone = here.alone()?;
    let document = json::read(&here.dir)?;
    let Some((machine, _)) = away(&document).filter(|(_, id)| *id == here.about.guest) else {
        return Err(elsewhere(here));
    };
    let files = far.list().map_err(|source| Error::Machine {
        machine: machine.to_owned(),
        file: FOLDER.to_owned(),
        source,
    })?;
    // Another exchange did it first.
    if files.iter().any(|file| file.name == ABOUT) {
        return Ok(());
    }
    put(here, machine, far, &document["away"])
}

/// Sends the whole task as a new copy that says `away`, and remembers what was sent.
fn put(here: &Here, machine: &str, far: &dyn Far, away: &Value) -> Result<()> {
    // What an earlier copy left would be compared with this one's documents.
    if here.kept.exists() {
        fs::remove_dir_all(&here.kept).map_err(|e| Error::File(here.kept.clone(), e))?;
    }
    fs::create_dir_all(&here.kept).map_err(|e| Error::File(here.kept.clone(), e))?;
    let mut state = json::read(&here.dir)?;
    // The copy says already that it is away: it is read there as it is here.
    state["away"] = away.clone();
    let mut contents = Vec::new();
    for name in documents(&here.dir)? {
        if let Some(data) = read_file(&here.dir.join(&name))? {
            contents.push((Document::Task(name), data));
        }
    }
    let bundle = Bundle {
        about: here.about.clone(),
        place: true,
        state,
        documents: contents
            .iter()
            .map(|(document, data)| Sent {
                document: document.clone(),
                content: Some(Content::new(data)),
                expected: None,
            })
            .collect(),
    };
    let answer = send(here, machine, far, &bundle)?;
    let kept = Kept {
        here,
        remembered: Remembered {
            at: crate::activity::now(),
            ..Remembered::default()
        },
    };
    // What the copy has otherwise is no version of ours: the next exchange compares the two.
    for (document, data) in &contents {
        if !answer.kept.contains(document) {
            kept.set_base(document, Some(data))?;
        }
    }
    kept.save()
}

/// Says in the task that its work began on `branch`, at the commit `start` there. `lacks`: what
/// the branch began from (`origin/main`) and how many commits only this machine has, which the
/// agent there does not see.
pub fn started(
    document: &mut Value,
    branch: &str,
    start: &str,
    lacks: Option<(&str, u32)>,
) -> Result<()> {
    json::set_branch(document, branch, start)?;
    if let Some((base, commits)) = lacks {
        let event = json!({
            "task": document["number"], "at": crate::activity::now(), "kind": "started-from",
            "base": base, "commits": commits,
        });
        push_event(document, event);
    }
    Ok(())
}

/// The task is on this machine again: it no longer names a copy. A task that names another copy
/// keeps it.
pub fn end(dir: &Path, guest: &str) -> Result<()> {
    json::update(dir, |document| {
        if away(document).is_some_and(|(_, id)| id == guest)
            && let Some(document) = document.as_object_mut()
        {
            document.remove("away");
        }
        Ok(())
    })
}

fn send(here: &Here, machine: &str, far: &dyn Far, bundle: &Bundle) -> Result<Answer> {
    let data = serde_json::to_vec(bundle).map_err(|e| Error::Json(here.dir.join(json::FILE), e))?;
    let there = |file: &str, source| Error::Machine {
        machine: machine.to_owned(),
        file: file.to_owned(),
        source,
    };
    let said = far.receive(&data).map_err(|e| there(json::FILE, e))?;
    serde_json::from_slice(&said).map_err(|e| there(json::FILE, e.into()))
}

/// Brings the task here and its copy there together (see the module's notes). A stop at any step
/// leaves both as they are, and the next exchange goes on from there. One at a time for a task:
/// a second one waits for the first.
pub fn exchange(here: &Here, far: &dyn Far) -> Result<Exchanged> {
    let document = json::read(&here.dir)?;
    let Some((machine, guest)) = away(&document) else {
        return Err(elsewhere(here));
    };
    if guest != here.about.guest {
        return Err(elsewhere(here));
    }
    let machine = machine.to_owned();
    let failed = |file: &str, source| Error::Machine {
        machine: machine.clone(),
        file: file.to_owned(),
        source,
    };
    let between = || far.between().map_err(|e| failed(json::FILE, e));
    let _alone = here.alone()?;
    fs::create_dir_all(&here.kept).map_err(|e| Error::File(here.kept.clone(), e))?;
    let mut kept = Kept::load(here);
    let mut done = Exchanged::default();
    let mut listing = BTreeMap::new();
    let files = far.list().map_err(|e| failed(FOLDER, e))?;
    if !files.iter().any(|file| file.name == ABOUT) {
        return Err(Error::CopyGone {
            machine: here.about.machine.clone(),
        });
    }
    for file in files {
        listing.insert(file.name.clone(), file);
    }
    between()?;

    // 1. The documents.
    let mut names: BTreeSet<Document> = documents(&here.dir)?
        .into_iter()
        .map(Document::Task)
        .collect();
    names.extend(
        listing
            .values()
            .filter(|file| is_document(&file.name) && file.len <= MAX_DOCUMENT)
            .map(|file| Document::Task(file.name.clone())),
    );
    if here.kept.join("base/task").is_dir() {
        names.extend(
            documents(&here.kept.join("base/task"))?
                .into_iter()
                .map(Document::Task),
        );
    }
    let mut sending = Vec::new();
    for document in names {
        let there = listing.get(document.name()).cloned();
        if there.as_ref().is_some_and(|file| file.len > MAX_DOCUMENT) {
            continue;
        }
        one_document(&mut kept, far, &document, there, &mut sending, &mut done)?;
        between()?;
    }

    json::update(&here.dir, |task| {
        json::link_documents(&here.dir, task);
        Ok(())
    })?;

    // 2. The journal.
    let journal = listing.get(JOURNAL).cloned();
    let known = kept.remembered.seen.get(JOURNAL).cloned();
    if journal != known
        && let Some(file) = journal
    {
        let data = far.journal().map_err(|e| failed(JOURNAL, e))?;
        if data.len() > MAX_JOURNAL {
            return Err(Error::Refused(format!(
                "The task's journal on {} is too large to read",
                here.about.machine
            )));
        }
        between()?;
        json::update(&here.dir, |document| {
            // Moved while the journal was on its way: its entries are of another copy.
            if away(document).is_none_or(|(_, id)| id != here.about.guest) {
                return Err(elsewhere(here));
            }
            done.here |= replay(
                &here.dir,
                document,
                &data,
                &here.about,
                crate::activity::now(),
            );
            Ok(())
        })?;
        kept.remembered.seen.insert(JOURNAL.to_owned(), file);
        between()?;
    }

    // A spec in the project, now that the journal has said which.
    let document = json::read(&here.dir)?;
    let linked = document["docs"]["spec"]
        .as_str()
        .and_then(|link| json::project_spec(&here.dir, &here.project, Path::new(link)))
        .map(crate::git_path);
    if let Some(path) =
        linked.filter(|path| path.split('/').all(portable) && json::project_document(path).is_ok())
    {
        let there = far.find(&path).map_err(|e| failed(&path, e))?;
        if there.as_ref().is_none_or(|file| file.len <= MAX_DOCUMENT) {
            let document = Document::Project(path);
            one_document(&mut kept, far, &document, there, &mut sending, &mut done)?;
        }
        between()?;
    }

    // 3. The state back.
    let document = json::read(&here.dir)?;
    if away(&document).is_none_or(|(_, id)| id != here.about.guest) {
        return Err(elsewhere(here));
    }
    let state = mark(document.to_string().as_bytes());
    if state != kept.remembered.sent || !sending.is_empty() {
        let bundle = Bundle {
            about: here.about.clone(),
            place: false,
            state: document,
            documents: sending,
        };
        let answer = send(here, &machine, far, &bundle)?;
        between()?;
        for sent in &bundle.documents {
            if !answer.kept.contains(&sent.document) {
                let content = sent.content.as_ref().map(Content::bytes).transpose()?;
                kept.set_base(&sent.document, content.as_deref())?;
                between()?;
            }
        }
        kept.remembered.sent = state;
        done.there = true;
    }
    kept.remembered.at = crate::activity::now();
    kept.save()?;
    Ok(done)
}

/// Brings one document's two versions together: here at once, there with what is sent at the end.
fn one_document(
    kept: &mut Kept<'_>,
    far: &dyn Far,
    document: &Document,
    there: Option<FileThere>,
    sending: &mut Vec<Sent>,
    done: &mut Exchanged,
) -> Result<()> {
    let here = kept.here;
    let failed = |source| Error::Machine {
        machine: here.about.machine.clone(),
        file: document.name().to_owned(),
        source,
    };
    let between = || far.between().map_err(failed);
    let project = matches!(document, Document::Project(_));
    if project {
        fs::create_dir_all(&here.mirror).map_err(|e| Error::File(here.mirror.clone(), e))?;
    }
    let path = path_of(document, &here.dir, &here.mirror)?;
    // A link here could name any file of this machine: it stays here, and so does what is there.
    if path.is_symlink() {
        return Ok(());
    }
    let ours = read_file(&path)?;
    let key = format!(
        "{}{}",
        if project { "project/" } else { "" },
        document.name()
    );
    let taken = here.kept.join("merged").join(mark(key.as_bytes()));
    // A hidden name in the same folder: one rename puts it in place, and it is no document.
    let staged = path.with_file_name(format!(".{}.merged.tmp", mark(key.as_bytes())));
    let mut base = kept.base(document)?;
    let known = there.is_some() && kept.remembered.seen.get(&key) == there.as_ref();
    let theirs = match &there {
        None => None,
        // As it was when it was last read, and that is what is kept.
        Some(_) if known => base.clone(),
        Some(_) => far.read(document).map_err(failed)?,
    };
    // A merge that stopped half-way. With the merged version in place, whatever the owner has added
    // to it since is a change made only here.
    if kept.remembered.merging.contains(&key) {
        if !staged.exists() {
            base = read_file(&taken)?.or(base);
            kept.set_base(document, base.as_deref())?;
        }
        kept.remembered.merging.remove(&key);
        kept.save()?;
    }
    if let Some(file) = there {
        kept.remembered.seen.insert(key.clone(), file);
    }
    let send = |sending: &mut Vec<Sent>, content: Option<&[u8]>| {
        sending.push(Sent {
            document: document.clone(),
            content: content.map(Content::new),
            expected: theirs.as_deref().map(mark),
        });
    };
    if ours == theirs {
        if base != ours {
            kept.set_base(document, ours.as_deref())?;
        }
        return Ok(());
    }
    match (&ours, &theirs) {
        // Gone there, by hand or with the folder: this machine holds the task's documents.
        (Some(ours), None) => send(sending, Some(ours)),
        // Deleted here and as it was there: it goes there too. The mirror of a spec is not
        // something a person deletes.
        (None, Some(_)) if theirs == base && !project => send(sending, None),
        (None, Some(new)) => {
            write_file(&path, Some(new))?;
            between()?;
            kept.set_base(document, Some(new))?;
            done.here = true;
        }
        (Some(ours), Some(_)) if theirs == base => send(sending, Some(ours)),
        (Some(_), Some(new)) if ours == base => {
            // An editor here may have written it since it was read.
            if read_file(&path)? != ours {
                kept.remembered.seen.remove(&key);
                return Ok(());
            }
            write_file(&path, Some(new))?;
            between()?;
            kept.set_base(document, Some(new))?;
            done.here = true;
        }
        (Some(mine), Some(new)) => {
            let union = *document == Document::Task("notes.md".into());
            let merged = merge(here, document.name(), mine, base.as_deref(), new, union)?;
            if read_file(&path)? != ours {
                kept.remembered.seen.remove(&key);
                return Ok(());
            }
            match merged {
                Some(merged) => {
                    write_file(&taken, Some(new))?;
                    write_file(&staged, Some(&merged))?;
                    between()?;
                    // Until the version is kept, a listing must not say it is.
                    let seen = kept.remembered.seen.remove(&key);
                    kept.remembered.merging.insert(key.clone());
                    kept.save()?;
                    between()?;
                    fs::rename(&staged, &path).map_err(|e| Error::File(path.clone(), e))?;
                    between()?;
                    kept.set_base(document, Some(new))?;
                    kept.remembered.merging.remove(&key);
                    if let Some(seen) = seen {
                        kept.remembered.seen.insert(key, seen);
                    }
                    send(sending, Some(&merged));
                }
                None => {
                    keep_beside(here, document, new, &between)?;
                    kept.set_base(document, Some(new))?;
                    send(sending, Some(mine));
                }
            }
            done.here = true;
        }
        (None, None) => {}
    }
    Ok(())
}

/// Both versions of a document in one, line by line, or `None` when they change the same lines.
/// With `union` such lines are all kept, this machine's first: notes are only ever added to.
fn merge(
    here: &Here,
    name: &str,
    ours: &[u8],
    base: Option<&[u8]>,
    theirs: &[u8],
    union: bool,
) -> Result<Option<Vec<u8>>> {
    if [ours, theirs]
        .iter()
        .any(|text| std::str::from_utf8(text).is_err() || text.contains(&0))
    {
        return Ok(None);
    }
    // An agent on Windows may write its own line ends: they are not a change of every line.
    let crlf = ours.windows(2).any(|pair| pair == b"\r\n");
    let plain = |text: &[u8]| String::from_utf8_lossy(text).replace("\r\n", "\n");
    let folder = here.kept.as_path();
    let mut files = Vec::new();
    for (side, text) in [
        ("ours", plain(ours)),
        ("base", plain(base.unwrap_or_default())),
        ("theirs", plain(theirs)),
    ] {
        let path = folder.join(format!("merge-{side}"));
        write_file(&path, Some(text.as_bytes()))?;
        files.push(path);
    }
    use glint_platform::process::Spawn as _;
    let mut git = glint_platform::process::command(&here.git.git_binary);
    if let Some(path) = here.git.program_path() {
        git.env("PATH", path);
    }
    git.envs(here.git.env.iter().map(|(key, value)| (key, value)));
    git.args(["merge-file", "-p", "-q"]);
    if union {
        git.arg("--union");
    }
    let output = git.args(&files).current_dir(folder).output_alone();
    for path in &files {
        write_file(path, None)?;
    }
    let output = output.map_err(|e| Error::File(here.git.git_binary.clone(), e))?;
    match output.status.code() {
        Some(0) => {
            let text = String::from_utf8_lossy(&output.stdout).into_owned();
            Ok(Some(
                if crlf {
                    text.replace('\n', "\r\n")
                } else {
                    text
                }
                .into_bytes(),
            ))
        }
        // The number of conflicts; an error is a negative code, 128 and more here.
        Some(1..128) => Ok(None),
        _ => Err(Error::Refused(format!(
            "Could not merge {}: {}",
            here.dir.join(name).display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ))),
    }
}

/// Puts the other machine's version of `document` into the task's folder beside this one's, with a
/// line in the activity. A version that is there already is not put there twice.
fn keep_beside(
    here: &Here,
    document: &Document,
    content: &[u8],
    between: &dyn Fn() -> Result<()>,
) -> Result<()> {
    let name = document.name().rsplit('/').next().unwrap_or_default();
    let folder = match document {
        Document::Task(path) => path.strip_suffix(name).unwrap_or_default(),
        Document::Project(_) => "",
    };
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, "md"));
    let machine = here
        .about
        .machine
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_lowercase();
    let machine = if machine.is_empty() {
        "other-machine".to_owned()
    } else {
        machine
    };
    let mut beside = String::new();
    for n in 1..1000 {
        let number = if n == 1 {
            String::new()
        } else {
            format!("-{n}")
        };
        beside = format!("{folder}{stem}.from-{machine}{number}.{extension}");
        match read_file(&here.dir.join(&beside))? {
            None => {
                write_file(&here.dir.join(&beside), Some(content))?;
                break;
            }
            Some(there) if there == content => break,
            Some(_) => {}
        }
    }
    between()?;
    json::update(&here.dir, |task| {
        let said = task["activity"]["events"].as_array().is_some_and(|events| {
            events
                .iter()
                .any(|e| e["kind"] == "kept-both" && e["beside"] == beside.as_str())
        });
        if !said {
            let event = json!({
                "task": task["number"], "at": crate::activity::now(), "kind": "kept-both",
                "machine": here.about.machine, "file": document.name(), "beside": beside,
            });
            push_event(task, event);
        }
        Ok(())
    })
}

/// Reads `Glint task receive`'s bundle, no longer than a task can be.
pub fn read_bundle(from: &mut dyn std::io::Read) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    let most = 64 * MAX_DOCUMENT;
    from.take(most + 1).read_to_end(&mut data)?;
    if data.len() as u64 > most {
        return Err(json::invalid("The task is too large to send"));
    }
    Ok(data)
}

#[cfg(any(test, feature = "fuzzing"))]
pub(crate) fn replay_for_fuzzing(document: &mut Value, journal: &[u8]) {
    let about = About {
        machine: "Home PC".into(),
        depth: 3,
        ..About::default()
    };
    replay(Path::new("no-such-folder"), document, journal, &about, 1);
}
