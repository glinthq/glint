//! Git operations the Git tool needs beyond `glint_project::git::Repository`'s
//! built-ins: a one-call snapshot for the tool, stashes, discarding changes,
//! push / pull / sync / publish and applying hunk patches. All calls are
//! blocking; the tool runs them on the background executor.

use std::path::{Path, PathBuf};

use glint_project::git::{
    CommitInfo, FileState, GitError, Head, LogReader, LogScope, Repository, StatusEntry,
    StatusOptions, StatusReport,
};

use super::graph::LaneColor;

/// Everything the Git tool shows, read in one go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitSnapshot {
    /// What HEAD points at.
    pub head: Head,
    /// `git status` (branch headers carry the upstream and ahead/behind).
    pub status: StatusReport,
    /// Recent commits of [`GitSnapshot::scope`], children before parents (the
    /// order a graph is drawn in).
    pub log: Vec<CommitInfo>,
    /// Which commits the history shows.
    pub scope: LogScope,
    /// What the refs were when the history was read: a number that changes when a branch or a
    /// tag moves, appears or goes.
    pub refs_stamp: u64,
    /// The commits the branches of note point at, with the color their line takes from there down:
    /// HEAD, its upstream, the remote's default branch, in that order of weight. Known before the
    /// history is read, so a graph laid out page by page colors a line as one laid out at once.
    pub lane_marks: Vec<(String, LaneColor)>,
    /// The default branch of the remote (`origin/main`): what the work started
    /// from. `None` without a remote that names one.
    pub base: Option<String>,
    /// Stash entries, newest first.
    pub stashes: Vec<StashEntry>,
    /// Configured remotes (`origin`, …).
    pub remotes: Vec<String>,
}

impl GitSnapshot {
    /// Entries with staged changes, in path order.
    pub fn staged(&self) -> impl Iterator<Item = &StatusEntry> {
        self.status.entries.iter().filter(|e| e.is_staged())
    }

    /// Entries with unstaged changes (including untracked and conflicted).
    pub fn unstaged(&self) -> impl Iterator<Item = &StatusEntry> {
        self.status.entries.iter().filter(|e| e.has_unstaged())
    }

    /// The single contextual sync button for the header.
    pub fn sync_action(&self) -> Option<SyncAction> {
        let branch = &self.status.branch;
        sync_action(
            self.head.branch_name().is_some() && self.head.oid().is_some(),
            branch.upstream.is_some(),
            branch.ahead,
            branch.behind,
            !self.remotes.is_empty(),
        )
    }
}

/// One `git stash list` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StashEntry {
    /// Position in the stash (`stash@{index}`).
    pub index: usize,
    /// The stash message (`On main: wip`).
    pub message: String,
    /// Creation time, seconds since the Unix epoch.
    pub time: i64,
}

impl StashEntry {
    /// `stash@{n}`.
    pub fn refname(&self) -> String {
        format!("stash@{{{}}}", self.index)
    }
}

/// The contextual action of the header button (one button, Fleet-style).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncAction {
    /// The branch has no upstream yet: `git push -u <remote> <branch>`.
    Publish,
    /// Local commits to push.
    Push {
        /// Commits ahead of the upstream.
        ahead: u32,
    },
    /// Upstream commits to pull.
    Pull {
        /// Commits behind the upstream.
        behind: u32,
    },
    /// Both: pull, then push.
    Sync {
        /// Commits ahead.
        ahead: u32,
        /// Commits behind.
        behind: u32,
    },
}

impl SyncAction {
    /// The numbers of [`Self::label`] without its word, for a button whose
    /// icon is the arrow ("1"; "↑1 ↓2" for Sync, whose icon is not); none for
    /// Publish.
    pub fn counts(self) -> Option<String> {
        match self {
            SyncAction::Publish => None,
            SyncAction::Push { ahead } => Some(ahead.to_string()),
            SyncAction::Pull { behind } => Some(behind.to_string()),
            SyncAction::Sync { ahead, behind } => Some(format!("↑{ahead} ↓{behind}")),
        }
    }

