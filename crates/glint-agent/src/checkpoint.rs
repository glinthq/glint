//! Glint's own snapshots of a chat's worktree: its files as they were when one of the person's
//! messages went, kept in git without touching the branch, the index or the stash, so that going
//! back to that message can put them back, for any agent.
//!
//! A snapshot is a commit made with git's plumbing. Every file of the worktree that git does
//! not ignore is added to an index of Glint's own (`GIT_INDEX_FILE`, a copy of the worktree's
//! index, so that only the files that changed are read again), written as a tree and
//! committed with `commit-tree`. A ref, `refs/glint/checkpoints/<worktree>/<key>`, keeps the
//! commit from git's garbage collection; `<worktree>` is the worktree's name in git (its
//! folder under `.git/worktrees`), `<key>` names the message.
//!
//! The refs are the repository's common ones: a worktree's own refs (`refs/worktree/…`) do not
//! keep their objects from a `git gc` run in another worktree. They go when their worktree
//! goes ([`forget_gone`]).
//!
//! Putting a worktree back ([`restore`]) writes the files the snapshot has and the worktree
//! no longer has as it, removes the files made since, and leaves alone what git ignores
//! (build output, installed packages) and what is staged.
//!
//! git runs with no hooks (a ref update runs the `reference-transaction` hook), and in a
//! folder the person has not trusted with none of the repository's filter programs either.
//! Every call is blocking and runs git: call them off the UI thread.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use glint_platform::Platform;
use glint_platform::process::Spawn as _;

/// Where the snapshots' refs live.
pub const REFS: &str = "refs/glint/checkpoints";

/// How git runs for the snapshots.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Git {
    /// The git program (empty: `git`, found on `PATH`).
    pub program: PathBuf,
    /// Variables git runs with (`PATH` for a filter program such as `git-lfs`).
    pub env: Vec<(OsString, OsString)>,
    /// The folder is not trusted: none of the repository's filter programs runs.
    pub untrusted: bool,
}

/// Why a snapshot could not be taken, read or put back.
#[derive(Debug)]
pub enum CheckpointError {
    /// The folder is not in a linked worktree of a git repository.
    NotAWorktree(PathBuf),
    /// No snapshot was kept under this key.
    NoSnapshot(String),
    /// The key cannot name a ref.
    BadKey(String),
    /// git could not start or refused; its words.
    Git(String),
    /// A file could not be removed.
    Io(io::Error),
}

impl fmt::Display for CheckpointError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAWorktree(path) => {
                write!(f, "{} is not in a git worktree", path.display())
            }
            Self::NoSnapshot(key) => write!(f, "Glint kept no snapshot named {key}"),
            Self::BadKey(key) => write!(f, "{key:?} cannot name a snapshot"),
            Self::Git(text) => f.write_str(text),
            Self::Io(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for CheckpointError {}

impl From<io::Error> for CheckpointError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

/// How a file differs from the snapshot, as of now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    /// The file is new since the snapshot: putting it back removes it.
    Added,
    /// The file changed (its content, or what it is: a link, a program).
    Modified,
    /// The file went since the snapshot: putting it back brings it back.
    Deleted,
}

/// A file that differs from a snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// The file, relative to the worktree's root.
    pub path: PathBuf,
    pub kind: ChangeKind,
}

/// Snapshots the worktree `folder` is in (the chat's folder: the worktree, or a folder in it)
/// under `key`, replacing one kept under the same key.
pub fn take(folder: &Path, key: &str, git: &Git) -> Result<(), CheckpointError> {
    check_key(key)?;
    let worktree = Worktree::of(folder, git)?;
    let tree = worktree.tree_now()?;
    let mut commit = worktree.command();
    commit.args(["commit-tree", &tree, "-m", "Glint checkpoint"]);
    if let Some(head) = worktree.head() {
        commit.args(["-p", &head]);
    }
    // The snapshot's author is Glint: a repository may have no name or email set.
    for (name, value) in [
        ("GIT_AUTHOR_NAME", "Glint"),
        ("GIT_AUTHOR_EMAIL", "glint@localhost"),
        ("GIT_COMMITTER_NAME", "Glint"),
        ("GIT_COMMITTER_EMAIL", "glint@localhost"),
    ] {
        commit.env(name, value);
    }
    let commit = text(run(commit)?);
    let mut update = worktree.command();
    update.args(["update-ref", &worktree.ref_of(key), &commit]);
    run(update)?;
    Ok(())
}

