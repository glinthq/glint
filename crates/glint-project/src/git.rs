//! Git integration through the `git` command-line tool (no libgit2/gitoxide).
//!
//! Inherits everything from the user's git: hooks, signing, credential helpers, LFS filters,
//! worktrees, every config key. All calls are blocking — run them on a background thread.
//! Background reads pass `--no-optional-locks` so the IDE never takes `index.lock` while the
//! user runs git in the terminal.
//!
//! ```no_run
//! use glint_project::git::{Repository, StatusOptions, diff_hunks};
//! # fn main() -> Result<(), glint_project::git::GitError> {
//! let repo = Repository::discover("/path/to/project")?.expect("not a git repository");
//! let status = repo.status(StatusOptions::default())?;
//! println!("on {:?}, {} changes", status.branch.head, status.entries.len());
//! let base = repo.head_text("src/main.rs")?.unwrap_or_default();
//! let current = std::fs::read_to_string(repo.work_dir().join("src/main.rs")).unwrap();
//! for hunk in diff_hunks(&base, &current) {
//!     println!("{:?} rows {:?}", hunk.kind, hunk.rows);
//! }
//! # Ok(()) }
//! ```

pub mod blame;
mod cat_file;
pub mod clone;
mod commit;
mod compare;
mod diff;
pub mod file_history;
pub mod merge;
pub mod publish;
mod refs;
pub mod remote_machine;
pub mod remote_work;
mod status;
pub mod worktree;

use std::borrow::Cow;
use std::ffi::OsString;
use std::fmt;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output, Stdio};

use std::sync::{Arc, OnceLock};

use glint_platform::Platform;
use glint_platform::process::Spawn as _;
use parking_lot::Mutex;

pub use blame::{Blame, BlameCommit, BlameError, LineBlame, LineEdit};
use cat_file::CatFile;
pub use commit::{CommitDetails, CommitFile, CommitFileKind};
pub use compare::{CompareTarget, Comparison};
pub use diff::{DiffHunk, HunkKind, diff_hunks};
pub use file_history::{FILE_HISTORY_PAGE, FileCommit, FileHistory, FileHistoryError};
pub use refs::{CommitRef, GitRef, RefKind};
pub use status::{
    BranchInfo, ChangeKind, ConflictKind, FileState, StatusEntry, StatusMap, StatusReport,
    parse_porcelain_v2,
};

/// Errors from git commands.
#[derive(Debug)]
#[non_exhaustive]
pub enum GitError {
    /// The git executable could not be started (not installed or not on `PATH`).
    NotInstalled(std::io::Error),
    /// I/O while talking to git or reading repository files.
    Io(std::io::Error),
    /// git exited with an error.
    Command {
        /// The arguments (after the global flags).
        args: String,
        /// Exit code, if any.
        code: Option<i32>,
        /// What git printed on stderr.
        stderr: String,
    },
    /// Unexpected output.
    Parse(String),
    /// A path outside the work tree or one git cannot address (e.g. contains a newline).
    InvalidPath(PathBuf),
    /// An argument was rejected before running git (e.g. an empty commit message).
    InvalidArgument(&'static str),
}

impl GitError {
    fn spawn(err: std::io::Error) -> Self {
        if err.kind() == std::io::ErrorKind::NotFound {
            GitError::NotInstalled(err)
        } else {
            GitError::Io(err)
        }
    }
}

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GitError::NotInstalled(err) => write!(f, "git is not available: {err}"),
            GitError::Io(err) => write!(f, "git I/O error: {err}"),
            GitError::Command { args, code, stderr } => {
                write!(f, "`git {args}` failed")?;
                if let Some(code) = code {
                    write!(f, " (exit code {code})")?;
                }
                let stderr = stderr.trim();
                if !stderr.is_empty() {
                    write!(f, ": {stderr}")?;
                }
                Ok(())
            }
            GitError::Parse(message) => write!(f, "unexpected git output: {message}"),
            GitError::InvalidPath(path) => write!(f, "invalid path for git: {}", path.display()),
            GitError::InvalidArgument(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for GitError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            GitError::NotInstalled(err) | GitError::Io(err) => Some(err),
            _ => None,
        }
    }
}

/// How git is invoked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitOptions {
    /// The git executable (default `git`, resolved through `PATH`: [`GitOptions::path`] when
    /// it applies, else this process's).
    pub git_binary: PathBuf,
    /// Extra environment for every git process (askpass, for example). Applied after
    /// [`GitOptions::path`], so a `PATH` here wins.
    pub env: Vec<(OsString, OsString)>,
    /// The `PATH` git runs with, and with it the programs git runs: hooks (`npm` in a husky
    /// hook), filters (`git-lfs`) and credential helpers (`gh`). The app passes the login
    /// shell's, which an app started from Finder or the Dock lacks. `None`: this process's
    /// own. Not used where [`GitOptions::untrusted`] holds: such a repository runs none of
    /// those programs, and a relative entry of a shell's `PATH` (`.`, `node_modules/.bin`)
    /// would let the folder's own files stand in for git, ssh or gpg.
    pub path: Option<GitPath>,
    /// Harden against a malicious repository config: no hooks, no fsmonitor, no clean/smudge
    /// filter drivers, no external diff, no custom ssh, signing or credential programs. Use
    /// for folders the user has not trusted yet.
    pub untrusted: bool,
}

impl GitOptions {
    /// The `PATH` the person's programs get for this repository: git and what it runs, and
    /// a program that runs git there (`gh`). [`GitOptions::path`], asked now (it may wait
    /// for the login shell, so not on the UI thread); `None` where the folder is not
    /// trusted or no path was given: this process's own.
    pub fn program_path(&self) -> Option<OsString> {
        self.path
            .as_ref()
            .filter(|_| !self.untrusted)
            .map(GitPath::get)
    }
}