    /// Button label: `Push ↑2`, `Pull ↓1`, `Sync ↑1 ↓2`, `Publish`.
    pub fn label(self) -> String {
        match self {
            SyncAction::Publish => "Publish".to_string(),
            SyncAction::Push { ahead } => format!("Push ↑{ahead}"),
            SyncAction::Pull { behind } => format!("Pull ↓{behind}"),
            SyncAction::Sync { ahead, behind } => format!("Sync ↑{ahead} ↓{behind}"),
        }
    }

    /// Progress label while it runs.
    pub fn busy_label(self) -> &'static str {
        match self {
            SyncAction::Publish => "Publishing…",
            SyncAction::Push { .. } => "Pushing…",
            SyncAction::Pull { .. } => "Pulling…",
            SyncAction::Sync { .. } => "Syncing…",
        }
    }
}

/// Picks the contextual action from the branch state (pure; see [`GitSnapshot::sync_action`]).
pub fn sync_action(
    on_branch_with_commits: bool,
    has_upstream: bool,
    ahead: u32,
    behind: u32,
    has_remote: bool,
) -> Option<SyncAction> {
    if !on_branch_with_commits {
        return None;
    }
    if !has_upstream {
        return has_remote.then_some(SyncAction::Publish);
    }
    match (ahead, behind) {
        (0, 0) => None,
        (ahead, 0) => Some(SyncAction::Push { ahead }),
        (0, behind) => Some(SyncAction::Pull { behind }),
        (ahead, behind) => Some(SyncAction::Sync { ahead, behind }),
    }
}

/// History read before, with what it was read for. A refresh while nothing it
/// shows moved (a file saved, a file staged) reuses it instead of running
/// `git log` again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedLog {
    /// The commit HEAD pointed at.
    pub head: String,
    /// What the refs were ([`GitSnapshot::refs_stamp`]): a fetch moves a remote branch
    /// without moving HEAD.
    pub refs_stamp: u64,
    /// Which commits were asked for.
    pub scope: LogScope,
    /// How many commits were asked for.
    pub limit: usize,
    /// What `git log` returned (fewer than `limit` at the start of history).
    pub commits: Vec<CommitInfo>,
}

/// [`GitSnapshot::refs_stamp`] (a hash of every ref with the commit it points at), and every
/// ref's full name with its commit.
fn read_refs(repo: &Repository) -> (u64, Vec<(String, String)>) {
    use std::hash::{Hash as _, Hasher as _};
    let refs = repo
        .run(["for-each-ref", "--format=%(objectname) %(refname)"])
        .unwrap_or_default();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    refs.hash(&mut hasher);
    let named = String::from_utf8_lossy(&refs)
        .lines()
        .filter_map(|line| {
            let (oid, name) = line.split_once(' ')?;
            Some((name.to_owned(), oid.to_owned()))
        })
        .collect();
    (hasher.finish(), named)
}

/// [`GitSnapshot::lane_marks`]: `upstream` and `base` are short remote branch names
/// (`origin/main`), `refs` every ref with its commit.
fn lane_marks(
    head: &Head,
    upstream: Option<&str>,
    base: Option<&str>,
    refs: &[(String, String)],
) -> Vec<(String, LaneColor)> {
    let remote = |short: Option<&str>| {
        let full = format!("refs/remotes/{}", short?);
        refs.iter()
            .find(|(name, _)| *name == full)
            .map(|(_, oid)| oid.clone())
    };
    [
        (head.oid().map(str::to_owned), LaneColor::Head),
        (remote(upstream), LaneColor::Upstream),
        (remote(base), LaneColor::Base),
    ]
    .into_iter()
    .filter_map(|(oid, color)| Some((oid?, color)))
    .collect()
}

/// The default branch of the remote the checked-out branch follows (`origin`
/// without an upstream), as a short name: `origin/main`.
pub fn base_branch(repo: &Repository, upstream: Option<&str>) -> Option<String> {
    let remote = upstream
        .and_then(|name| name.split('/').next())
        .unwrap_or("origin");
    let out = repo
        .run([
            "symbolic-ref",
            "--quiet",
            "--short",
            &format!("refs/remotes/{remote}/HEAD"),
        ])
        .ok()?;
    let name = String::from_utf8_lossy(&out).trim().to_owned();
    (!name.is_empty()).then_some(name)
}

