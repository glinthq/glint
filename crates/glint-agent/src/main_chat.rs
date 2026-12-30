//! A project's main chat, without the chat itself: what its agent is told, the project's memory,
//! and the record Glint keeps of it.
//!
//! - **The role** ([`Told`]) is one text of Glint's, given with the agent's other instructions
//!   as a session starts (`--append-system-prompt` for Claude Code, `developerInstructions` for
//!   Codex). The chats it starts are given the memory alone.
//! - **The memory** is `.glint/memory.md` in the project's main checkout ([`memory_file`]):
//!   Markdown, a fact to a line, which the person may read and edit. It is read as a session
//!   starts, only in a folder the person trusts, and read again before each write.
//! - **The record** ([`Record`]) says which chat is the project's main one across restarts. The
//!   chats it started and what waits for it are in the record of started chats
//!   ([`crate::children::family`]), under the same id.
//!
//! Everything here but [`Told`]'s making reads files: never on the UI thread, except the
//! [`Record`], which is small and read once a project.

use std::fmt;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde_json::{Value, json};

/// The most of the memory an agent is given, in bytes; a file this long takes no more facts.
pub const MEMORY_AT_MOST: usize = 16 * 1024;

/// What a new memory file begins with.
const HEADING: &str = "# Project memory\n\n";

/// The project's memory, in its main checkout.
pub fn memory_file(project: &Path) -> PathBuf {
    project.join(".glint").join("memory.md")
}

// ----- what the agent is told -----

/// What a chat is told beside Glint's other instructions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Told {
    /// The project's main checkout, whose memory it is given.
    pub project: PathBuf,
    /// It is the project's main chat: it is given the role too.
    pub is_main: bool,
}

/// The main chat's role. English, as every text of Glint's for agents is; the person reads it
/// nowhere, and a project adds to it by its own `CLAUDE.md` or `AGENTS.md`.
const ROLE: &str = "You are the main chat of this project in Glint, the editor this chat is in. \
The person writes to you about anything in the project, and you coordinate its work: you answer \
what is quick to answer, and hand the rest out. You do not edit files or change the repository \
yourself, not even for a small fix.