impl Default for GitOptions {
    fn default() -> Self {
        Self {
            git_binary: PathBuf::from("git"),
            env: Vec::new(),
            path: None,
            untrusted: false,
        }
    }
}

/// Where [`GitOptions::path`] comes from: asked each time a git process starts, on the
/// thread that starts it. Git calls block and run off the UI thread, and the one read made
/// on it, [`Repository::head`], does not ask; so a source that waits (the login shell's
/// `PATH` takes seconds the first time) never freezes the window. It should keep its
/// answer, since git runs often.
#[derive(Clone)]
pub struct GitPath(Arc<dyn Fn() -> OsString + Send + Sync>);

impl GitPath {
    /// A `PATH` asked of `source` each time git starts.
    pub fn new(source: impl Fn() -> OsString + Send + Sync + 'static) -> Self {
        Self(Arc::new(source))
    }

    /// The `PATH` (asks the source; may block while it answers).
    pub fn get(&self) -> OsString {
        (self.0)()
    }
}

impl fmt::Debug for GitPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GitPath(..)")
    }
}

/// Two sources are equal when they are the same one (a clone): what they answer is not
/// asked, since asking may wait.
impl PartialEq for GitPath {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for GitPath {}

/// What `HEAD` points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Head {
    /// On a branch with at least one commit.
    Branch {
        /// Short branch name (`main`, `feature/x`).
        name: String,
        /// Commit id.
        oid: String,
    },
    /// On a branch without commits yet.
    Unborn {
        /// Short branch name.
        name: String,
    },
    /// Detached at a commit.
    Detached {
        /// Commit id.
        oid: String,
    },
}

impl Head {
    /// The branch name, if on a branch.
    pub fn branch_name(&self) -> Option<&str> {
        match self {
            Head::Branch { name, .. } | Head::Unborn { name } => Some(name),
            Head::Detached { .. } => None,
        }
    }

    /// The commit id, if there is one.
    pub fn oid(&self) -> Option<&str> {
        match self {
            Head::Branch { oid, .. } | Head::Detached { oid } => Some(oid),
            Head::Unborn { .. } => None,
        }
    }

    /// Text for the title bar: branch name, or the short commit id when detached.
    pub fn label(&self) -> String {
        match self {
            Head::Branch { name, .. } | Head::Unborn { name } => name.clone(),
            Head::Detached { oid } => oid.chars().take(8).collect(),
        }
    }
}

/// Options for [`Repository::status`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusOptions {
    /// Report untracked files (each file, not collapsed directories).
    pub untracked: bool,
    /// Report ignored files (`--ignored=matching`).
    pub ignored: bool,
}

impl Default for StatusOptions {
    fn default() -> Self {
        Self {
            untracked: true,
            ignored: false,
        }
    }
}

/// Options for [`Repository::commit`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CommitOptions {
    /// `--amend` the previous commit.
    pub amend: bool,
    /// `--allow-empty`.
    pub allow_empty: bool,
    /// `--signoff`.
    pub signoff: bool,
}

/// Upstream tracking state of the current branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upstream {
    /// Upstream name, e.g. `origin/main`.
    pub name: String,
    /// Local commits not on the upstream.
    pub ahead: u32,
    /// Upstream commits not merged locally.
    pub behind: u32,
}

/// A remote of the repository and the URL git fetches it from ([`Repository::remotes`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    /// The remote's name, e.g. `origin`.
    pub name: String,
    /// Its fetch URL as git uses it (after `url.<base>.insteadOf`), user info included as written:
    /// show it only through something that drops that.
    pub url: String,
}

/// One commit of [`Repository::log`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitInfo {
    /// Full commit id.
    pub oid: String,
    /// Abbreviated commit id.
    pub short_oid: String,
    /// Author name.
    pub author_name: String,
    /// Author e-mail.
    pub author_email: String,
    /// Author time, seconds since the Unix epoch.
    pub time: i64,
    /// First line of the message.
    pub summary: String,
    /// The message after its first line (empty when there is none).
    pub body: String,
    /// Author time in the local zone, `YYYY-MM-DD HH:MM`.
    pub date: String,
    /// Parent ids: none for a root commit, two or more for a merge.
    pub parents: Vec<String>,
    /// Branches and tags that point at it, as git orders them (the checked-out
    /// branch first).
    pub refs: Vec<CommitRef>,
}

/// What a commit changed, in totals ([`Repository::commit_totals`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChangeTotals {
    /// Files changed.
    pub files: usize,
    /// Lines added over its text files.
    pub added: u32,
    /// Lines removed.
    pub removed: u32,
}

/// Which commits a history shows ([`Repository::log_graph_reader`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum LogScope {
    /// What is checked out, with its upstream and the remote's default branch
    /// (`origin/HEAD`) where there are any: the work at hand next to what it
    /// started from and where it goes.
    #[default]
    Auto,
    /// Every branch, remote branch and tag.
    All,
    /// One ref, by its full name (`refs/heads/main`, `refs/remotes/origin/main`,
    /// `refs/tags/v1`).
    Ref(String),
}

/// A git work tree. `Send + Sync`: share it behind an `Arc` and call it from background
/// threads; blob reads are serialized through one persistent `git cat-file --batch` child.
pub struct Repository {
    work_dir: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
    options: GitOptions,
    cat_file: Mutex<Option<CatFile>>,
    /// Filter drivers configured for this repository (untrusted mode disables them).
    filter_drivers: OnceLock<Vec<String>>,
}