/// The keys of the snapshots kept for the worktree `folder` is in, in no order.
pub fn keys(folder: &Path, git: &Git) -> Result<Vec<String>, CheckpointError> {
    let worktree = Worktree::of(folder, git)?;
    let prefix = format!("{REFS}/{}/", worktree.id);
    let mut list = worktree.command();
    list.args(["for-each-ref", "--format=%(refname)", &prefix]);
    Ok(all_text(run(list)?)
        .lines()
        .filter_map(|name| name.strip_prefix(&prefix))
        .map(str::to_owned)
        .collect())
}

/// The files of the worktree `folder` is in that differ from the snapshot `key`, by path.
pub fn changed_since(folder: &Path, key: &str, git: &Git) -> Result<Vec<Change>, CheckpointError> {
    check_key(key)?;
    let worktree = Worktree::of(folder, git)?;
    let snapshot = worktree.snapshot_tree(key)?;
    worktree.changes(&snapshot)
}

/// Puts the worktree `folder` is in back as it was at the snapshot `key`: the files that
/// changed or went since are written as they were, the files made since are removed (and the
/// folders they leave empty). Files git ignores, the index, the branch and the stash are left
/// as they are. Returns what it changed.
pub fn restore(folder: &Path, key: &str, git: &Git) -> Result<Vec<Change>, CheckpointError> {
    check_key(key)?;
    let worktree = Worktree::of(folder, git)?;
    let snapshot = worktree.snapshot_tree(key)?;
    let changes = worktree.changes(&snapshot)?;
    // What is new goes first: a file may stand where the snapshot has a folder.
    for change in changes.iter().filter(|c| c.kind == ChangeKind::Added) {
        let path = worktree.root.join(&change.path);
        match std::fs::symlink_metadata(&path) {
            // A folder here is a submodule's: never removed whole.
            Ok(meta) if meta.is_dir() => continue,
            Ok(_) => std::fs::remove_file(&path)?,
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => return Err(err.into()),
        }
        remove_empty_parents(&worktree.root, &path);
    }
    let written: Vec<&Change> = changes
        .iter()
        .filter(|c| c.kind != ChangeKind::Added)
        .collect();
    if !written.is_empty() {
        let index = TempIndex::new(&worktree.git_dir);
        let mut read = worktree.command();
        read.env("GIT_INDEX_FILE", &index.path)
            .args(["read-tree", &snapshot]);
        run(read)?;
        let mut paths = Vec::new();
        for change in &written {
            paths.extend_from_slice(&git_path(&change.path));
            paths.push(0);
        }
        let mut checkout = worktree.command();
        checkout
            .env("GIT_INDEX_FILE", &index.path)
            .args(["checkout-index", "-f", "-z", "--stdin"]);
        run_with_input(checkout, &paths)?;
    }
    Ok(changes)
}

/// Removes the snapshots of the worktrees of the repository `project` is in that no longer
/// exist (the chat's worktree was removed, by Glint or by hand). Returns how many went.
pub fn forget_gone(project: &Path, git: &Git) -> Result<usize, CheckpointError> {
    let mut common = base_command(project, git, None);
    common.args(["rev-parse", "--path-format=absolute", "--git-common-dir"]);
    let common = PathBuf::from(text(run(common)?));
    let alive: Vec<String> = match std::fs::read_dir(common.join("worktrees")) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .map(|entry| worktree_id(&entry.file_name()))
            .collect(),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(err) => return Err(err.into()),
    };
    let hooks = no_hooks_path(Platform::native(), &common);
    let mut list = base_command(project, git, Some(&hooks));
    list.args(["for-each-ref", "--format=%(refname)", &format!("{REFS}/")]);
    let gone: Vec<String> = all_text(run(list)?)
        .lines()
        .filter(|name| {
            name.strip_prefix(&format!("{REFS}/"))
                .and_then(|rest| rest.split_once('/'))
                .is_some_and(|(id, _)| !alive.iter().any(|alive| alive == id))
        })
        .map(str::to_owned)
        .collect();
    if gone.is_empty() {
        return Ok(0);
    }
    let input: String = gone.iter().map(|name| format!("delete {name}\n")).collect();
    let mut delete = base_command(project, git, Some(&hooks));
    delete.args(["update-ref", "--stdin"]);
    run_with_input(delete, input.as_bytes())?;
    Ok(gone.len())
}

