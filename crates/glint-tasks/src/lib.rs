//! Local task documents and the compatibility reader for Markdown tasks.
//!
//! New tasks stay in the main checkout while their agents work on branches.
//! The Work tool and the command line share the same locking and update code.
//!
//! - [`json`]: versioned documents, agent commands, migration and backups.
//! - [`format`]: the shared read model and the legacy Markdown format.
//! - [`numbers`]: the next number in the configured directory.
//! - [`guest`]: a task that is on another machine: its copy there, and what goes between the two.
//! - [`index`]: discovery and edits, including older copies in worktrees.
//! - [`issue`]: a task made from an issue of a tracker, its copy and its link.
//! - [`links`]: session associations, positions and reviewer rounds.
//! - [`roles`]: a task's planner, builder and reviewer, the reviewer's findings, and the lessons a
//!   branch adds.
//! - [`activity`]: what happened to each task, with its time, on this machine.
//! - [`cli`]: `Glint task`, as its program runs it.
//! - [`cleanup`]: when a done task's worktree goes, and when it stays.
//! - [`fix`]: a step of a task that failed, and what its fixer agent is told.
//! - [`schedule`]: when a template repeats, `every:`.
//! - [`runs`]: the run made from a template and the template's `## Runs`.
//! - [`rounds`]: a task that works in rounds until its check passes.
//! - [`shell`]: how a project's own command line is run, and ended.
//! - [`README`]: the format for any agent, written next to a project's tasks.
//!
//! UI-independent: no GPUI, no tokio. git runs through `glint-project`'s [`Repository`] or,
//! for the batch reads of [`git`], through `glint_platform::process::Spawn`.
//!
//! [`Repository`]: glint_project::git::Repository

#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

use std::fmt;
use std::path::{Path, PathBuf};

use glint_project::git::{GitError, GitOptions};

pub mod activity;
pub mod cleanup;
pub mod cli;
pub mod fix;
pub mod format;
/// The body of the fuzz target (`fuzz/`): built for tests and with the `fuzzing` feature only.
#[cfg(any(test, feature = "fuzzing"))]
pub mod fuzzing;
mod git;
pub mod guest;
pub mod index;
pub mod issue;
pub mod json;
pub mod links;
pub mod loop_check;
pub mod loop_file;
pub mod numbers;
pub mod place;
mod readme;
pub mod roles;
pub mod rounds;
pub mod runner;
pub mod runs;
pub mod schedule;
pub mod shell;
pub mod take;

pub use format::{Fields, MachineChoice, Problem, SectionKind, Stage, TaskFile};
pub use index::{Artifact, Change, Index, Place, Task};
pub use links::Links;
pub use numbers::next_number;
pub use readme::{README, ensure_readme};
pub use roles::Role;
pub use take::{FileThere, bind_worktree, files_to_take, folder_of_number, release_main_copy};

/// The name of a task's own file in its folder.
pub const TASK_FILE: &str = "task.md";

/// `glint.work.folder` when it is not set: with Glint's other files in `.glint`.
pub const DEFAULT_FOLDER: &str = ".glint/tasks";

/// Where tasks were kept by default in earlier versions: a project that has tasks only there is
/// read from there until they are moved ([`place`]).
pub const LEGACY_FOLDER: &str = "tasks";

/// Where a project keeps tasks and imports specs from: the settings
/// `glint.work.folder` and `glint.work.alsoNumbered`, and how git is run.
#[derive(Clone, Debug)]
pub struct Config {
    /// The task folder, relative to the project (`tasks`).
    pub folder: PathBuf,
    /// Spec import folders relative to the project
    /// (`docs/specs` in Glint's own repository).
    pub also_numbered: Vec<PathBuf>,
    /// How git is run (its binary, environment, and whether the folder is trusted).
    pub git: GitOptions,
    /// The project's lessons file, relative to the project (`glint.work.lessons`).
    pub lessons: PathBuf,
    /// Copies of tasks in worktrees on other machines, read from their local mirrors as a
    /// worktree's are read from disk.
    pub machines: Vec<MachineCopy>,
    /// Where [`Config::machines`] come from when they are read off the UI thread: called
    /// once by [`index::Index::load`], which adds what it returns.
    pub machine_source: Option<MachineSource>,
}