impl fmt::Debug for Repository {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Repository")
            .field("work_dir", &self.work_dir)
            .field("git_dir", &self.git_dir)
            .field("common_dir", &self.common_dir)
            .finish_non_exhaustive()
    }
}

/// True when `dir` looks like a git directory (`HEAD` plus objects or a `commondir` link).
fn is_git_dir(dir: &Path) -> bool {
    dir.join("HEAD").is_file() && (dir.join("objects").is_dir() || dir.join("commondir").is_file())
}

/// Resolves a `.git` entry (directory, or a `gitdir: <path>` file for linked worktrees and
/// submodules) to the git directory.
fn resolve_dot_git(dot_git: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(dot_git).ok()?;
    if meta.is_dir() {
        return is_git_dir(dot_git).then(|| dot_git.to_path_buf());
    }
    let text = std::fs::read_to_string(dot_git).ok()?;
    let target = text.lines().next()?.strip_prefix("gitdir:")?.trim();
    let base = dot_git.parent()?;
    let git_dir = normalize(&base.join(target));
    is_git_dir(&git_dir).then_some(git_dir)
}

/// Lexically removes `.` and `..` components.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Environment variables that would redirect git to another repository, index or object
/// store (`git rev-parse --local-env-vars`). They are removed from every git process so an
/// IDE started from a git hook or a `GIT_DIR=... ` shell never touches the wrong repository.
pub(crate) const REPO_LOCAL_ENV: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_GRAFT_FILE",
    "GIT_SHALLOW_FILE",
    "GIT_NO_REPLACE_OBJECTS",
    "GIT_REPLACE_REF_BASE",
    "GIT_INTERNAL_SUPER_PREFIX",
    "GIT_QUARANTINE_PATH",
];