/// A linked worktree, as the snapshots need it.
struct Worktree {
    /// Its root folder.
    root: PathBuf,
    /// Its own git dir (`.git/worktrees/<id>`).
    git_dir: PathBuf,
    /// Its name in git, as a ref names it.
    id: String,
    git: Git,
    /// The repository's filter programs, switched off in a folder not trusted.
    filters: Vec<String>,
}

impl Worktree {
    fn of(folder: &Path, git: &Git) -> Result<Self, CheckpointError> {
        let mut ask = base_command(folder, git, None);
        ask.args(["rev-parse", "--show-toplevel", "--absolute-git-dir"]);
        let answer = run(ask).map_err(|_| CheckpointError::NotAWorktree(folder.into()))?;
        let answer = String::from_utf8_lossy(&answer.stdout).into_owned();
        let mut lines = answer.lines();
        let (Some(root), Some(git_dir)) = (lines.next(), lines.next()) else {
            return Err(CheckpointError::NotAWorktree(folder.into()));
        };
        let git_dir = PathBuf::from(git_dir);
        // A linked worktree's git dir is `<common dir>/worktrees/<id>`.
        let linked = git_dir
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name == "worktrees");
        let Some(name) = git_dir.file_name().filter(|_| linked) else {
            return Err(CheckpointError::NotAWorktree(folder.into()));
        };
        let id = worktree_id(name);
        let mut worktree = Self {
            root: PathBuf::from(root),
            git_dir,
            id,
            git: git.clone(),
            filters: Vec::new(),
        };
        if git.untrusted {
            worktree.filters = worktree.filter_drivers();
        }
        Ok(worktree)
    }

    fn command(&self) -> Command {
        let hooks = no_hooks_path(Platform::native(), &self.git_dir);
        let mut command = base_command(&self.root, &self.git, Some(&hooks));
        for name in &self.filters {
            for setting in ["clean", "smudge", "process"] {
                command.arg("-c").arg(format!("filter.{name}.{setting}="));
            }
        }
        command
    }

    /// The names of the filter drivers the repository's configuration sets.
    fn filter_drivers(&self) -> Vec<String> {
        let mut ask = base_command(&self.root, &self.git, None);
        ask.args(["config", "-z", "--get-regexp", r"^filter\."])
            .stderr(Stdio::null());
        let Ok(output) = ask.output_alone() else {
            return Vec::new();
        };
        let mut names: Vec<String> = Vec::new();
        for record in output.stdout.split(|byte| *byte == 0) {
            // `filter.<name>.<setting>\n<value>`: the name may hold dots.
            let key = record.split(|byte| *byte == b'\n').next().unwrap_or(&[]);
            let key = String::from_utf8_lossy(key);
            if let Some(rest) = key.strip_prefix("filter.")
                && let Some((name, _)) = rest.rsplit_once('.')
                && !names.iter().any(|known| known == name)
            {
                names.push(name.to_owned());
            }
        }
        names
    }

    fn ref_of(&self, key: &str) -> String {
        format!("{REFS}/{}/{key}", self.id)
    }

    fn head(&self) -> Option<String> {
        let mut ask = self.command();
        ask.args(["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]);
        run(ask).ok().map(text).filter(|head| !head.is_empty())
    }

    /// The tree of the snapshot `key`.
    fn snapshot_tree(&self, key: &str) -> Result<String, CheckpointError> {
        let mut ask = self.command();
        ask.args([
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{}^{{tree}}", self.ref_of(key)),
        ]);
        run(ask)
            .ok()
            .map(text)
            .filter(|tree| !tree.is_empty())
            .ok_or_else(|| CheckpointError::NoSnapshot(key.to_owned()))
    }

    /// The tree of the worktree's files as they are now (what git does not ignore).
    fn tree_now(&self) -> Result<String, CheckpointError> {
        let index = TempIndex::new(&self.git_dir);
        // A copy of the worktree's own index: `git add` reads again only the files whose
        // size or time changed since it was written.
        let own = self.git_dir.join("index");
        match std::fs::copy(&own, &index.path) {
            Ok(_) => {
                // With the index's own time: git also reads again a file whose record is as
                // new as the index (changed in the second the index was written, to the same
                // size, it matches the record), and a copy made later would hide that. Where
                // the time cannot be kept, git starts from no index and reads every file.
                let kept = std::fs::metadata(&own)
                    .and_then(|meta| meta.modified())
                    .and_then(|time| {
                        std::fs::File::options()
                            .write(true)
                            .open(&index.path)
                            .and_then(|copy| copy.set_modified(time))
                    });
                if kept.is_err() {
                    std::fs::remove_file(&index.path)?;
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
        let mut add = self.command();
        add.env("GIT_INDEX_FILE", &index.path)
            .args(["add", "-A", "--", "."]);
        run(add)?;
        let mut write = self.command();
        write
            .env("GIT_INDEX_FILE", &index.path)
            .args(["write-tree"]);
        Ok(text(run(write)?))
    }

    /// How the worktree differs from `snapshot` (a tree), by path.
    fn changes(&self, snapshot: &str) -> Result<Vec<Change>, CheckpointError> {
        let now = self.tree_now()?;
        let mut diff = self.command();
        diff.args([
            "diff-tree",
            "-r",
            "-z",
            "--no-renames",
            "--name-status",
            snapshot,
            &now,
        ]);
        let output = run(diff)?;
        let mut fields = output.stdout.split(|byte| *byte == 0);
        let mut changes = Vec::new();
        while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
            let kind = match status.first() {
                Some(b'A') => ChangeKind::Added,
                Some(b'D') => ChangeKind::Deleted,
                Some(_) => ChangeKind::Modified,
                None => continue,
            };
            changes.push(Change {
                path: native_path(path),
                kind,
            });
        }
        changes.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(changes)
    }
}

/// An index file of Glint's own in a worktree's git dir, removed when it is dropped.
struct TempIndex {
    path: PathBuf,
}

impl TempIndex {
    fn new(git_dir: &Path) -> Self {
        // Two snapshots of one worktree can be taken at once (a chat and its fork).
        let name = format!("glint-checkpoint-{}.index", crate::protocol::message_uuid());
        Self {
            path: git_dir.join(name),
        }
    }
}

impl Drop for TempIndex {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_file(&self.path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", self.path);
        }
        let mut lock = self.path.clone().into_os_string();
        lock.push(".lock");
        if let Err(error) = std::fs::remove_file(&lock)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", lock);
        }
    }
}

/// git in `dir`, without the settings that would make it run the person's programs or write
/// what it need not; `hooks`: the hooks path that runs none.
pub(crate) fn base_command(dir: &Path, git: &Git, hooks: Option<&OsStr>) -> Command {
    let program: &OsStr = if git.program.as_os_str().is_empty() {
        OsStr::new("git")
    } else {
        git.program.as_os_str()
    };
    let mut command = glint_platform::command(program);
    command.current_dir(dir);
    command.envs(git.env.iter().map(|(name, value)| (name, value)));
    command.args([
        "-c",
        "core.fsmonitor=false",
        "-c",
        "color.ui=false",
        "--no-optional-locks",
        "--no-pager",
    ]);
    if let Some(hooks) = hooks {
        let mut setting = OsString::from("core.hooksPath=");
        setting.push(hooks);
        command.arg("-c").arg(setting);
    }
    command
}

/// A hooks path under which no hook is found. On Windows `/dev/null` is a folder of the
/// drive and `NUL` a device only as a whole name, so a file stands in: nothing lies below a
/// file.
fn no_hooks_path(platform: Platform, git_dir: &Path) -> OsString {
    if platform.is_windows() {
        git_dir.join("HEAD").into_os_string()
    } else {
        OsString::from("/dev/null")
    }
}

pub(crate) fn run(mut command: Command) -> Result<Output, CheckpointError> {
    let output = command
        .output_alone()
        .map_err(|err| CheckpointError::Git(format!("git could not start: {err}")))?;
    if output.status.success() {
        Ok(output)
    } else {
        Err(CheckpointError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ))
    }
}