/// What finds the copies of tasks on other machines: it reads their records from disk, so
/// it runs where the index is loaded, off the UI thread.
#[derive(Clone)]
pub struct MachineSource(pub std::sync::Arc<dyn Fn() -> Vec<MachineCopy> + Send + Sync>);

impl std::fmt::Debug for MachineSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MachineSource")
    }
}

/// Why the app could not write a file on another machine: its own error, whole.
pub type MachineError = Box<dyn std::error::Error + Send + Sync>;

/// What [`MachineCopy::write`] does: reads the file at the path (relative to the project's
/// folder in the worktree there, with `/`) there, changes its text with the function, writes
/// it back and commits it alone with the message, and gives the text written. The change is
/// made to the machine's text, not to the mirror's, which may be up to a sync behind what
/// the agent there wrote. Blocking: it goes over SSH.
pub type MachineWrite = std::sync::Arc<
    dyn Fn(&str, &dyn Fn(&str) -> String, &str) -> std::result::Result<String, MachineError>
        + Send
        + Sync,
>;

/// A worktree on another machine whose task folders this machine keeps a mirror of: the runner
/// reads the files there into the mirror, and the index reads the mirror as it reads a worktree on
/// disk. A change is written into the mirror and, through [`MachineCopy::write`], there, where it
/// is committed.
#[derive(Clone)]
pub struct MachineCopy {
    /// The machine's id (`glint.machines`).
    pub machine: String,
    /// The worktree's branch there.
    pub branch: String,
    /// The mirror of the project's folder in that worktree: its task folders are under
    /// `<mirror>/<tasks folder>/`.
    pub mirror: PathBuf,
    /// Writes and commits a file there.
    pub write: MachineWrite,
}

impl std::fmt::Debug for MachineCopy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MachineCopy")
            .field("machine", &self.machine)
            .field("branch", &self.branch)
            .field("mirror", &self.mirror)
            .finish_non_exhaustive()
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            folder: PathBuf::from(DEFAULT_FOLDER),
            also_numbered: Vec::new(),
            git: GitOptions::default(),
            lessons: PathBuf::from(roles::DEFAULT_LESSONS),
            machines: Vec::new(),
            machine_source: None,
        }
    }
}

impl Config {
    /// The layout of earlier versions: tasks in `tasks/`, lessons in `tasks/LESSONS.md`.
    pub fn legacy() -> Config {
        Config {
            folder: PathBuf::from(LEGACY_FOLDER),
            lessons: PathBuf::from(roles::LEGACY_LESSONS),
            ..Config::default()
        }
    }

    /// The settings' values; an empty folder means the default.
    pub fn new(folder: &str, also_numbered: &[String]) -> Config {
        let folder = folder.trim();
        Config {
            folder: PathBuf::from(if folder.is_empty() {
                DEFAULT_FOLDER
            } else {
                folder
            }),
            also_numbered: also_numbered.iter().map(PathBuf::from).collect(),
            git: GitOptions::default(),
            lessons: PathBuf::from(roles::DEFAULT_LESSONS),
            machines: Vec::new(),
            machine_source: None,
        }
    }

    /// This config with the lessons file `glint.work.lessons`; an empty one means the
    /// default.
    pub fn with_lessons(mut self, lessons: &str) -> Config {
        let lessons = lessons.trim();
        self.lessons = PathBuf::from(if lessons.is_empty() {
            roles::DEFAULT_LESSONS
        } else {
            lessons
        });
        self
    }

    /// The task folder as git names it inside the repository (`tasks`, `work/tasks`).
    pub fn git_folder(&self) -> String {
        git_path(&self.folder)
    }
}