/// Parses `git config -z --get-regexp ^filter\.` output into filter driver names.
fn filter_driver_names(output: &[u8]) -> Vec<String> {
    let mut names: Vec<String> = output
        .split(|&b| b == 0)
        .filter_map(|record| {
            let key = record.split(|&b| b == b'\n').next()?;
            let key = std::str::from_utf8(key).ok()?;
            let rest = key.strip_prefix("filter.")?;
            let (name, _setting) = rest.rsplit_once('.')?;
            (!name.is_empty()).then(|| name.to_owned())
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The `core.hooksPath` that leaves git without hooks, for the repository whose git
/// directory is `git_dir`.
///
/// git runs `<hooksPath>/<hook>`, so this must be a path nothing can lie below, whatever
/// the folder being opened holds:
///
/// - macOS and Linux: `/dev/null`, a device only root can replace.
/// - Windows: the repository's own `HEAD`. It is a file (a folder without one is not
///   opened as a repository), and nothing lies below a file. The usual spellings do not
///   hold there. `/dev/null` is no device on Windows but the folder `\dev\null` of the
///   drive the repository is on, which may exist. And `NUL` is the null device only as
///   the last part of a path: `NUL\pre-commit` is a file in a folder named `NUL`, which
///   a drive or a share written by another system can hold.
fn no_hooks_path(platform: Platform, git_dir: &Path) -> OsString {
    if platform.is_windows() {
        git_dir.join("HEAD").into_os_string()
    } else {
        OsString::from("/dev/null")
    }
}

/// A repository-relative path the way git writes it: with `/` between folders on every
/// system. Only Windows needs a change. Elsewhere `\` is an ordinary character of a file
/// name, and replacing it would name another file.
fn git_path_text(platform: Platform, path: &str) -> Cow<'_, str> {
    if platform.is_windows() && path.contains('\\') {
        Cow::Owned(path.replace('\\', "/"))
    } else {
        Cow::Borrowed(path)
    }
}

fn is_hex_oid(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Repository {
    /// Finds the repository containing `path` (walks up the directory tree, like git).
    /// `Ok(None)` when `path` is not inside a work tree. No process is spawned.
    pub fn discover(path: impl AsRef<Path>) -> Result<Option<Self>, GitError> {
        Self::discover_with(path, GitOptions::default())
    }

    /// [`discover`](Self::discover) with custom [`GitOptions`].
    pub fn discover_with(
        path: impl AsRef<Path>,
        options: GitOptions,
    ) -> Result<Option<Self>, GitError> {
        let path = std::path::absolute(path.as_ref()).map_err(GitError::Io)?;
        let start = if path.is_file() {
            path.parent().map(Path::to_path_buf).unwrap_or(path)
        } else {
            path
        };
        for dir in start.ancestors() {
            if let Some(git_dir) = resolve_dot_git(&dir.join(".git")) {
                let common_dir = match std::fs::read_to_string(git_dir.join("commondir")) {
                    Ok(text) => normalize(&git_dir.join(text.trim())),
                    Err(_) => git_dir.clone(),
                };
                return Ok(Some(Self {
                    work_dir: dir.to_path_buf(),
                    git_dir,
                    common_dir,
                    options,
                    cat_file: Mutex::new(None),
                    filter_drivers: OnceLock::new(),
                }));
            }
        }
        Ok(None)
    }

    /// The work tree root.
    pub fn work_dir(&self) -> &Path {
        &self.work_dir
    }

    /// The git directory (`.git`, or `.git/worktrees/<name>` for a linked worktree).
    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    /// The directory shared by all worktrees (objects, refs, config).
    pub fn common_dir(&self) -> &Path {
        &self.common_dir
    }

    /// The options git is invoked with.
    pub fn options(&self) -> &GitOptions {
        &self.options
    }

    /// Converts an absolute or work-tree-relative path into the repository-relative form git
    /// expects (`/` separators, no `..`).
    pub fn relative_path(&self, path: &Path) -> Result<PathBuf, GitError> {
        let rel = if path.is_absolute() {
            match path.strip_prefix(&self.work_dir) {
                Ok(rel) => rel.to_path_buf(),
                // Same directory spelled differently (`/var` vs `/private/var` on macOS).
                Err(_) => {
                    let work_dir = std::fs::canonicalize(&self.work_dir).map_err(GitError::Io)?;
                    let (dir, name) = match std::fs::canonicalize(path) {
                        Ok(canonical) => (canonical, None),
                        Err(_) => (
                            path.parent()
                                .and_then(|p| std::fs::canonicalize(p).ok())
                                .ok_or_else(|| GitError::InvalidPath(path.to_path_buf()))?,
                            path.file_name(),
                        ),
                    };
                    let mut rel = dir
                        .strip_prefix(&work_dir)
                        .map_err(|_| GitError::InvalidPath(path.to_path_buf()))?
                        .to_path_buf();
                    rel.extend(name);
                    rel
                }
            }
        } else {
            path.to_path_buf()
        };
        if rel
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(GitError::InvalidPath(path.to_path_buf()));
        }
        Ok(normalize(&rel))
    }

    /// A bare `git` command for this work tree: user environment, minus variables that would
    /// point git at another repository. No console window opens for it on Windows.
    fn base_command(&self) -> Command {
        self.base_command_with(true)
    }

    /// [`Repository::base_command`]; `ask_path`: with [`GitOptions::path`] where it applies.
    /// Without it git keeps this process's `PATH`, which only a git that runs none of the
    /// person's programs may do.
    fn base_command_with(&self, ask_path: bool) -> Command {
        let mut command = glint_platform::command(&self.options.git_binary);
        // Set before the program is looked up: `git` itself is then the one the person's
        // terminal runs. An untrusted repository keeps this process's `PATH` (see
        // `GitOptions::path`).
        if ask_path && let Some(path) = self.options.program_path() {
            command.env("PATH", path);
        }
        command
            .current_dir(&self.work_dir)
            .envs(self.options.env.iter().map(|(k, v)| (k, v)))
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null());
        for var in REPO_LOCAL_ENV {
            command.env_remove(var);
        }
        command
    }

    /// Filter driver names from the repository configuration (read once; reading config never
    /// runs repository-controlled programs).
    fn filter_drivers(&self) -> &[String] {
        self.filter_drivers.get_or_init(|| {
            let output = self
                .base_command()
                .args(["config", "-z", "--get-regexp", r"^filter\."])
                .stderr(Stdio::null())
                .output_alone();
            match output {
                Ok(output) => filter_driver_names(&output.stdout),
                Err(err) => {
                    log::debug!("cannot list filter drivers: {err}");
                    Vec::new()
                }
            }
        })
    }

    fn command(&self) -> Command {
        self.command_with(true)
    }

    /// [`Repository::command`]; `ask_path` as for [`Repository::base_command_with`].
    fn command_with(&self, ask_path: bool) -> Command {
        let mut command = self.base_command_with(ask_path);
        command.args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "log.showSignature=false",
            "-c",
            "color.ui=false",
            "--no-optional-locks",
            "--no-pager",
        ]);
        if self.options.untrusted {
            let mut no_hooks = OsString::from("core.hooksPath=");
            no_hooks.push(no_hooks_path(Platform::native(), &self.git_dir));
            command.arg("-c").arg(no_hooks);
            command.args([
                "-c",
                "core.sshCommand=ssh",
                "-c",
                "credential.helper=",
                "-c",
                "protocol.ext.allow=never",
                "-c",
                "diff.external=",
                "-c",
                "gpg.program=gpg",
                "-c",
                "gpg.ssh.program=ssh-keygen",
                "-c",
                "gpg.x509.program=gpgsm",
            ]);
            // `git status`/`add` run clean filters; an empty command disables a driver.
            for name in self.filter_drivers() {
                for setting in ["clean", "smudge", "process"] {
                    command.arg("-c").arg(format!("filter.{name}.{setting}="));
                }
            }
        }
        command
    }

    fn check(args: &[&std::ffi::OsStr], output: Output) -> Result<Vec<u8>, GitError> {
        if output.status.success() {
            Ok(output.stdout)
        } else {
            Err(GitError::Command {
                args: args
                    .iter()
                    .map(|a| a.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join(" "),
                code: output.status.code(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            })
        }
    }

    /// Runs `git <args>` in the work tree and returns stdout.
    pub fn run<I, S>(&self, args: I) -> Result<Vec<u8>, GitError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        let args: Vec<OsString> = args.into_iter().map(|a| a.as_ref().to_owned()).collect();
        let output = self
            .command()
            .args(&args)
            .output_alone()
            .map_err(GitError::spawn)?;
        let refs: Vec<&std::ffi::OsStr> = args.iter().map(OsString::as_os_str).collect();
        Self::check(&refs, output)
    }

    /// Runs `git <args>` in the work tree and returns what it printed and its exit code,
    /// for commands whose answer comes with a non-zero code (`merge-tree` exits 1 when it
    /// finds conflicts). Only a git that cannot start is an error.
    fn run_raw<I, S>(&self, args: I) -> Result<Output, GitError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        self.command()
            .args(args)
            .output_alone()
            .map_err(GitError::spawn)
    }

    fn run_text<I, S>(&self, args: I) -> Result<String, GitError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        Ok(String::from_utf8_lossy(&self.run(args)?).trim().to_owned())
    }

    // ----- HEAD / branch -----

    /// What `HEAD` points at. Read from files (no process) unless the repository uses the
    /// reftable backend.
    pub fn head(&self) -> Result<Head, GitError> {
        let text = std::fs::read_to_string(self.git_dir.join("HEAD")).map_err(GitError::Io)?;
        let text = text.trim();
        if let Some(refname) = text.strip_prefix("ref: ") {
            if refname == "refs/heads/.invalid" {
                return self.head_via_cli();
            }
            let name = refname
                .strip_prefix("refs/heads/")
                .unwrap_or(refname)
                .to_owned();
            return Ok(match self.resolve_ref(refname, 0) {
                Some(oid) => Head::Branch { name, oid },
                None => Head::Unborn { name },
            });
        }
        if is_hex_oid(text) {
            return Ok(Head::Detached {
                oid: text.to_owned(),
            });
        }
        self.head_via_cli()
    }

    fn resolve_ref(&self, refname: &str, depth: u8) -> Option<String> {
        if depth > 5 {
            return None;
        }
        for base in [&self.git_dir, &self.common_dir] {
            if let Ok(text) = std::fs::read_to_string(base.join(refname)) {
                let text = text.trim();
                if let Some(target) = text.strip_prefix("ref: ") {
                    return self.resolve_ref(target, depth + 1);
                }
                if is_hex_oid(text) {
                    return Some(text.to_owned());
                }
            }
        }
        let packed = std::fs::read_to_string(self.common_dir.join("packed-refs")).ok()?;
        packed
            .lines()
            .filter(|line| !line.starts_with('#') && !line.starts_with('^'))
            .find_map(|line| {
                let (oid, name) = line.split_once(' ')?;
                (name == refname && is_hex_oid(oid)).then(|| oid.to_owned())
            })
    }

    /// `HEAD` through git, for the reftable backend. [`Repository::head`] is the cheap read
    /// callers make on the UI thread (a chat's worktree coming back), so this git does not
    /// ask for [`GitOptions::path`], which may wait seconds for the login shell:
    /// `rev-parse` and `symbolic-ref` run none of the person's programs.
    fn head_via_cli(&self) -> Result<Head, GitError> {
        let read = |args: &[&str]| -> Result<String, GitError> {
            let output = self
                .command_with(false)
                .args(args)
                .output_alone()
                .map_err(GitError::spawn)?;
            let refs: Vec<&std::ffi::OsStr> = args.iter().map(std::ffi::OsStr::new).collect();
            let stdout = Self::check(&refs, output)?;
            Ok(String::from_utf8_lossy(&stdout).trim().to_owned())
        };
        let oid = read(&["rev-parse", "-q", "--verify", "HEAD"]).ok();
        match read(&["symbolic-ref", "-q", "--short", "HEAD"]) {
            Ok(name) if !name.is_empty() => Ok(match oid {
                Some(oid) if !oid.is_empty() => Head::Branch { name, oid },
                _ => Head::Unborn { name },
            }),
            _ => oid
                .filter(|oid| !oid.is_empty())
                .map(|oid| Head::Detached { oid })
                .ok_or_else(|| GitError::Parse("cannot resolve HEAD".into())),
        }
    }

    /// The upstream of the current branch with ahead/behind counts; `None` without upstream.
    pub fn upstream(&self) -> Result<Option<Upstream>, GitError> {
        let Ok(name) = self.run_text([
            "rev-parse",
            "--abbrev-ref",
            "--symbolic-full-name",
            "@{upstream}",
        ]) else {
            return Ok(None);
        };
        let counts =
            self.run_text(["rev-list", "--left-right", "--count", "HEAD...@{upstream}"])?;
        let mut parts = counts.split_whitespace().map(str::parse::<u32>);
        match (parts.next(), parts.next()) {
            (Some(Ok(ahead)), Some(Ok(behind))) => Ok(Some(Upstream {
                name,
                ahead,
                behind,
            })),
            _ => Err(GitError::Parse(format!("rev-list counts: {counts}"))),
        }
    }

    /// The fetch URL of the remote `name`; `None` when there is no such remote.
    pub fn remote_url(&self, name: &str) -> Result<Option<String>, GitError> {
        // A name git would read as an option is no remote of ours.
        if name.is_empty() || name.starts_with('-') {
            return Ok(None);
        }
        let output = self.run_raw(["remote", "get-url", name])?;
        if !output.status.success() {
            return Ok(None);
        }
        let url = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        Ok((!url.is_empty()).then_some(url))
    }

    /// The remotes, in git's order, each with its fetch URL.
    pub fn remotes(&self) -> Result<Vec<Remote>, GitError> {
        let out = self.run(["remote", "-v"])?;
        let mut remotes: Vec<Remote> = Vec::new();
        for line in String::from_utf8_lossy(&out).lines() {
            // `origin\thttps://github.com/o/r.git (fetch)`, and for a partial clone
            // `… (fetch) [blob:none]`.
            let Some((name, rest)) = line.split_once('\t') else {
                continue;
            };
            let Some((url, _)) = rest.rsplit_once(" (fetch)") else {
                continue;
            };
            if !remotes.iter().any(|r| r.name == name) {
                remotes.push(Remote {
                    name: name.to_owned(),
                    url: url.to_owned(),
                });
            }
        }
        Ok(remotes)
    }

    /// Local branch names (short), sorted by git.
    pub fn branches(&self) -> Result<Vec<String>, GitError> {
        let out = self.run_text(["for-each-ref", "--format=%(refname:short)", "refs/heads/"])?;
        Ok(out
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect())
    }

    // ----- status -----

    /// `git status --porcelain=v2 --branch -z`: branch headers (incl. ahead/behind) and every
    /// changed path, renames with their origin, conflicts, untracked and optionally ignored
    /// files.
    pub fn status(&self, options: StatusOptions) -> Result<StatusReport, GitError> {
        let mut args = vec!["status", "--porcelain=v2", "--branch", "-z"];
        args.push(if options.untracked {
            "--untracked-files=all"
        } else {
            "--untracked-files=no"
        });
        if options.ignored {
            args.push("--ignored=matching");
        }
        parse_porcelain_v2(&self.run(&args)?)
    }

    /// The status of the file `path` alone; `None`: git sees no change in it. The new name of a
    /// renamed file is an added one here.
    pub fn file_status(&self, path: impl AsRef<Path>) -> Result<Option<StatusEntry>, GitError> {
        let path = self.relative_path(path.as_ref())?;
        let output = self.run([
            "--literal-pathspecs".as_ref(),
            "status".as_ref(),
            "--porcelain=v2".as_ref(),
            "-z".as_ref(),
            "--untracked-files=all".as_ref(),
            "--".as_ref(),
            path.as_os_str(),
        ])?;
        Ok(parse_porcelain_v2(&output)?.entries.into_iter().next())
    }

    // ----- blobs -----

    fn read_blob(&self, spec: &str, reads_index: bool) -> Result<Option<Vec<u8>>, GitError> {
        let index_path = self.git_dir.join("index");
        let index = reads_index.then_some(index_path.as_path());
        let mut guard = self.cat_file.lock();
        for attempt in 0..2 {
            let stale = guard
                .as_ref()
                .is_some_and(|cf| reads_index && cf.index_is_stale(&index_path));
            if guard.is_none() || stale {
                *guard = Some(CatFile::spawn(self.command())?);
            }
            let Some(cat_file) = guard.as_mut() else {
                continue;
            };
            match cat_file.read(spec, index) {
                Ok(data) => return Ok(data),
                Err(GitError::Io(err)) if attempt == 0 => {
                    log::debug!("git cat-file died ({err}), restarting");
                    *guard = None;
                }
                Err(err) => {
                    *guard = None;
                    return Err(err);
                }
            }
        }
        Err(GitError::Parse("git cat-file is not responding".into()))
    }

    fn blob_spec(&self, prefix: &str, path: &Path) -> Result<String, GitError> {
        let rel = self.relative_path(path)?;
        let text = rel
            .to_str()
            .ok_or_else(|| GitError::InvalidPath(path.to_path_buf()))?;
        if text.is_empty() || text.contains('\n') {
            return Err(GitError::InvalidPath(path.to_path_buf()));
        }
        Ok(format!(
            "{prefix}{}",
            git_path_text(Platform::native(), text)
        ))
    }

    /// Raw bytes of `path` at `HEAD` (`None` when the file is not in HEAD or HEAD is unborn).
    pub fn head_blob(&self, path: impl AsRef<Path>) -> Result<Option<Vec<u8>>, GitError> {
        let spec = self.blob_spec("HEAD:", path.as_ref())?;
        self.read_blob(&spec, false)
    }

    /// Raw bytes of `path` in the index (stage 0; `None` when not staged/tracked).
    pub fn index_blob(&self, path: impl AsRef<Path>) -> Result<Option<Vec<u8>>, GitError> {
        let spec = self.blob_spec(":0:", path.as_ref())?;
        self.read_blob(&spec, true)
    }

    /// Text of `path` at `HEAD` (lossy UTF-8) — the base for "changes since last commit".
    pub fn head_text(&self, path: impl AsRef<Path>) -> Result<Option<String>, GitError> {
        Ok(self
            .head_blob(path)?
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned()))
    }

    /// Text of `path` in the index (lossy UTF-8) — the base for "unstaged changes".
    pub fn index_text(&self, path: impl AsRef<Path>) -> Result<Option<String>, GitError> {
        Ok(self
            .index_blob(path)?
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned()))
    }

    // ----- staging & committing -----

    fn pathspec_args<P: AsRef<Path>>(&self, paths: &[P]) -> Result<Vec<OsString>, GitError> {
        paths
            .iter()
            .map(|p| {
                let rel = self.relative_path(p.as_ref())?;
                if rel.as_os_str().is_empty() {
                    Ok(OsString::from("."))
                } else {
                    Ok(rel.into_os_string())
                }
            })
            .collect()
    }

    /// Stages `paths` (files or directories), including deletions. No-op for an empty list.
    pub fn stage<P: AsRef<Path>>(&self, paths: &[P]) -> Result<(), GitError> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut args: Vec<OsString> = vec![
            "--literal-pathspecs".into(),
            "add".into(),
            "-A".into(),
            "--".into(),
        ];
        args.extend(self.pathspec_args(paths)?);
        self.run(&args).map(drop)
    }

    /// Stages every change in the work tree (`git add -A`).
    pub fn stage_all(&self) -> Result<(), GitError> {
        self.run(["add", "-A"]).map(drop)
    }

    /// Removes `paths` from the index, keeping work-tree changes (works before the first
    /// commit too). No-op for an empty list.
    pub fn unstage<P: AsRef<Path>>(&self, paths: &[P]) -> Result<(), GitError> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut args: Vec<OsString> = vec![
            "--literal-pathspecs".into(),
            "reset".into(),
            "-q".into(),
            "--".into(),
        ];
        args.extend(self.pathspec_args(paths)?);
        self.run(&args).map(drop)
    }

    /// Unstages everything (`git reset -q`).
    pub fn unstage_all(&self) -> Result<(), GitError> {
        self.run(["reset", "-q"]).map(drop)
    }

    /// Commits the index with `message` (hooks and signing follow the user's config) and
    /// returns the new commit id. With [`CommitOptions::amend`] an empty message keeps the
    /// previous one.
    pub fn commit(&self, message: &str, options: CommitOptions) -> Result<String, GitError> {
        let keep_message = message.trim().is_empty();
        if keep_message && !options.amend {
            return Err(GitError::InvalidArgument("the commit message is empty"));
        }
        let mut args = vec!["commit", "-q"];
        args.extend(if keep_message {
            ["--no-edit"].as_slice()
        } else {
            ["-F", "-"].as_slice()
        });
        if options.amend {
            args.push("--amend");
        }
        if options.allow_empty {
            args.push("--allow-empty");
        }
        if options.signoff {
            args.push("--signoff");
        }
        let mut child = self
            .command()
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn_alone()
            .map_err(GitError::spawn)?;
        // Feed the message from another thread: hooks may fill the stdout/stderr pipes before
        // git reads stdin, and a long message would then deadlock a sequential write.
        let stdin = child.stdin.take();
        let output = std::thread::scope(|scope| {
            let writer = scope.spawn(move || match stdin {
                Some(mut stdin) => stdin.write_all(message.as_bytes()),
                None => Ok(()),
            });
            let output = child.wait_with_output();
            let written = writer.join().unwrap_or(Ok(()));
            (output, written)
        });
        let output = match output {
            (Ok(output), _) if !output.status.success() => output,
            (Ok(output), Ok(())) => output,
            (Ok(_), Err(err)) | (Err(err), _) => return Err(GitError::Io(err)),
        };
        let refs: Vec<&std::ffi::OsStr> = args.iter().map(std::ffi::OsStr::new).collect();
        Self::check(&refs, output)?;
        self.run_text(["rev-parse", "HEAD"])
    }

    // ----- history -----

    /// The `limit` most recent commits reachable from HEAD (empty before the first commit).
    pub fn log(&self, limit: usize) -> Result<Vec<CommitInfo>, GitError> {
        if limit == 0 || matches!(self.head()?, Head::Unborn { .. }) {
            return Ok(Vec::new());
        }
        let mut args = log_args(Some(limit));
        args.push("--".into());
        let out = self.run(&args)?;
        parse_log(&String::from_utf8_lossy(&out))
    }

    /// The commits of `scope` for a graph: no commit comes before one of its children, and a line
    /// of history stays together (`--topo-order`). They are read as they are asked for: one
    /// `git log` runs for the whole history, and each [`LogReader::read`] takes the next commits it
    /// wrote. Nothing is read twice, and a history of thousands of commits costs one walk. `skip`
    /// commits from the newest are left out: a reader that goes on where an earlier one stopped. A
    /// scope whose ref is gone fails at the first read, and a history with no commit yet has
    /// nothing to read.
    pub fn log_graph_reader(&self, scope: &LogScope, skip: usize) -> Result<LogReader, GitError> {
        let revs = self.graph_revs(scope)?;
        if matches!(self.head()?, Head::Unborn { .. }) {
            return Ok(LogReader::empty());
        }
        let mut args = log_args(None);
        if skip > 0 {
            args.push(format!("--skip={skip}").into());
        }
        args.extend(revs);
        args.push("--".into());
        let mut child = self
            .command()
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            // Nothing reads it while the log is read, so a full pipe could stop git; a
            // failure is told by the exit code.
            .stderr(Stdio::null())
            .spawn_alone()
            .map_err(GitError::spawn)?;
        let out = child.stdout.take().map(std::io::BufReader::new);
        Ok(LogReader {
            child: Some(child),
            out,
            failed: None,
        })
    }

    /// The revisions and order [`Repository::log_graph_reader`] reads for `scope`.
    fn graph_revs(&self, scope: &LogScope) -> Result<Vec<OsString>, GitError> {
        let mut revs: Vec<OsString> = vec!["--topo-order".into()];
        match scope {
            LogScope::Auto => revs.extend(self.auto_revs().into_iter().map(OsString::from)),
            LogScope::All => revs.extend(
                ["HEAD", "--branches", "--remotes", "--tags"]
                    .into_iter()
                    .map(OsString::from),
            ),
            LogScope::Ref(name) => {
                if !name.starts_with("refs/") || name.contains(|c: char| c.is_whitespace()) {
                    return Err(GitError::InvalidArgument("not a full ref name"));
                }
                revs.push(name.into());
            }
        }
        Ok(revs)
    }

    /// What `oid` changed against `base` (its first parent; `None`: a root commit), in one
    /// `git diff-tree --numstat`: the totals a commit's card shows. A binary file counts as a file
    /// and adds no lines.
    pub fn commit_totals(&self, oid: &str, base: Option<&str>) -> Result<ChangeTotals, GitError> {
        commit::check_rev(oid)?;
        let mut args: Vec<&str> =
            vec!["diff-tree", "-r", "-z", "-M", "--no-commit-id", "--numstat"];
        match base {
            Some(base) => {
                commit::check_rev(base)?;
                // Two trees: a merge shows what it brought in over its first parent.
                args.extend([base, oid]);
            }
            None => args.extend(["--root", oid]),
        }
        let stats = commit::parse_numstat(&self.run(&args)?);
        let (added, removed) = stats
            .iter()
            .filter_map(|(_, lines)| *lines)
            .fold((0, 0), |(a, r), (fa, fr)| (a + fa, r + fr));
        Ok(ChangeTotals {
            files: stats.len(),
            added,
            removed,
        })
    }

    /// What [`LogScope::Auto`] shows: HEAD, the upstream of the checked-out branch
    /// and the default branch of its remote (`origin` without an upstream), each
    /// where it exists.
    fn auto_revs(&self) -> Vec<String> {
        let mut revs = vec!["HEAD".to_string()];
        let upstream = self
            .run_text(["rev-parse", "--symbolic-full-name", "@{upstream}"])
            .ok()
            .filter(|name| name.starts_with("refs/"));
        let remote = upstream
            .as_deref()
            .and_then(|name| name.strip_prefix("refs/remotes/"))
            .and_then(|rest| rest.split('/').next())
            .unwrap_or("origin")
            .to_string();
        revs.extend(upstream);
        let default = format!("refs/remotes/{remote}/HEAD");
        if self
            .run(["rev-parse", "--verify", "--quiet", &default])
            .is_ok()
        {
            revs.push(default);
        }
        revs
    }
}