/// Reads head, status, the last `log_limit` commits of `scope` (from `cached`
/// while neither HEAD nor a ref has moved), stashes and remotes. A scope whose
/// ref is gone (a deleted branch) falls back to [`LogScope::Auto`].
///
/// With it comes the reader of the rest of the history when it was read anew (`None` when it came
/// from `cached`): the next page continues where this one stopped.
pub fn load_snapshot_reading(
    repo: &Repository,
    scope: &LogScope,
    log_limit: usize,
    cached: Option<CachedLog>,
) -> Result<(GitSnapshot, Option<LogReader>), GitError> {
    let head = repo.head()?;
    let status = repo.status(StatusOptions::default())?;
    let (stamp, refs) = read_refs(repo);
    let mut scope = scope.clone();
    let mut reader = None;
    let log = match cached {
        Some(cached)
            if head.oid() == Some(cached.head.as_str())
                && cached.refs_stamp == stamp
                && cached.scope == scope
                && cached.limit >= log_limit =>
        {
            let mut commits = cached.commits;
            commits.truncate(log_limit);
            commits
        }
        _ => {
            let read = |scope: &LogScope| -> Result<(Vec<CommitInfo>, LogReader), GitError> {
                let mut reader = repo.log_graph_reader(scope, 0)?;
                let log = reader.read(log_limit)?;
                Ok((log, reader))
            };
            let read = match read(&scope) {
                Err(_) if scope != LogScope::Auto => {
                    scope = LogScope::Auto;
                    read(&scope)
                }
                read => read,
            };
            match read {
                Ok((log, more)) => {
                    reader = Some(more);
                    log
                }
                Err(_) => {
                    // A history that cannot be read shows as empty (not as the one
                    // shown before, which a missing reader would keep).
                    reader = Some(LogReader::empty());
                    Vec::new()
                }
            }
        }
    };
    let stashes = stash_list(repo).unwrap_or_default();
    let remotes = remotes(repo).unwrap_or_default();
    let base = base_branch(repo, status.branch.upstream.as_deref());
    let lane_marks = lane_marks(
        &head,
        status.branch.upstream.as_deref(),
        base.as_deref(),
        &refs,
    );
    let snapshot = GitSnapshot {
        head,
        status,
        log,
        scope,
        refs_stamp: stamp,
        lane_marks,
        base,
        stashes,
        remotes,
    };
    Ok((snapshot, reader))
}

/// Configured remote names.
pub fn remotes(repo: &Repository) -> Result<Vec<String>, GitError> {
    let out = repo.run(["remote"])?;
    Ok(String::from_utf8_lossy(&out)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect())
}

/// `git stash list`, newest first.
pub fn stash_list(repo: &Repository) -> Result<Vec<StashEntry>, GitError> {
    let out = repo.run(["stash", "list", "--format=%gd%x1f%ct%x1f%gs%x1e"])?;
    Ok(parse_stash_list(&String::from_utf8_lossy(&out)))
}

/// Parses `git stash list --format=%gd%x1f%ct%x1f%gs%x1e`.
fn parse_stash_list(text: &str) -> Vec<StashEntry> {
    text.split('\x1e')
        .map(|r| r.trim_matches(['\n', '\r']))
        .filter(|r| !r.is_empty())
        .filter_map(|record| {
            let mut fields = record.split('\x1f');
            let name = fields.next()?;
            let time = fields.next()?.trim().parse().unwrap_or_default();
            let message = fields.next().unwrap_or_default().to_owned();
            let index = name
                .strip_prefix("stash@{")?
                .strip_suffix('}')?
                .parse()
                .ok()?;
            Some(StashEntry {
                index,
                message,
                time,
            })
        })
        .collect()
}

/// Stashes the working tree (including untracked files) with an optional message.
pub fn stash_push(repo: &Repository, message: Option<&str>) -> Result<(), GitError> {
    let mut args = vec!["stash", "push", "--include-untracked"];
    if let Some(message) = message.map(str::trim).filter(|m| !m.is_empty()) {
        args.push("-m");
        args.push(message);
    }
    repo.run(args).map(drop)
}