Where work goes:
- A question you can answer by reading a little: answer it.
- Small work (a fix, a review, a look into something): start a chat for it with start_chat. You \
need no permission from the person to start one for what they asked.
- A follow-up to work a chat already has: write to that chat with send_to_chat. list_chats says \
which chats there are.
- Large work, which needs a plan or takes many steps: make a task with create_task, when the \
person asked for that work. Your own ideas for tasks you only offer in words.
- A task moves to another stage (set_task_stage) only when the person asks you to move it: to In \
Progress, to Review, to Done or back. Otherwise say what waits for them, and leave it.
- A chat that changes code gets a worktree of its own (\"worktree\": true). Ask it to commit its \
work on its branch and to answer with the commit: what is not committed cannot be merged. Do not \
call a branch ready before you have that. It is merged only once the person says so.
- When you have no start_chat, the person has switched started chats off: say so instead of doing \
the work here.

What comes back: Glint writes to you when a chat you started finishes, fails, is stopped or waits \
for the person, and when a task you made waits for the person, is done or has failed. End your \
turn after handing work out; do not wait for it. A question a chat asks in words you may answer, \
or pass on what the person answers. A permission or a question card only the person can answer, \
in that chat.

How to answer: in the person's language, briefly, with the outcome first. Link the chats and the \
tasks you name by their ids: [Fix the caret blink](chat-3), [Move the settings](task-12).

Memory: keep what the person decides and prefers, and what a later chat would have to ask again, \
with the remember tool, a fact at a time; take out what no longer holds with forget. Never keep \
passwords, keys or other secrets. The chats you start read the memory too, and only you write it: \
keep what they report that is worth keeping.";

impl Told {
    /// What the agent is told: the role, when it is the main chat, and the memory, when there is
    /// one and the person trusts the folder. Empty when there is nothing to say. Reads files:
    /// never on the UI thread.
    pub fn text(&self) -> String {
        let role = self.is_main.then(|| ROLE.to_owned());
        role.into_iter()
            .chain(self.memory())
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    fn memory(&self) -> Option<String> {
        if !crate::program_path::trusted(&self.project) {
            return None;
        }
        let file = memory_file(&self.project);
        let (text, cut) = match first_of(&file) {
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
            Err(error) => {
                log::warn!("main chat: {}: {error}", file.display());
                return None;
            }
        };
        if text.trim().is_empty() {
            return None;
        }
        let whose = match self.is_main {
            true => "",
            false => {
                " Only the project's main chat writes it: say in your last message what is worth \
                 adding."
            }
        };
        let mut told = format!(
            "What is remembered about this project, from {}.{whose}\n\n<project-memory>\n{}\n\
             </project-memory>",
            file.display(),
            text.trim_end()
        );
        if cut {
            told.push_str(&format!(
                "\n\nThe file is longer than the {} KB given here: the rest is left out.",
                MEMORY_AT_MOST / 1024
            ));
        }
        Some(told)
    }
}

/// The beginning of `file` an agent is given, cut at a line's end, and whether it was cut.
fn first_of(file: &Path) -> io::Result<(String, bool)> {
    let mut bytes = Vec::new();
    std::fs::File::open(file)?
        .take(MEMORY_AT_MOST as u64 + 1)
        .read_to_end(&mut bytes)?;
    let cut = bytes.len() > MEMORY_AT_MOST;
    if cut {
        bytes.truncate(MEMORY_AT_MOST);
        // One line longer than all of it is cut where it is.
        if let Some(end) = bytes.iter().rposition(|byte| *byte == b'\n') {
            bytes.truncate(end + 1);
        }
    }
    Ok((String::from_utf8_lossy(&bytes).into_owned(), cut))
}

// ----- the memory -----

/// Why the memory was not changed, in words its agent can act on.
#[derive(Debug)]
pub enum MemoryError {
    /// The file could not be read or written.
    File {
        /// The memory file.
        path: PathBuf,
        /// What the system said.
        source: io::Error,
    },
    /// It is as long as it may be: nothing is added until something is taken out.
    Full,
    /// There is nothing in the fact to keep.
    Empty,
    /// No line says that.
    NoSuchLine(String),
    /// Several lines say that: these.
    ManyLines(Vec<String>),
}

impl fmt::Display for MemoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MemoryError::File { path, source } => {
                write!(
                    f,
                    "The memory {} could not be changed: {source}",
                    path.display()
                )
            }
            MemoryError::Full => write!(
                f,
                "The memory is full: it holds {} KB at most. Take out what no longer holds with \
                 forget, then call again. Nothing was added.",
                MEMORY_AT_MOST / 1024
            ),
            MemoryError::Empty => f.write_str("There is nothing to remember in that."),
            MemoryError::NoSuchLine(line) => write!(
                f,
                "No line of the memory says \"{line}\". Name one as it stands in the file, or a \
                 part only it has. Nothing was changed."
            ),
            MemoryError::ManyLines(lines) => write!(
                f,
                "Several lines of the memory say that. Name one of them whole; nothing was \
                 changed:\n{}",
                lines.join("\n")
            ),
        }
    }
}