/// `git log`'s arguments before the revisions: at most `limit` commits (`None`: all).
fn log_args(limit: Option<usize>) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["--literal-pathspecs".into(), "log".into()];
    if let Some(limit) = limit {
        args.push(format!("-n{limit}").into());
    }
    args.extend(
        [
            "--no-color",
            "--no-show-signature",
            // Full ref names, so a branch named like a tag or a remote tells apart.
            "--decorate=full",
            "--date=format-local:%Y-%m-%d %H:%M",
            LOG_FORMAT,
        ]
        .map(OsString::from),
    );
    args
}

/// A `git log` read as far as it is asked ([`Repository::log_graph_reader`]). The
/// process waits, its output pipe full, between reads; dropping the reader stops it.
#[derive(Debug)]
pub struct LogReader {
    /// The running `git log`; `None` once it ended (or for a history with no commit).
    child: Option<std::process::Child>,
    out: Option<std::io::BufReader<std::process::ChildStdout>>,
    /// How git ended, when it failed after the commits of the last read: the next read
    /// says so.
    failed: Option<GitError>,
}

impl LogReader {
    /// A reader with nothing to read: a history with no commit, or one that could
    /// not be read.
    pub fn empty() -> Self {
        Self {
            child: None,
            out: None,
            failed: None,
        }
    }