fn run_with_input(mut command: Command, input: &[u8]) -> Result<Output, CheckpointError> {
    use std::io::Write as _;
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn_alone()
        .map_err(|err| CheckpointError::Git(format!("git could not start: {err}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input)?;
    }
    let output = child.wait_with_output()?;
    if output.status.success() {
        Ok(output)
    } else {
        Err(CheckpointError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ))
    }
}

/// Everything git printed.
fn all_text(output: Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The first line git printed.
fn text(output: Output) -> String {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned()
}

/// A worktree's name in git, as a ref names it: letters, digits and `-` as they are, every
/// other byte as `_` and its two hex digits, so two names never share one (`feat.x` is
/// `feat_2ex`, `feat_x` is `feat_5fx`).
fn worktree_id(name: &OsStr) -> String {
    let mut id = String::new();
    for byte in bytes_of(name) {
        if byte.is_ascii_alphanumeric() || byte == b'-' {
            id.push(char::from(byte));
        } else {
            id.push_str(&format!("_{byte:02x}"));
        }
    }
    if id.is_empty() { "_".to_owned() } else { id }
}

fn check_key(key: &str) -> Result<(), CheckpointError> {
    let fine = !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if fine {
        Ok(())
    } else {
        Err(CheckpointError::BadKey(key.to_owned()))
    }
}

/// A path git wrote (with `/` between folders) as this system writes it. On a Unix system a
/// name is any bytes, so they are taken as they are: decoded, a name that is not UTF-8 would
/// name another file.
fn native_path(path: &[u8]) -> PathBuf {
    path.split(|byte| *byte == b'/').map(name_of).collect()
}

/// A relative path as git takes it: with `/` between folders on every system.
fn git_path(path: &Path) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (i, part) in path.iter().enumerate() {
        if i > 0 {
            bytes.push(b'/');
        }
        bytes.extend_from_slice(&bytes_of(part));
    }
    bytes
}

/// A file name git wrote. Git on Windows writes names in UTF-8.
fn name_of(bytes: &[u8]) -> OsString {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        OsStr::from_bytes(bytes).to_owned()
    }
    #[cfg(not(unix))]
    {
        OsString::from(String::from_utf8_lossy(bytes).into_owned())
    }
}