/// A relative path as git writes it: `/` between folders.
pub(crate) fn git_path(path: &Path) -> String {
    path.components()
        .filter_map(|c| match c {
            std::path::Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// The number a task folder's or a spec's name starts with: three or more digits and `-`
/// (`065-tasks-format` → 65). `None` for any other name.
pub fn number_of(name: &str) -> Option<u32> {
    let digits = name.bytes().take_while(u8::is_ascii_digit).count();
    if digits < 3 || name.as_bytes().get(digits) != Some(&b'-') {
        return None;
    }
    name[..digits].parse().ok()
}

/// A number as a folder name starts with it: three digits, four past 999.
pub fn format_number(number: u32) -> String {
    format!("{number:03}")
}

/// A folder name's slug: what follows `NNN-`.
pub fn slug_of(name: &str) -> &str {
    let digits = name.bytes().take_while(u8::is_ascii_digit).count();
    name.get(digits + 1..).unwrap_or("")
}

/// The folder name of a new task: its number and a slug made from its title, the way a
/// worktree's name is made from a chat's first message.
pub fn folder_name(number: u32, title: &str) -> String {
    format!(
        "{}-{}",
        format_number(number),
        glint_project::git::worktree::name_from_message(title)
    )
}

/// What went wrong.
#[derive(Debug)]
pub enum Error {
    /// An operation on a task file failed.
    File(PathBuf, std::io::Error),
    /// A malformed task document.
    Json(PathBuf, serde_json::Error),
    /// git failed.
    Git(GitError),
    /// A file could not be read or written.
    Io(std::io::Error),
    /// The change is not allowed; the text says why, for the person.
    Refused(String),
    /// A change could not be written on the machine the task is on; nothing changed here.
    Machine {
        /// The machine's id (`glint.machines`).
        machine: String,
        /// The file there, relative to the project's folder.
        file: String,
        /// Why.
        source: MachineError,
    },
    /// The machine a task is on has no copy of it any more: somebody removed it there.
    CopyGone {
        /// The machine's name.
        machine: String,
    },
    /// A step of handing a task over ([`take`]) failed; nothing was removed from the main checkout.
    Step {
        /// Which step, in words ("commit it in the worktree").
        step: &'static str,
        /// Why.
        cause: Box<Error>,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::File(path, e) => write!(f, "{}: {e}", path.display()),
            Error::Json(path, e) => write!(f, "{}: line {}: {}", path.display(), e.line(), e),
            Error::Git(err) => write!(f, "{err}"),
            Error::Io(err) => write!(f, "{err}"),
            Error::Refused(why) => f.write_str(why),
            Error::Machine { source, .. } => write!(f, "{source}"),
            Error::CopyGone { machine } => {
                write!(f, "The task's copy is not on {machine} any more.")
            }
            Error::Step { step, cause } => write!(f, "Could not {step}: {cause}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json(_, e) => Some(e),
            Self::Io(e) | Self::File(_, e) => Some(e),
            Self::Git(e) => Some(e),
            Self::Step { cause, .. } => Some(cause),
            Self::Machine { source, .. } => Some(source.as_ref()),
            Self::Refused(_) | Self::CopyGone { .. } => None,
        }
    }
}

impl From<GitError> for Error {
    fn from(err: GitError) -> Self {
        Error::Git(err)
    }
}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Self {
        Error::Io(err)
    }
}

/// This crate's results.
pub type Result<T, E = Error> = std::result::Result<T, E>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_names() {
        assert_eq!(number_of("065-tasks-format"), Some(65));
        assert_eq!(number_of("065-tasks-format.md"), Some(65));
        assert_eq!(number_of("1000-big"), Some(1000));
        assert_eq!(number_of("65-short"), None);
        assert_eq!(number_of("065"), None);
        assert_eq!(number_of("README.md"), None);
        assert_eq!(number_of("_TEMPLATE.md"), None);
        assert_eq!(format_number(7), "007");
        assert_eq!(format_number(1000), "1000");
        assert_eq!(slug_of("065-tasks-format"), "tasks-format");
        assert_eq!(
            folder_name(66, "Почини мигание курсора"),
            "066-pochini-miganie-kursora"
        );
        assert_eq!(git_path(Path::new("work/tasks")), "work/tasks");
    }
}