    /// The next `count` commits, fewer at the end of the history (none after it).
    pub fn read(&mut self, count: usize) -> Result<Vec<CommitInfo>, GitError> {
        use std::io::BufRead as _;
        if let Some(failed) = self.failed.take() {
            return Err(failed);
        }
        let mut commits = Vec::with_capacity(count);
        let mut record = Vec::new();
        while commits.len() < count {
            let Some(out) = self.out.as_mut() else {
                break;
            };
            record.clear();
            let n = out.read_until(b'\x1e', &mut record).map_err(GitError::Io)?;
            if n == 0 {
                match self.finish() {
                    Ok(()) => break,
                    // The commits read before the failure are good: they go out, and
                    // the next read tells of it.
                    Err(err) if !commits.is_empty() => {
                        self.failed = Some(err);
                        break;
                    }
                    Err(err) => return Err(err),
                }
            }
            commits.extend(parse_log(&String::from_utf8_lossy(&record))?);
        }
        Ok(commits)
    }

    /// The end of the output: git's exit tells whether the history was all there.
    fn finish(&mut self) -> Result<(), GitError> {
        self.out = None;
        let Some(mut child) = self.child.take() else {
            return Ok(());
        };
        let status = child.wait().map_err(GitError::Io)?;
        if status.success() {
            Ok(())
        } else {
            Err(GitError::Command {
                args: "log --topo-order".to_owned(),
                code: status.code(),
                stderr: String::new(),
            })
        }
    }
}