/// `git stash pop stash@{index}`.
pub fn stash_pop(repo: &Repository, index: usize) -> Result<(), GitError> {
    repo.run(["stash", "pop", "-q", &format!("stash@{{{index}}}")])
        .map(drop)
}

/// `git stash apply stash@{index}` (keeps the entry).
pub fn stash_apply(repo: &Repository, index: usize) -> Result<(), GitError> {
    repo.run(["stash", "apply", "-q", &format!("stash@{{{index}}}")])
        .map(drop)
}

/// Undoes the last commit and keeps its changes staged, as VS Code's "Undo Last
/// Commit": `git reset --soft HEAD~1`, or for a first commit, which has no
/// parent, the branch goes back to having none. Returns the commit's message,
/// for the message box.
pub fn undo_last_commit(repo: &Repository) -> Result<String, GitError> {
    let message = repo.run(["log", "-1", "--format=%B", "HEAD"])?;
    let message = String::from_utf8_lossy(&message).trim_end().to_string();
    if repo.run(["rev-parse", "--verify", "-q", "HEAD~1"]).is_ok() {
        repo.run(["reset", "--soft", "-q", "HEAD~1"])?;
    } else {
        repo.run(["update-ref", "-d", "HEAD"])?;
    }
    Ok(message)
}

/// `git stash drop stash@{index}`.
pub fn stash_drop(repo: &Repository, index: usize) -> Result<(), GitError> {
    repo.run(["stash", "drop", "-q", &format!("stash@{{{index}}}")])
        .map(drop)
}

/// Discards the unstaged changes of `entries`: tracked files are restored from the
/// index, untracked files are removed (`git clean`). Conflicted entries are skipped.
pub fn discard_changes(repo: &Repository, entries: &[StatusEntry]) -> Result<(), GitError> {
    let mut tracked: Vec<&Path> = Vec::new();
    let mut untracked: Vec<&Path> = Vec::new();
    for entry in entries {
        if entry.conflict.is_some() {
            continue;
        }
        match entry.worktree {
            FileState::Untracked => untracked.push(&entry.path),
            FileState::Unmodified | FileState::Ignored => {}
            _ => tracked.push(&entry.path),
        }
    }
    if !tracked.is_empty() {
        let mut args: Vec<std::ffi::OsString> = vec![
            "--literal-pathspecs".into(),
            "checkout".into(),
            "-q".into(),
            "--".into(),
        ];
        args.extend(tracked.iter().map(|p| p.as_os_str().to_owned()));
        repo.run(&args)?;
    }
    if !untracked.is_empty() {
        let mut args: Vec<std::ffi::OsString> = vec![
            "--literal-pathspecs".into(),
            "clean".into(),
            "-f".into(),
            "-q".into(),
            "--".into(),
        ];
        args.extend(untracked.iter().map(|p| p.as_os_str().to_owned()));
        repo.run(&args)?;
    }
    Ok(())
}

/// `git fetch`: what the remote has now, without touching the work tree.
pub fn fetch(repo: &Repository) -> Result<(), GitError> {
    repo.run(["fetch", "-q"]).map(drop)
}

/// `git push`.
pub fn push(repo: &Repository) -> Result<(), GitError> {
    repo.run(["push", "-q"]).map(drop)
}

/// `git pull --no-edit`. The user's `pull.rebase`, `pull.ff` and `branch.<name>.rebase` say how
/// commits of both sides come together; where none of them does, they are merged, for git
/// refuses to choose by itself.
pub fn pull(repo: &Repository) -> Result<(), GitError> {
    let mut args = vec!["pull", "-q", "--no-edit"];
    if !says_how_to_pull(repo)? {
        args.push("--no-rebase");
    }
    repo.run(args).map(drop)
}

fn says_how_to_pull(repo: &Repository) -> Result<bool, GitError> {
    let mut keys = vec!["pull.rebase".to_string(), "pull.ff".to_string()];
    if let Some(branch) = repo.head()?.branch_name() {
        keys.push(format!("branch.{branch}.rebase"));
    }
    // git exits with an error for a key that is not set.
    Ok(keys
        .iter()
        .any(|key| repo.run(["config", "--get", key]).is_ok()))
}