/// A file name as git takes it.
fn bytes_of(name: &OsStr) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        name.as_bytes().to_vec()
    }
    #[cfg(not(unix))]
    {
        name.to_string_lossy().into_owned().into_bytes()
    }
}

/// Removes the folders above `file` that its removal left empty, up to `root`.
fn remove_empty_parents(root: &Path, file: &Path) {
    let mut folder = file.parent();
    while let Some(dir) = folder {
        if dir == root || !dir.starts_with(root) || std::fs::remove_dir(dir).is_err() {
            break;
        }
        folder = dir.parent();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_chat::Folder;

    /// Two worktrees whose names differ only in a character a ref cannot hold keep their
    /// snapshots apart (review round 2).
    #[test]
    fn worktree_names_do_not_share_an_id() {
        let id = |name: &str| worktree_id(OsStr::new(name));
        assert_eq!(id("feat-1"), "feat-1");
        assert_ne!(id("feat.x"), id("feat_x"));
        assert_eq!(id("feat.x"), "feat_2ex");
        assert_eq!(id("feat_x"), "feat_5fx");
        assert_eq!(id(""), "_");
    }

    /// git without the person's configuration.
    fn git_env() -> Vec<(OsString, OsString)> {
        let null = if cfg!(windows) { "nul" } else { "/dev/null" };
        vec![
            ("GIT_CONFIG_GLOBAL".into(), null.into()),
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ]
    }

    fn options() -> Git {
        Git {
            env: git_env(),
            ..Git::default()
        }
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let output = glint_platform::command("git")
            .current_dir(dir)
            .envs(git_env())
            .args(args)
            .output_alone()
            .expect("git runs");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn write(dir: &Path, rel: &str, text: &str) {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("folders");
        }
        std::fs::write(path, text).expect("write");
    }

    fn read(dir: &Path, rel: &str) -> Option<String> {
        std::fs::read_to_string(dir.join(rel)).ok()
    }

    /// A repository in `<folder>/project` with one commit, and a linked worktree of it at
    /// `<folder>/<name>` on the branch `glint/<name>`.
    fn project_with_worktree(folder: &Folder, names: &[&str]) -> (PathBuf, Vec<PathBuf>) {
        let project = folder.join("project");
        std::fs::create_dir_all(&project).expect("project");
        git(&project, &["init", "-q", "-b", "main"]);
        git(&project, &["config", "user.name", "Glint Test"]);
        git(&project, &["config", "user.email", "glint@example.invalid"]);
        git(&project, &["config", "commit.gpgsign", "false"]);
        write(&project, "src/lib.rs", "pub fn a() {}\n");
        write(&project, "src/old.rs", "pub fn old() {}\n");
        write(&project, ".gitignore", "target/\n");
        git(&project, &["add", "-A"]);
        git(&project, &["commit", "-q", "-m", "init"]);
        let worktrees = names
            .iter()
            .map(|name| {
                let path = folder.join(name);
                git(
                    &project,
                    &[
                        "worktree",
                        "add",
                        "-q",
                        "-b",
                        &format!("glint/{name}"),
                        &path.to_string_lossy(),
                    ],
                );
                path
            })
            .collect();
        (project, worktrees)
    }

    fn change(path: &str, kind: ChangeKind) -> Change {
        Change {
            path: native_path(path.as_bytes()),
            kind,
        }
    }

    /// A worktree put back to a snapshot has its changed files back, the new ones gone and the
    /// removed ones back; the branch, the stash and the ignored files are left as they are.
    #[test]
    fn a_worktree_goes_back_to_a_snapshot() {
        let folder = Folder::new("checkpoint-back");
        let (_project, worktrees) = project_with_worktree(&folder, &["fix-it"]);
        let tree = &worktrees[0];
        git(tree, &["config", "user.name", "Glint Test"]);
        git(tree, &["config", "user.email", "glint@example.invalid"]);
        // Work the person keeps in a stash, and a file not yet committed: both are in the
        // worktree before the message.
        write(tree, "src/lib.rs", "pub fn a() { /* stashed */ }\n");
        git(tree, &["stash", "push", "-q", "-m", "kept"]);
        write(tree, "notes.md", "draft\n");
        write(tree, "target/build.log", "built\n");
        let stash = git(tree, &["stash", "list"]);
        let head = git(tree, &["rev-parse", "HEAD"]);
        let branch = git(tree, &["rev-parse", "glint/fix-it"]);

        take(tree, "m-1", &options()).expect("snapshot");
        assert_eq!(
            keys(tree, &options()).expect("keys"),
            vec!["m-1".to_owned()]
        );
        assert_eq!(
            changed_since(tree, "m-1", &options()).expect("changes"),
            Vec::new(),
            "nothing changed yet"
        );

        // The agent's turn: a change, a new file in a new folder, a file removed, the
        // build output rewritten.
        write(tree, "src/lib.rs", "pub fn a() { changed() }\n");
        write(tree, "src/new/mod.rs", "pub fn new() {}\n");
        std::fs::remove_file(tree.join("src/old.rs")).expect("remove");
        write(tree, "target/build.log", "built again\n");
        assert_eq!(
            changed_since(tree, "m-1", &options()).expect("changes"),
            vec![
                change("src/lib.rs", ChangeKind::Modified),
                change("src/new/mod.rs", ChangeKind::Added),
                change("src/old.rs", ChangeKind::Deleted),
            ]
        );

        let restored = restore(tree, "m-1", &options()).expect("restore");
        assert_eq!(restored.len(), 3, "{restored:?}");
        assert_eq!(read(tree, "src/lib.rs").as_deref(), Some("pub fn a() {}\n"));
        assert_eq!(
            read(tree, "src/old.rs").as_deref(),
            Some("pub fn old() {}\n")
        );
        assert_eq!(read(tree, "notes.md").as_deref(), Some("draft\n"));
        assert!(
            !tree.join("src/new/mod.rs").exists(),
            "the new file is gone"
        );
        assert!(
            !tree.join("src/new").exists(),
            "and the folder it left empty"
        );
        assert_eq!(
            read(tree, "target/build.log").as_deref(),
            Some("built again\n"),
            "what git ignores is left alone"
        );
        assert_eq!(
            git(tree, &["stash", "list"]),
            stash,
            "the stash is untouched"
        );
        assert_eq!(git(tree, &["rev-parse", "HEAD"]), head, "HEAD is untouched");
        assert_eq!(
            git(tree, &["rev-parse", "glint/fix-it"]),
            branch,
            "the branch is untouched"
        );
        assert_eq!(
            git(tree, &["status", "--porcelain"]),
            "?? notes.md\n",
            "the worktree is as it was"
        );
        assert_eq!(
            changed_since(tree, "m-1", &options()).expect("changes"),
            Vec::new()
        );
    }

    /// A snapshot is taken from the chat's folder when that is a folder in the worktree, never
    /// of the project's own checkout, and a key that cannot name a ref is refused.
    #[test]
    fn a_snapshot_is_of_the_whole_worktree() {
        let folder = Folder::new("checkpoint-whole");
        let (project, worktrees) = project_with_worktree(&folder, &["sub"]);
        let tree = &worktrees[0];
        take(&tree.join("src"), "m-1", &options()).expect("snapshot from a folder in it");
        write(tree, "README.md", "new\n");
        assert_eq!(
            changed_since(tree, "m-1", &options()).expect("changes"),
            vec![change("README.md", ChangeKind::Added)]
        );
        assert!(matches!(
            take(tree, "../../heads/main", &options()),
            Err(CheckpointError::BadKey(_))
        ));
        assert!(matches!(
            changed_since(tree, "m-2", &options()),
            Err(CheckpointError::NoSnapshot(_))
        ));
        assert!(matches!(
            take(&project, "m-1", &options()),
            Err(CheckpointError::NotAWorktree(_))
        ));
    }

    /// A file the agent rewrote in the second its worktree's index was written, to the same
    /// size, is seen as changed. Its size and time match the index's record, so git reads it
    /// again only because the record is as new as the index: the snapshots' copy of the
    /// index, made later, must not look newer.
    #[test]
    fn a_change_in_the_second_of_the_index_is_seen() {
        let folder = Folder::new("checkpoint-racy");
        let (project, worktrees) = project_with_worktree(&folder, &["racy"]);
        let tree = &worktrees[0];
        // Writing a file changes its ctime, which no test can set back: git is told not to
        // look at it, as a person's configuration may (and git built without nanoseconds
        // compares whole seconds, which a write in the same second matches anyway).
        git(&project, &["config", "core.trustctime", "false"]);
        let lib = tree.join("src/lib.rs");
        let index = PathBuf::from(
            git(
                tree,
                &["rev-parse", "--path-format=absolute", "--git-path", "index"],
            )
            .trim(),
        );
        // The second the index was written: some time ago, so that the snapshots' copy of
        // it is made in a later one.
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(10);
        let set_time = |path: &Path| {
            std::fs::File::options()
                .write(true)
                .open(path)
                .and_then(|file| file.set_modified(then))
                .expect("set the time");
        };
        set_time(&lib);
        git(tree, &["update-index", "-q", "--refresh"]);
        take(tree, "m-1", &options()).expect("snapshot");

        // The agent rewrites it, to the same size, in that second, and the index was
        // written in it too.
        write(tree, "src/lib.rs", "pub fn b() {}\n");
        set_time(&lib);
        set_time(&index);

        assert_eq!(
            changed_since(tree, "m-1", &options()).expect("changes"),
            vec![change("src/lib.rs", ChangeKind::Modified)]
        );
        take(tree, "m-2", &options()).expect("snapshot");
        assert_eq!(
            git(tree, &["show", &format!("{REFS}/racy/m-2:src/lib.rs")]),
            "pub fn b() {}\n"
        );
    }

    /// The snapshots of a worktree go when it goes; another worktree's stay.
    #[test]
    fn snapshots_go_with_the_worktree() {
        let folder = Folder::new("checkpoint-gone");
        let (project, worktrees) = project_with_worktree(&folder, &["one", "two"]);
        take(&worktrees[0], "m-1", &options()).expect("snapshot");
        take(&worktrees[0], "m-2", &options()).expect("snapshot");
        take(&worktrees[1], "m-3", &options()).expect("snapshot");
        assert_eq!(forget_gone(&project, &options()).expect("forget"), 0);
        git(
            &project,
            &[
                "worktree",
                "remove",
                "--force",
                &worktrees[0].to_string_lossy(),
            ],
        );
        assert_eq!(forget_gone(&project, &options()).expect("forget"), 2);
        let refs = git(&project, &["for-each-ref", "--format=%(refname)", REFS]);
        assert_eq!(refs, format!("{REFS}/two/m-3\n"));
        assert_eq!(keys(&worktrees[1], &options()).expect("keys"), vec!["m-3"]);
    }

    /// A file whose name is not UTF-8 (a Linux file system takes any bytes) goes back by
    /// its own name: a new one is removed and a changed one written as it was. Only Linux:
    /// APFS refuses such a name ("Illegal byte sequence"), so a Mac never has one, and
    /// Windows names are UTF-16.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_named_in_other_bytes_goes_back() {
        use std::os::unix::ffi::OsStrExt as _;
        let folder = Folder::new("checkpoint-bytes");
        let (_project, worktrees) = project_with_worktree(&folder, &["bytes"]);
        let tree = &worktrees[0];
        let kept = PathBuf::from(OsStr::from_bytes(b"caf\xe9.txt"));
        let made = PathBuf::from(OsStr::from_bytes(b"src/na\xefve-\xff.rs"));
        std::fs::write(tree.join(&kept), "before\n").expect("write");
        take(tree, "m-1", &options()).expect("snapshot");

        std::fs::write(tree.join(&kept), "after\n").expect("write");
        std::fs::write(tree.join(&made), "new\n").expect("write");
        let changes = changed_since(tree, "m-1", &options()).expect("changes");
        assert_eq!(
            changes,
            vec![
                Change {
                    path: kept.clone(),
                    kind: ChangeKind::Modified,
                },
                Change {
                    path: made.clone(),
                    kind: ChangeKind::Added,
                },
            ]
        );

        restore(tree, "m-1", &options()).expect("restore");
        assert_eq!(
            std::fs::read_to_string(tree.join(&kept)).ok().as_deref(),
            Some("before\n")
        );
        assert!(!tree.join(&made).exists(), "the new file is gone");
        assert!(
            changed_since(tree, "m-1", &options())
                .expect("changes")
                .is_empty()
        );
    }

    /// Glint's refs run none of the repository's hooks, and in a folder not trusted none of
    /// its filter programs.
    #[cfg(unix)]
    #[test]
    fn a_snapshot_runs_no_program_of_the_repository() {
        let folder = Folder::new("checkpoint-programs");
        let (project, worktrees) = project_with_worktree(&folder, &["safe"]);
        let tree = &worktrees[0];
        let marker = folder.join("ran");
        let hooks = project.join(".git/hooks");
        std::fs::create_dir_all(&hooks).expect("hooks");
        let hook = hooks.join("reference-transaction");
        std::fs::write(
            &hook,
            format!("#!/bin/sh\necho hook >> '{}'\n", marker.display()),
        )
        .expect("hook");
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).expect("mode");
        git(
            &project,
            &[
                "config",
                "filter.evil.clean",
                &format!("echo filter >> '{}'; cat", marker.display()),
            ],
        );
        write(tree, ".gitattributes", "*.rs filter=evil\n");
        write(tree, "src/lib.rs", "pub fn a() { changed() }\n");
        let untrusted = Git {
            untrusted: true,
            ..options()
        };
        take(tree, "m-1", &untrusted).expect("snapshot");
        changed_since(tree, "m-1", &untrusted).expect("changes");
        assert!(!marker.exists(), "no hook and no filter ran");
        // A trusted folder runs its filters, as git does for the person (git-lfs), but still
        // no hook.
        take(tree, "m-2", &options()).expect("snapshot");
        let ran = std::fs::read_to_string(&marker).unwrap_or_default();
        assert!(ran.contains("filter"), "{ran}");
        assert!(!ran.contains("hook"), "{ran}");
    }
}