impl Drop for LogReader {
    fn drop(&mut self) {
        self.out = None;
        if let Some(mut child) = self.child.take() {
            // A history read only in part: git would wait on its full pipe for ever.
            // Killing one that has ended already may fail; the wait reaps it either way.
            if let Err(err) = child.kill() {
                log::debug!("git log could not be stopped: {err}");
            }
            if let Err(err) = child.wait() {
                log::debug!("git log did not end: {err}");
            }
        }
    }
}

/// `git log` format: id, short id, author, e-mail, time, subject, local date,
/// parents, refs, and the body last (it may hold anything).
const LOG_FORMAT: &str =
    "--format=%H%x1f%h%x1f%an%x1f%ae%x1f%at%x1f%s%x1f%ad%x1f%P%x1f%D%x1f%b%x1e";

/// Parses `git log` records written with [`LOG_FORMAT`].
fn parse_log(text: &str) -> Result<Vec<CommitInfo>, GitError> {
    text.split('\x1e')
        .map(|record| record.trim_matches(['\n', '\r']))
        .filter(|record| !record.is_empty())
        .map(|record| {
            let fields: Vec<&str> = record.splitn(10, '\x1f').collect();
            match fields.as_slice() {
                [
                    oid,
                    short,
                    name,
                    email,
                    time,
                    summary,
                    date,
                    parents,
                    refs,
                    body,
                ] => Ok(CommitInfo {
                    oid: (*oid).to_owned(),
                    short_oid: (*short).to_owned(),
                    author_name: (*name).to_owned(),
                    author_email: (*email).to_owned(),
                    time: time.parse().unwrap_or_default(),
                    summary: (*summary).to_owned(),
                    body: body.trim_matches(['\n', '\r']).to_owned(),
                    date: (*date).to_owned(),
                    parents: parents.split_whitespace().map(str::to_owned).collect(),
                    refs: refs::parse_decorations(refs),
                }),
                _ => Err(GitError::Parse(format!("log record: {record:?}"))),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