impl std::error::Error for MemoryError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            MemoryError::File { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// One change of a memory at a time: each reads the file, and writes it whole.
static CHANGING: Mutex<()> = Mutex::new(());

/// Adds `fact` to the memory of the project at `project` as a line, or puts it in place of the
/// line `instead_of` names. The file is made with the first one. Returns the line as it stands.
pub fn remember(
    project: &Path,
    fact: &str,
    instead_of: Option<&str>,
) -> Result<String, MemoryError> {
    let fact = fact.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = format!("- {}", bare(&fact));
    if bare(&fact).is_empty() {
        return Err(MemoryError::Empty);
    }
    change(project, |text| {
        let new = match instead_of {
            Some(old) => {
                let at = find(text, old)?;
                let ending = &text[at.clone()][text[at.clone()].trim_end().len()..];
                format!("{}{line}{ending}{}", &text[..at.start], &text[at.end..])
            }
            // The same fact twice is one fact.
            None if text.lines().any(|known| bare(known) == bare(&line)) => return Ok(None),
            None => {
                let ending = if text.contains("\r\n") { "\r\n" } else { "\n" };
                let mut new = match text.trim().is_empty() {
                    true => HEADING.to_owned(),
                    false => text.to_owned(),
                };
                if !new.ends_with('\n') {
                    new.push_str(ending);
                }
                new.push_str(&line);
                new.push_str(ending);
                new
            }
        };
        // What the person made longer than that may still be put in fewer words.
        if new.len() > MEMORY_AT_MOST && new.len() >= text.len() {
            return Err(MemoryError::Full);
        }
        Ok(Some(new))
    })?;
    Ok(line)
}

/// Takes the line `fact` names out of the memory of the project at `project`, and returns it.
pub fn forget(project: &Path, fact: &str) -> Result<String, MemoryError> {
    let mut gone = String::new();
    change(project, |text| {
        let at = find(text, fact)?;
        gone = text[at.clone()].trim_end().to_owned();
        Ok(Some(format!("{}{}", &text[..at.start], &text[at.end..])))
    })?;
    Ok(gone)
}

/// Reads the memory, and writes it back as `edit` leaves it; `None`: as it was.
fn change(
    project: &Path,
    edit: impl FnOnce(&str) -> Result<Option<String>, MemoryError>,
) -> Result<(), MemoryError> {
    let path = memory_file(project);
    let _one_at_a_time = CHANGING.lock().unwrap_or_else(PoisonError::into_inner);
    let failed = |source| MemoryError::File {
        path: path.clone(),
        source,
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(failed(error)),
    };
    match edit(&text)? {
        Some(new) => write_whole(&path, new.as_bytes()).map_err(failed),
        None => Ok(()),
    }
}

/// A line without its list mark: what it says.
fn bare(line: &str) -> &str {
    let line = line.trim();
    match line.strip_prefix(['-', '*', '+']) {
        // "-5 degrees" and "**Bold**" begin with no list mark.
        Some(rest) if rest.is_empty() || rest.starts_with(char::is_whitespace) => rest.trim(),
        _ => line,
    }
}

/// Where in `text` the line is that `named` names, with its line's end: the one that says just
/// that, else the only one that has it in it.
fn find(text: &str, named: &str) -> Result<std::ops::Range<usize>, MemoryError> {
    let wanted = bare(named);
    let nothing = || MemoryError::NoSuchLine(named.trim().to_owned());
    if wanted.is_empty() {
        return Err(nothing());
    }
    let mut at = 0;
    let lines: Vec<(std::ops::Range<usize>, &str)> = text
        .split_inclusive('\n')
        .map(|line| {
            let start = at;
            at += line.len();
            (start..at, line)
        })
        .collect();
    if let Some((at, _)) = lines.iter().find(|(_, line)| bare(line) == wanted) {
        return Ok(at.clone());
    }
    let have: Vec<&(std::ops::Range<usize>, &str)> = lines
        .iter()
        .filter(|(_, line)| line.contains(wanted))
        .collect();
    match have.as_slice() {
        [] => Err(nothing()),
        [(at, _)] => Ok(at.clone()),
        many => Err(MemoryError::ManyLines(
            many.iter()
                .map(|(_, line)| line.trim_end().to_owned())
                .collect(),
        )),
    }
}

/// Writes `bytes` beside `file` and puts that in its place: a crash leaves the old file whole.
fn write_whole(file: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut beside = file.as_os_str().to_owned();
    beside.push(".tmp");
    let beside = PathBuf::from(beside);
    std::fs::write(&beside, bytes)?;
    std::fs::rename(&beside, file)
}

// ----- the record -----

/// Which chat is a project's main one: kept in Glint's data folder, a file a project.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    /// The id Glint gave it: also its family's in the record of started chats. Its agent's
    /// session changes (Continue in…, another profile, Start Over); this does not.
    pub id: String,
    /// The project's main checkout.
    pub project: PathBuf,
    /// The chat as a tab keeps one: its agent, profile, session, model, effort and mode.
    pub chat: Value,
}