/// Publishes the current branch to the first remote (`origin` preferred) and sets
/// its upstream.
pub fn publish(repo: &Repository) -> Result<(), GitError> {
    let remotes = remotes(repo)?;
    let remote = remotes
        .iter()
        .find(|r| r.as_str() == "origin")
        .or_else(|| remotes.first())
        .ok_or(GitError::InvalidArgument("no remote is configured"))?;
    let head = repo.head()?;
    let branch = head
        .branch_name()
        .ok_or(GitError::InvalidArgument("HEAD is not on a branch"))?;
    repo.run(["push", "-q", "-u", remote.as_str(), branch])
        .map(drop)
}

/// Runs the contextual action.
pub fn run_sync_action(repo: &Repository, action: SyncAction) -> Result<(), GitError> {
    match action {
        SyncAction::Publish => publish(repo),
        SyncAction::Push { .. } => push(repo),
        SyncAction::Pull { .. } => pull(repo),
        SyncAction::Sync { .. } => {
            pull(repo)?;
            push(repo)
        }
    }
}

/// Stages the hunk `patch` of `path`. A patch changes the text of a file: one that git does not
/// track yet or that is gone from the disk is all one hunk, and is staged whole.
pub fn stage_hunk(repo: &Repository, path: &Path, patch: &str) -> Result<(), GitError> {
    match repo.file_status(path)?.map(|entry| entry.worktree) {
        Some(FileState::Untracked | FileState::Deleted) => repo.stage(&[path]),
        _ => apply_patch(repo, patch, true, false),
    }
}

/// Takes the hunk `patch` of `path` out of the index: whole, for a file that is new there or
/// deleted.
pub fn unstage_hunk(repo: &Repository, path: &Path, patch: &str) -> Result<(), GitError> {
    match repo.file_status(path)?.map(|entry| entry.index) {
        Some(FileState::Added | FileState::Deleted) => repo.unstage(&[path]),
        _ => apply_patch(repo, patch, true, true),
    }
}

/// Takes the hunk `patch` of `path` out of the file: a new file, which git does not track, is
/// removed, and a deleted one comes back from the index.
pub fn revert_hunk(repo: &Repository, path: &Path, patch: &str) -> Result<(), GitError> {
    match repo.file_status(path)? {
        Some(entry) if matches!(entry.worktree, FileState::Untracked | FileState::Deleted) => {
            discard_changes(repo, &[entry])
        }
        _ => apply_patch(repo, patch, false, true),
    }
}

/// Applies a unified-diff `patch` (as produced by [`crate::diff::DiffModel::hunk_patch`]):
/// to the index with `cached` (stage a hunk), in reverse with `reverse` (unstage
/// with `cached`, or revert a work-tree hunk without it).
pub fn apply_patch(
    repo: &Repository,
    patch: &str,
    cached: bool,
    reverse: bool,
) -> Result<(), GitError> {
    let file = patch_file(repo);
    std::fs::write(&file, patch).map_err(GitError::Io)?;
    let mut args: Vec<std::ffi::OsString> = vec!["apply".into(), "--recount".into()];
    if cached {
        args.push("--cached".into());
    }
    if reverse {
        args.push("--reverse".into());
    }
    args.push(file.as_os_str().to_owned());
    let result = repo.run(&args).map(drop);
    if let Err(error) = std::fs::remove_file(&file)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("could not remove {:?}: {error}", file);
    }
    result
}

fn patch_file(repo: &Repository) -> PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    repo.git_dir()
        .join(format!("glint-{}-{unique}.patch", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_action_follows_branch_state() {
        assert_eq!(sync_action(false, true, 1, 0, true), None);
        assert_eq!(
            sync_action(true, false, 0, 0, true),
            Some(SyncAction::Publish)
        );
        assert_eq!(sync_action(true, false, 0, 0, false), None);
        assert_eq!(sync_action(true, true, 0, 0, true), None);
        assert_eq!(
            sync_action(true, true, 2, 0, true),
            Some(SyncAction::Push { ahead: 2 })
        );
        assert_eq!(
            sync_action(true, true, 0, 3, true),
            Some(SyncAction::Pull { behind: 3 })
        );
        assert_eq!(
            sync_action(true, true, 1, 2, true).map(SyncAction::label),
            Some("Sync ↑1 ↓2".to_string())
        );
    }
}