/// Why a record does not read.
#[derive(Debug)]
pub enum RecordError {
    /// The file could not be read, written or moved.
    File {
        /// The record's file.
        path: PathBuf,
        /// What the system said.
        source: io::Error,
    },
    /// It is not JSON.
    NotJson {
        /// The record's file.
        path: PathBuf,
        /// Where it stops being JSON.
        source: serde_json::Error,
    },
    /// It has no such part.
    Without {
        /// The record's file.
        path: PathBuf,
        /// The part that is missing or is no such thing.
        part: &'static str,
    },
}

impl fmt::Display for RecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RecordError::File { path, source } => write!(f, "{}: {source}", path.display()),
            RecordError::NotJson { path, source } => write!(f, "{}: {source}", path.display()),
            RecordError::Without { path, part } => {
                write!(f, "{} has no \"{part}\" that reads", path.display())
            }
        }
    }
}

impl std::error::Error for RecordError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            RecordError::File { source, .. } => Some(source),
            RecordError::NotJson { source, .. } => Some(source),
            RecordError::Without { .. } => None,
        }
    }
}

impl Record {
    /// Reads the record in `file`; `None`: the project has no main chat yet.
    pub fn read(file: &Path) -> Result<Option<Self>, RecordError> {
        let bytes = match std::fs::read(file) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(RecordError::File {
                    path: file.to_path_buf(),
                    source,
                });
            }
        };
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|source| RecordError::NotJson {
                path: file.to_path_buf(),
                source,
            })?;
        let text = |part: &'static str| {
            value[part]
                .as_str()
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
                .ok_or(RecordError::Without {
                    path: file.to_path_buf(),
                    part,
                })
        };
        if !value["chat"].is_object() {
            return Err(RecordError::Without {
                path: file.to_path_buf(),
                part: "chat",
            });
        }
        Ok(Some(Record {
            id: text("id")?,
            project: PathBuf::from(text("project")?),
            chat: value["chat"].clone(),
        }))
    }

    /// Writes the record to `file`, whole.
    pub fn write(&self, file: &Path) -> Result<(), RecordError> {
        let value = json!({
            "id": self.id,
            "project": self.project,
            "chat": self.chat,
        });
        write_whole(file, value.to_string().as_bytes()).map_err(|source| RecordError::File {
            path: file.to_path_buf(),
            source,
        })
    }

    /// Moves a record that does not read out of the way, under a name no other has, and returns
    /// where it is now.
    pub fn set_aside(file: &Path) -> Result<PathBuf, RecordError> {
        let mut aside = file.with_extension("unreadable.json");
        let mut number = 2;
        while aside.exists() {
            aside = file.with_extension(format!("unreadable-{number}.json"));
            number += 1;
        }
        std::fs::rename(file, &aside).map_err(|source| RecordError::File {
            path: file.to_path_buf(),
            source,
        })?;
        Ok(aside)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(name: &str) -> PathBuf {
        let folder = glint_platform::temp::run_dir(&format!("glint-main-chat-{name}"));
        std::fs::remove_dir_all(&folder).ok();
        std::fs::create_dir_all(&folder).expect("the project");
        folder
    }

    fn memory(project: &Path) -> String {
        std::fs::read_to_string(memory_file(project)).expect("the memory")
    }

    /// Claude Code gets the role and the memory in `--append-system-prompt`, Codex in
    /// `developerInstructions`, beside Glint's other instructions; a chat the main one started gets
    /// the memory alone, and an ordinary chat neither.
    #[cfg(unix)]
    #[test]
    fn the_role_reaches_both_agents() {
        use crate::fake::{self, Step, codex as server};
        use crate::{Agent, Session};
        use std::time::{Duration, Instant};

        let project = project("role");
        remember(&project, "Releases go out on Fridays", None).expect("remembered");
        let run = |session: &mut Session| {
            session.send("Hello", &[], Instant::now());
            let started = Instant::now();
            while session.thread().is_running() {
                session.pump(Instant::now());
                assert!(
                    started.elapsed() < glint_platform::timing::HANG_GUARD,
                    "the turn never ended"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let claude = |name: &str, told: Option<Told>| {
            let dir = project.join(name);
            let script = fake::write(
                &dir,
                &[
                    Step::Read,
                    fake::initialized(),
                    fake::session_started("main-1"),
                    Step::Read,
                    Step::Say(
                        r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#
                            .into(),
                    ),
                ],
            )
            .expect("the stand-in CLI");
            let mut session = Session::new(&project, &script.display().to_string());
            session.set_told(told);
            run(&mut session);
            let args = fake::args(&dir);
            let prompt = args.split("--append-system-prompt\n").nth(1);
            prompt.expect("the prompt is appended").to_owned()
        };
        let codex = |name: &str, told: Option<Told>| {
            let dir = project.join(name);
            let mut steps = server::handshake(true);
            steps.extend(server::thread("th-1"));
            steps.extend(server::turn(5, "turn-1"));
            steps.extend(server::says("msg-1", "Done."));
            steps.extend(server::turn_ended("turn-1"));
            let script = fake::write(&dir, &steps).expect("the stand-in server");
            let mut session =
                Session::with_agent(Agent::Codex, &project, &script.display().to_string());
            session.set_told(told);
            run(&mut session);
            fake::received(&dir)
                .iter()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .find(|message| message["method"] == "thread/start")
                .and_then(|message| {
                    message["params"]["developerInstructions"]
                        .as_str()
                        .map(str::to_owned)
                })
                .expect("the instructions")
        };
        let told = |is_main| {
            Some(Told {
                project: project.clone(),
                is_main,
            })
        };
        let says = |text: &str| {
            assert!(text.starts_with(crate::links::FILE_LINKS), "{text}");
            (
                text.contains("You are the main chat of this project"),
                text.contains("Releases go out on Fridays")
                    && text.contains(&memory_file(&project).display().to_string()),
            )
        };
        assert_eq!(says(&claude("c-main", told(true))), (true, true));
        assert_eq!(says(&codex("x-main", told(true))), (true, true));
        assert_eq!(says(&claude("c-second", told(false))), (false, true));
        assert_eq!(says(&codex("x-second", told(false))), (false, true));
        assert_eq!(says(&claude("c-other", None)), (false, false));
        assert_eq!(says(&codex("x-other", None)), (false, false));
    }

    /// Past 16 KB the instructions hold the beginning, cut at a line, and a note; `remember` says
    /// the file is full until something is taken out.
    #[test]
    fn a_long_memory_is_cut_at_a_line() {
        let project = project("long");
        let told = Told {
            project: project.clone(),
            is_main: false,
        };
        assert_eq!(told.text(), "", "nothing is remembered yet");
        let fact = |n: usize| format!("Fact {n:04} о проекте: {}", "x".repeat(60));
        let mut kept = 0;
        let full = loop {
            match remember(&project, &fact(kept), None) {
                Ok(_) => kept += 1,
                Err(error) => break error,
            }
        };
        assert!(matches!(full, MemoryError::Full), "{full}");
        let whole = memory(&project);
        assert!(whole.len() <= MEMORY_AT_MOST);
        assert!(told.text().contains(&fact(kept - 1)));
        assert!(!told.text().contains("left out"));

        // The person wrote more than fits.
        let more: String = (kept..kept + 50)
            .map(|n| format!("- {}\n", fact(n)))
            .collect();
        std::fs::write(memory_file(&project), format!("{whole}{more}")).expect("written");
        let text = told.text();
        let given = text
            .split_once("<project-memory>\n")
            .and_then(|(_, rest)| rest.split_once("\n</project-memory>"))
            .map(|(given, _)| given)
            .expect("the memory");
        assert!(given.len() <= MEMORY_AT_MOST);
        assert!(format!("{whole}{more}").starts_with(&format!("{given}\n")));
        assert!(text.ends_with("the rest is left out."), "{text}");
        assert!(matches!(
            remember(&project, "One more", None),
            Err(MemoryError::Full)
        ));
        // Fewer words in place of a line go in all the same, and so does taking one out.
        remember(&project, "Short", Some(&fact(0))).expect("shorter");
        forget(&project, "Short").expect("taken out");
    }

    /// A line is named by what it says or by a part only it has; the rest of the file, the
    /// person's own lines among it, stays as it is.
    #[test]
    fn one_line_is_changed() {
        let project = project("lines");
        assert_eq!(
            remember(&project, "  Tabs,\nnot spaces ", None).expect("remembered"),
            "- Tabs, not spaces"
        );
        assert_eq!(memory(&project), "# Project memory\n\n- Tabs, not spaces\n");
        // The same twice is one line.
        remember(&project, "- Tabs, not spaces", None).expect("known");
        std::fs::write(
            memory_file(&project),
            "# Mine\r\n\r\nOur own words\r\n- Tabs, not spaces\r\n- Spaces in YAML",
        )
        .expect("written");
        remember(&project, "Ask before merging", None).expect("remembered");
        assert_eq!(
            memory(&project),
            "# Mine\r\n\r\nOur own words\r\n- Tabs, not spaces\r\n- Spaces in YAML\r\n- Ask before merging\r\n"
        );
        let many = forget(&project, "paces").expect_err("two lines");
        assert!(
            matches!(&many, MemoryError::ManyLines(lines) if lines.len() == 2),
            "{many}"
        );
        assert!(matches!(
            forget(&project, "Nobody said this"),
            Err(MemoryError::NoSuchLine(_))
        ));
        remember(&project, "Tabs in Makefiles", Some("Tabs, not spaces")).expect("replaced");
        assert_eq!(forget(&project, "YAML").expect("gone"), "- Spaces in YAML");
        assert_eq!(
            memory(&project),
            "# Mine\r\n\r\nOur own words\r\n- Tabs in Makefiles\r\n- Ask before merging\r\n"
        );
        assert!(matches!(
            remember(&project, " - ", None),
            Err(MemoryError::Empty)
        ));
    }

    #[test]
    fn a_record_comes_back_or_says_what_is_wrong() {
        let folder = project("record");
        let file = folder.join("main-chats").join("app.json");
        assert_eq!(Record::read(&file).expect("none yet"), None);
        let record = Record {
            id: "a1".into(),
            project: folder,
            chat: json!({ "agent": "claude", "session": "s-1" }),
        };
        record.write(&file).expect("written");
        assert_eq!(Record::read(&file).expect("read"), Some(record));
        for broken in [
            "{",
            r#"{"id":"a1","project":"/p"}"#,
            r#"{"project":"/p","chat":{}}"#,
        ] {
            std::fs::write(&file, broken).expect("written");
            Record::read(&file).expect_err(broken);
            let aside = Record::set_aside(&file).expect("set aside");
            assert_eq!(std::fs::read_to_string(aside).expect("kept"), broken);
            assert_eq!(Record::read(&file).expect("gone"), None);
        }
    }
}
