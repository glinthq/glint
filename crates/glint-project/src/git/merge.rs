//! Merging a chat's worktree into the branch it started from, the way VS Code's Merge Changes does
//! it: the chat's work is committed on its branch, git is asked whether the branch and the base
//! changed the same files (`git merge-tree`, which touches neither the project's files nor its
//! index), and only then is the branch merged into the project (`git merge --no-ff`).
//!
//! [`preview`] says what would go and what stands in the way; [`merge`] does the three
//! steps; [`merge_anyway`] merges in spite of conflicts and leaves git's conflict state in
//! the project for the person to resolve.
//!
//! Every call is blocking and runs git: call them off the UI thread.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::commit::check_rev;
use super::remote_work::Work;
use super::worktree::{commits_between, short_id};
use super::{CommitFile, CompareTarget, GitError, Head, Repository, StatusOptions};

/// The oldest git whose `merge-tree --write-tree` finds conflicts without a work tree
/// (2.38, October 2022).
pub const MIN_VERSION: (u32, u32) = (2, 38);

/// A git version (`git version 2.39.3 (Apple Git-146)`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitVersion {
    /// The first number.
    pub major: u32,
    /// The second number.
    pub minor: u32,
}

impl GitVersion {
    /// Reads `git version` output; `None` for anything else.
    pub fn parse(text: &str) -> Option<Self> {
        let rest = text.trim().strip_prefix("git version ")?;
        let mut numbers = rest
            .split(|c: char| !c.is_ascii_digit())
            .filter(|part| !part.is_empty())
            .map(str::parse::<u32>);
        let major = numbers.next()?.ok()?;
        let minor = numbers.next()?.ok()?;
        Some(Self { major, minor })
    }

    /// Whether this git can check for conflicts before merging.
    pub fn can_merge(&self) -> bool {
        (self.major, self.minor) >= MIN_VERSION
    }
}

impl std::fmt::Display for GitVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// A git operation the project is in the middle of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    /// `git merge` stopped at conflicts.
    Merge,
    /// `git rebase` stopped.
    Rebase,
    /// `git cherry-pick` stopped.
    CherryPick,
    /// `git revert` stopped.
    Revert,
}

impl Operation {
    /// How a sentence names it ("a merge").
    pub fn words(self) -> &'static str {
        match self {
            Operation::Merge => "a merge",
            Operation::Rebase => "a rebase",
            Operation::CherryPick => "a cherry-pick",
            Operation::Revert => "a revert",
        }
    }
}

/// The operation the repository is in the middle of, if any (read from its git dir).
pub fn operation_in_progress(repo: &Repository) -> Option<Operation> {
    let dir = repo.git_dir();
    if dir.join("rebase-merge").is_dir() || dir.join("rebase-apply").is_dir() {
        Some(Operation::Rebase)
    } else if dir.join("MERGE_HEAD").is_file() {
        Some(Operation::Merge)
    } else if dir.join("CHERRY_PICK_HEAD").is_file() {
        Some(Operation::CherryPick)
    } else if dir.join("REVERT_HEAD").is_file() {
        Some(Operation::Revert)
    } else {
        None
    }
}

/// What stands in the way of a merge. Each replaces Merge on the card with what to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Obstacle {
    /// The chat started from a detached commit: there is no branch to merge into.
    DetachedStart {
        /// The commit it started from.
        commit: String,
        /// The chat's branch, which the person merges themselves.
        branch: String,
    },
    /// git is older than [`MIN_VERSION`].
    OldGit {
        /// The version found.
        version: GitVersion,
    },
    /// The project is in the middle of an operation.
    InProgress(Operation),
    /// The project has another branch checked out than the one the merge goes into.
    OtherBranch {
        /// What the project has checked out (a branch, or a short commit).
        current: String,
        /// The branch the merge goes into.
        base: String,
    },
    /// The chat's worktree is in the middle of an operation (the agent's own merge of the
    /// base, stopped at conflicts): committing it now would land the conflict markers.
    WorktreeInProgress(Operation),
    /// The chat's worktree has files git lists as conflicted.
    WorktreeConflicts {
        /// Those files, relative to the repository.
        files: Vec<PathBuf>,
    },
    /// The project has uncommitted changes in files the merge would change, or staged
    /// changes in any file (git merges only into a clean index).
    LocalChanges {
        /// Those files, relative to the repository.
        files: Vec<PathBuf>,
    },
}

impl Obstacle {
    /// What the card says.
    pub fn message(&self) -> String {
        match self {
            Obstacle::DetachedStart { commit, branch } => format!(
                "This chat started from {}, not a branch. Merge {branch} yourself.",
                short_id(commit)
            ),
            Obstacle::OldGit { version } => {
                format!(
                    "Merging needs git {}.{} or newer. This is git {version}.",
                    MIN_VERSION.0, MIN_VERSION.1
                )
            }
            Obstacle::InProgress(operation) => format!(
                "The project is in the middle of {}. Finish it first.",
                operation.words()
            ),
            Obstacle::OtherBranch { current, base } => {
                format!("The project is on {current}. Merge goes into {base}.")
            }
            Obstacle::WorktreeInProgress(operation) => format!(
                "The chat's worktree is in the middle of {}. Finish it there first.",
                operation.words()
            ),
            Obstacle::WorktreeConflicts { files } => format!(
                "The chat's worktree has conflicts in {}. Resolve them there first.",
                files
                    .iter()
                    .map(|path| path_text(path))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Obstacle::LocalChanges { files } => format!(
                "Commit or stash these in the project first: {}.",
                files
                    .iter()
                    .map(|path| path_text(path))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}

/// A repository-relative path as git writes it, with `/`.
pub fn path_text(path: &Path) -> String {
    path.components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// Where a worktree's merge goes and where it started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeBase {
    /// The branch the merge goes into; `None` when the chat started from a detached commit.
    pub branch: Option<String>,
    /// The commit the chat started from.
    pub commit: String,
}

/// What a merge would bring and what stands in its way ([`preview`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    /// The chat's branch (or its commit when the worktree is detached).
    pub branch: String,
    /// The files it changed since it left the base, uncommitted ones included.
    pub files: Vec<CommitFile>,
    /// Its commits that the base does not have.
    pub commits: u32,
    /// The worktree has uncommitted changes: the merge commits them first.
    pub uncommitted: bool,
    /// What stands in the way, the most pressing first; empty when Merge can go.
    pub obstacles: Vec<Obstacle>,
}

impl Preview {
    /// Lines added and removed over all text files.
    pub fn line_totals(&self) -> (u32, u32) {
        self.files
            .iter()
            .filter_map(|file| file.lines)
            .fold((0, 0), |(a, r), (fa, fr)| (a + fa, r + fr))
    }
}

/// The worktree's branch, or its commit when it is detached.
fn worktree_rev(worktree: &Repository) -> Result<String, GitError> {
    match worktree.head()? {
        Head::Branch { name, .. } => Ok(name),
        Head::Detached { oid } => Ok(oid),
        Head::Unborn { .. } => Err(GitError::Parse("the worktree has no commit".into())),
    }
}

/// The git version `repo` runs.
pub fn git_version(repo: &Repository) -> Result<GitVersion, GitError> {
    let text = repo.run_text(["version"])?;
    GitVersion::parse(&text).ok_or_else(|| GitError::Parse(format!("git version: {text}")))
}

/// What merging `worktree` into `base` in `project` would bring, and what stands in its way.
pub fn preview(
    project: &Repository,
    worktree: &Repository,
    base: &MergeBase,
) -> Result<Preview, GitError> {
    let branch = worktree_rev(worktree)?;
    let base_rev = base_rev(worktree, base);
    check_rev(&base_rev)?;
    let comparison = worktree.compare(&base_rev, &CompareTarget::WorkTree)?;
    let commits = commits_between(worktree, &base_rev, "HEAD")?;
    let status = worktree.status(StatusOptions::default())?;
    let uncommitted = !status.entries.is_empty();

    let mut obstacles = worktree_obstacles(worktree, &status);
    obstacles.extend(project_obstacles(
        project,
        &comparison.files,
        base,
        &branch,
    )?);
    Ok(Preview {
        branch,
        files: comparison.files,
        commits,
        uncommitted,
        obstacles,
    })
}

/// [`preview`] for the work of a chat on another machine, on its branch `branch`.
pub fn preview_work(
    project: &Repository,
    work: &Work,
    base: &MergeBase,
    branch: &str,
) -> Result<Preview, GitError> {
    let target = CompareTarget::Rev(work.commit.clone());
    let files = project.compare(&work.base, &target)?.files;
    let mut obstacles = work.obstacles.clone();
    obstacles.extend(project_obstacles(project, &files, base, branch)?);
    Ok(Preview {
        branch: branch.to_owned(),
        files,
        commits: commits_between(project, &work.base, &work.head)?,
        uncommitted: work.uncommitted(),
        obstacles,
    })
}

/// What in the project itself stands in the way of a merge of `branch`, which changes `files`.
fn project_obstacles(
    project: &Repository,
    files: &[CommitFile],
    base: &MergeBase,
    branch: &str,
) -> Result<Vec<Obstacle>, GitError> {
    let mut obstacles = Vec::new();
    match &base.branch {
        None => obstacles.push(Obstacle::DetachedStart {
            commit: base.commit.clone(),
            branch: branch.to_owned(),
        }),
        Some(base_branch) => {
            let version = git_version(project)?;
            if !version.can_merge() {
                obstacles.push(Obstacle::OldGit { version });
            }
            if let Some(operation) = operation_in_progress(project) {
                obstacles.push(Obstacle::InProgress(operation));
            }
            let head = project.head()?;
            if head.branch_name() != Some(base_branch.as_str()) {
                obstacles.push(Obstacle::OtherBranch {
                    current: match &head {
                        Head::Detached { oid } => short_id(oid).to_owned(),
                        other => other.label(),
                    },
                    base: base_branch.clone(),
                });
            }
            let local = project.status(StatusOptions::default())?;
            let touched = |path: &Path| {
                files
                    .iter()
                    .any(|file| file.path == path || file.old_path.as_deref() == Some(path))
            };
            // git merges only into a clean index: a staged change stands in the way even in a
            // file the merge does not change.
            let mut in_the_way: Vec<PathBuf> = local
                .entries
                .iter()
                .filter(|entry| {
                    entry.is_staged()
                        || touched(&entry.path)
                        || entry.orig_path.as_deref().is_some_and(touched)
                })
                .map(|entry| entry.path.clone())
                .collect();
            in_the_way.sort();
            in_the_way.dedup();
            if !in_the_way.is_empty() {
                obstacles.push(Obstacle::LocalChanges { files: in_the_way });
            }
        }
    }
    Ok(obstacles)
}

/// The revision a worktree is compared with: the base branch, or the commit the chat
/// started from once that branch is gone.
fn base_rev(repo: &Repository, base: &MergeBase) -> String {
    match &base.branch {
        Some(branch)
            if repo
                .run([
                    "show-ref",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{branch}"),
                ])
                .is_ok() =>
        {
            branch.clone()
        }
        _ => base.commit.clone(),
    }
}

/// What in the chat's worktree itself stands in the way: an operation it is in the middle
/// of, or files git lists as conflicted.
fn worktree_obstacles(worktree: &Repository, status: &super::StatusReport) -> Vec<Obstacle> {
    if let Some(operation) = operation_in_progress(worktree) {
        return vec![Obstacle::WorktreeInProgress(operation)];
    }
    let mut files: Vec<PathBuf> = status
        .entries
        .iter()
        .filter(|entry| entry.conflict.is_some())
        .map(|entry| entry.path.clone())
        .collect();
    if files.is_empty() {
        return Vec::new();
    }
    files.sort();
    vec![Obstacle::WorktreeConflicts { files }]
}

/// Step 1: commits everything uncommitted in `worktree`, new files included, with
/// `message`. The repository's hooks run as for any commit; one that refuses is an error
/// with its words. `None`: nothing was uncommitted.
pub fn commit_work(worktree: &Repository, message: &str) -> Result<Option<String>, GitError> {
    if worktree
        .status(StatusOptions::default())?
        .entries
        .is_empty()
    {
        return Ok(None);
    }
    if message.trim().is_empty() {
        return Err(GitError::InvalidArgument("the commit message is empty"));
    }
    worktree.stage_all()?;
    worktree
        .commit(message, super::CommitOptions::default())
        .map(Some)
}

/// Step 2: the files both `base` and `rev` changed since they parted, found without
/// touching the project's files or index (`git merge-tree --write-tree`).
pub fn conflicts(project: &Repository, base: &str, rev: &str) -> Result<Vec<PathBuf>, GitError> {
    merge_tree(project, base, rev).map(|(_, files)| files)
}

/// Whether `base` has all of `rev`'s work: its commits, or, after a squash, what they change.
/// A squash is no longer seen once `base` changes the same lines again.
pub fn has_landed(project: &Repository, base: &str, rev: &str) -> Result<bool, GitError> {
    if commits_between(project, base, rev)? == 0 {
        return Ok(true);
    }
    let (tree, files) = merge_tree(project, base, rev)?;
    let base_tree = project.run_text(["rev-parse", &format!("{base}^{{tree}}")])?;
    Ok(files.is_empty() && tree == base_tree)
}

/// Merges `rev` into `base` in git's memory only: the tree that comes of it, and the files in
/// conflict.
fn merge_tree(
    project: &Repository,
    base: &str,
    rev: &str,
) -> Result<(String, Vec<PathBuf>), GitError> {
    check_rev(base)?;
    check_rev(rev)?;
    let args: Vec<OsString> = [
        "merge-tree",
        "--write-tree",
        "--name-only",
        "-z",
        "--no-messages",
        base,
        rev,
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    let output = project.run_raw(&args)?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut fields = text.split('\0');
    let tree = fields.next().unwrap_or_default().trim().to_owned();
    match output.status.code() {
        Some(0) => Ok((tree, Vec::new())),
        // Conflicts: the tree's id, then each conflicted file, each ended by NUL, then an
        // empty field.
        Some(1) => {
            let mut files: Vec<PathBuf> = fields
                .take_while(|field| !field.is_empty())
                .map(PathBuf::from)
                .collect();
            files.dedup();
            Ok((tree, files))
        }
        code => Err(GitError::Command {
            args: args
                .iter()
                .map(|a| a.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" "),
            code,
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }),
    }
}

/// Step 3: merges `rev`, the branch `branch`, into the project's checked-out branch with a merge
/// commit and the message git gives one (`Merge branch '<branch>'`). Returns the merge commit.
pub fn merge_no_ff(project: &Repository, rev: &str, branch: &str) -> Result<String, GitError> {
    check_rev(rev)?;
    if rev == branch {
        project.run(["merge", "--no-ff", "--no-edit", rev, "--"])?;
    } else {
        // The branch is not here: git would name the commit.
        let into = match project.head()?.branch_name() {
            None | Some("main" | "master") => String::new(),
            Some(into) => format!(" into {into}"),
        };
        let message = format!("Merge branch '{branch}'{into}");
        project.run(["merge", "--no-ff", "-m", &message, rev, "--"])?;
    }
    project.run_text(["rev-parse", "HEAD"])
}

/// How a merge ended ([`merge`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeOutcome {
    /// Merged; the merge commit.
    Merged {
        /// The merge commit's id.
        commit: String,
    },
    /// Nothing was merged: these files changed on both sides. The chat's work is committed.
    Conflicts {
        /// The files, relative to the repository.
        files: Vec<PathBuf>,
    },
    /// The base has all of the branch already: no merge commit was made.
    NothingToMerge,
}

/// Refuses a merge into anything but `base` checked out in a project at rest: a merge
/// goes into whatever is checked out, and one already in the middle of a merge would be
/// taken for this one's.
fn check_target(project: &Repository, base: &str) -> Result<(), GitError> {
    if project.head()?.branch_name() != Some(base) {
        return Err(GitError::InvalidArgument(
            "the project does not have the base branch checked out",
        ));
    }
    if operation_in_progress(project).is_some() {
        return Err(GitError::InvalidArgument(
            "the project is in the middle of a merge, rebase or cherry-pick",
        ));
    }
    Ok(())
}

/// Merges the chat's work in `worktree` into `base` in `project`: commits what is
/// uncommitted with `message`, checks for conflicts, and merges only without any.
pub fn merge(
    project: &Repository,
    worktree: &Repository,
    base: &str,
    message: &str,
) -> Result<MergeOutcome, GitError> {
    check_target(project, base)?;
    let status = worktree.status(StatusOptions::default())?;
    if !worktree_obstacles(worktree, &status).is_empty() {
        return Err(GitError::InvalidArgument(
            "the chat's worktree is in the middle of a merge or has conflicts",
        ));
    }
    commit_work(worktree, message)?;
    let rev = worktree_rev(worktree)?;
    merge_clean(project, base, &rev, &rev)
}

/// [`merge`] for the work of a chat on another machine, read here after all of it was committed on
/// `branch` there.
pub fn merge_brought(
    project: &Repository,
    work: &Work,
    base: &str,
    branch: &str,
) -> Result<MergeOutcome, GitError> {
    check_target(project, base)?;
    if !work.obstacles.is_empty() || work.uncommitted() {
        return Err(GitError::InvalidArgument(
            "the chat's worktree is in the middle of a merge, or has changes that are not committed",
        ));
    }
    merge_clean(project, base, &work.head, branch)
}

/// Merges `rev`, the branch `branch`, when nothing of it conflicts with `base`.
fn merge_clean(
    project: &Repository,
    base: &str,
    rev: &str,
    branch: &str,
) -> Result<MergeOutcome, GitError> {
    if commits_between(project, base, rev)? == 0 {
        return Ok(MergeOutcome::NothingToMerge);
    }
    let files = conflicts(project, base, rev)?;
    if !files.is_empty() {
        return Ok(MergeOutcome::Conflicts { files });
    }
    Ok(MergeOutcome::Merged {
        commit: merge_no_ff(project, rev, branch)?,
    })
}

/// How Merge Anyway ended ([`merge_anyway`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnywayOutcome {
    /// It merged after all (the base changed since the check).
    Merged {
        /// The merge commit's id.
        commit: String,
    },
    /// git stopped with conflicts in these files; the project is in the middle of a merge.
    Conflicted {
        /// The conflicted files, relative to the repository.
        files: Vec<PathBuf>,
    },
    /// The base has all of the branch already: no merge commit was made.
    NothingToMerge,
}

/// Merges the worktree's branch into `base` in the project in spite of conflicts: git
/// leaves its conflict markers and the project in the middle of a merge, as a merge in a
/// terminal does. `None`: the chat started from a commit, and nothing is merged.
pub fn merge_anyway(
    project: &Repository,
    worktree: &Repository,
    base: Option<&str>,
) -> Result<AnywayOutcome, GitError> {
    let rev = worktree_rev(worktree)?;
    merge_anyway_at(project, &rev, &rev, base)
}

/// [`merge_anyway`] for the branch `branch` whose last commit is `rev`, which has no worktree here.
pub fn merge_anyway_at(
    project: &Repository,
    rev: &str,
    branch: &str,
    base: Option<&str>,
) -> Result<AnywayOutcome, GitError> {
    let base = base.ok_or(GitError::InvalidArgument(
        "the chat started from a commit, not a branch",
    ))?;
    check_target(project, base)?;
    if commits_between(project, base, rev)? == 0 {
        return Ok(AnywayOutcome::NothingToMerge);
    }
    match merge_no_ff(project, rev, branch) {
        Ok(commit) => Ok(AnywayOutcome::Merged { commit }),
        Err(err) => {
            if operation_in_progress(project) != Some(Operation::Merge) {
                return Err(err);
            }
            Ok(AnywayOutcome::Conflicted {
                files: conflicted_files(project)?,
            })
        }
    }
}

/// The files git lists as conflicted in the project.
pub fn conflicted_files(project: &Repository) -> Result<Vec<PathBuf>, GitError> {
    let mut files: Vec<PathBuf> = project
        .status(StatusOptions::default())?
        .entries
        .into_iter()
        .filter(|entry| entry.conflict.is_some())
        .map(|entry| entry.path)
        .collect();
    files.sort();
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::super::worktree::{WorktreeSettings, create};
    use super::*;
    use crate::test_support::{
        TempDir, changed, changed_files, commit_all, git, git_options, git_status, init_repo, repo,
    };

    /// A project on main with a.rs, b.rs and other.rs, and the worktree of a chat.
    struct Chat {
        main: TempDir,
        path: PathBuf,
        project: Repository,
        worktree: Repository,
        base: MergeBase,
    }

    impl Chat {
        fn new(label: &str) -> Self {
            let main = init_repo(label);
            main.write("a.rs", "a1\na2\na3\n");
            main.write("b.rs", "b1\nb2\nb3\n");
            main.write("other.rs", "other\n");
            commit_all(&main, "init");
            Self::of(main)
        }

        /// A chat that starts from what `main` has checked out.
        fn of(main: TempDir) -> Self {
            let settings = WorktreeSettings::default();
            let created = create(main.path(), "Fix it", &settings, &git_options());
            let created = created.expect("create");
            Self {
                project: repo(&main),
                worktree: repo(&created.path),
                base: MergeBase {
                    branch: created.record.base_branch,
                    commit: created.record.base_commit,
                },
                path: created.path,
                main,
            }
        }

        /// The chat and main both change a.rs and b.rs; the chat also adds c.rs.
        fn conflicting(label: &str) -> Self {
            let chat = Self::new(label);
            chat.write("a.rs", "a1\nCHAT\na3\n");
            chat.write("b.rs", "b1\nCHAT\nb3\n");
            chat.write("c.rs", "chat only\n");
            chat.main.write("a.rs", "a1\nMAIN\na3\n");
            chat.main.write("b.rs", "b1\nMAIN\nb3\n");
            commit_all(&chat.main, "main moves on");
            chat
        }

        /// Writes a file of the worktree.
        fn write(&self, rel: &str, text: &str) {
            std::fs::write(self.path.join(rel), text).expect("write");
        }

        fn preview(&self) -> Preview {
            preview(&self.project, &self.worktree, &self.base).expect("preview")
        }

        /// What stands in the way, as the card says it.
        fn in_the_way(&self) -> Vec<String> {
            let obstacles = self.preview().obstacles;
            obstacles.iter().map(Obstacle::message).collect()
        }

        fn merge(&self, message: &str) -> Result<MergeOutcome, GitError> {
            merge(&self.project, &self.worktree, "main", message)
        }

        fn merge_anyway(&self) -> Result<AnywayOutcome, GitError> {
            merge_anyway(&self.project, &self.worktree, Some("main"))
        }
    }

    /// The commit `dir` is at.
    fn head(dir: impl AsRef<Path>) -> String {
        git(dir, &["rev-parse", "HEAD"]).trim().to_owned()
    }

    /// The message of the last commit in `dir`, its first line.
    fn last_message(dir: impl AsRef<Path>) -> String {
        git(dir, &["log", "-1", "--format=%s"]).trim().to_owned()
    }

    fn short_status(repo: &Repository) -> Vec<String> {
        changed(&repo.status(StatusOptions::default()).expect("status"))
    }

    /// Whether git was not asked at all: the merge could not go where it should.
    fn is_refused<T>(result: Result<T, GitError>) -> bool {
        matches!(result, Err(GitError::InvalidArgument(_)))
    }

    #[test]
    fn what_stands_in_the_way_of_a_merge_is_named() {
        let chat = Chat::new("merge-obstacles");
        let main = &chat.main;
        chat.write("a.rs", "a1\nA2\na3\n");
        chat.write("new.rs", "from the chat\n");
        commit_all(&chat.path, "chat work");
        chat.write("b.rs", "b1\nB2\nb3\n");
        let preview = chat.preview();
        let files = changed_files(&preview.files);
        assert_eq!(files, ["M a.rs +1 -1", "M b.rs +1 -1", "A new.rs +1 -0"]);
        assert_eq!(preview.line_totals(), (3, 2));
        assert_eq!((preview.commits, preview.uncommitted), (1, true));
        assert_eq!(preview.obstacles, []);

        // Changes in the project, in the files the merge changes; other.rs may stay.
        for file in ["a.rs", "b.rs", "new.rs", "other.rs"] {
            main.write(file, "local\n");
        }
        let local = "Commit or stash these in the project first: ";
        let named = [format!("{local}a.rs, b.rs, new.rs.")];
        assert_eq!(chat.in_the_way(), named);
        // A staged one stops git whatever file it is in.
        git(main, &["stash", "-q", "-u"]);
        main.write("other.rs", "staged\n");
        git(main, &["add", "other.rs"]);
        assert_eq!(chat.in_the_way(), [format!("{local}other.rs.")]);
        git(main, &["reset", "-q", "--hard"]);

        git(main, &["switch", "-q", "-c", "feature-x"]);
        let elsewhere = "The project is on feature-x. Merge goes into main.";
        assert_eq!(chat.in_the_way(), [elsewhere]);
        assert!(is_refused(chat.merge("Fix it")));

        // Something the person has not finished in the project.
        main.write("other.rs", "feature\n");
        commit_all(main, "feature");
        git(main, &["switch", "-q", "main"]);
        main.write("other.rs", "main\n");
        commit_all(main, "main");
        for (operation, words) in [
            ("merge", "a merge"),
            ("cherry-pick", "a cherry-pick"),
            ("revert", "a revert"),
            ("rebase", "a rebase"),
        ] {
            assert!(!git_status(main, &[operation, "feature-x"]), "{operation}");
            let said = format!("The project is in the middle of {words}. Finish it first.");
            assert_eq!(chat.in_the_way()[0], said);
            assert!(is_refused(chat.merge("Fix it")), "{operation}");
            git(main, &[operation, "--abort"]);
        }
        assert_eq!(chat.preview().obstacles, []);

        #[cfg(unix)]
        {
            let version = "case \"$*\" in *version) echo 'git version 2.30.9'; exit;; esac";
            let bin = TempDir::new("merge-old-git");
            let options = crate::git::GitOptions {
                git_binary: bin.script("git", &format!("{version}\nexec git \"$@\"")),
                ..git_options()
            };
            let project = crate::test_support::repo_with(main, options);
            let old = super::preview(&project, &chat.worktree, &chat.base);
            let old = old.expect("preview").obstacles;
            let said = "Merging needs git 2.38 or newer. This is git 2.30.";
            assert_eq!(
                old.iter().map(Obstacle::message).collect::<Vec<_>>(),
                [said]
            );
        }
    }

    /// A chat that started from a commit has no branch to merge into; where the branch is gone
    /// since, what the chat changed is read from the commit it started from.
    #[test]
    fn a_start_whose_branch_is_not_there_is_told() {
        let tmp = init_repo("merge-detached");
        tmp.write("a.rs", "a\n");
        commit_all(&tmp, "init");
        git(&tmp, &["switch", "-q", "--detach"]);
        let chat = Chat::of(tmp);
        let start = &chat.base.commit[..7];
        let said = "Merge glint/fix-it yourself.";
        let said = format!("This chat started from {start}, not a branch. {said}");
        assert_eq!(chat.in_the_way(), [said]);
        let anyway = merge_anyway(&chat.project, &chat.worktree, None);
        assert!(is_refused(anyway));

        let tmp = init_repo("merge-base-gone");
        tmp.write("a.rs", "a\n");
        commit_all(&tmp, "init");
        git(&tmp, &["switch", "-q", "-c", "feat"]);
        let chat = Chat::of(tmp);
        chat.write("b.rs", "b\n");
        commit_all(&chat.path, "work");
        git(&chat.main, &["switch", "-q", "main"]);
        git(&chat.main, &["branch", "-q", "-D", "feat"]);
        let preview = chat.preview();
        assert_eq!(changed_files(&preview.files), ["A b.rs +1 -0"]);
        assert_eq!(preview.commits, 1);
        let said = "The project is on main. Merge goes into feat.";
        assert_eq!(chat.in_the_way(), [said]);
    }

    #[test]
    fn versions_parse() {
        let version = |text: &str| GitVersion::parse(text).expect("parse");
        let apple = version("git version 2.39.3 (Apple Git-146)");
        assert_eq!((apple.major, apple.minor), (2, 39));
        assert!(apple.can_merge());
        let windows = version("git version 2.45.1.windows.1\n");
        assert_eq!(windows.to_string(), "2.45");
        assert!(!version("git version 2.37.0").can_merge());
        assert!(GitVersion::parse("3.0.0").is_none());
    }

    #[test]
    fn merge_commits_then_merges() {
        let chat = Chat::new("merge-clean");
        let main = &chat.main;
        let start = head(main);
        // A branch the base has all of makes no commit.
        let nothing = chat.merge("Nothing").expect("merge");
        assert_eq!(nothing, MergeOutcome::NothingToMerge);
        let nothing = chat.merge_anyway().expect("merge anyway");
        assert_eq!(nothing, AnywayOutcome::NothingToMerge);
        assert_eq!(head(main), start);

        chat.write("a.rs", "a1\nA2\na3\n");
        chat.write("new.rs", "brand new\n");
        // What the project changed in files the chat did not stays as it is.
        main.write("other.rs", "changed in the project\n");
        main.write("scratch.txt", "untracked\n");
        let merged = chat.merge("Fix the caret blink").expect("merge");
        let commit = head(main);
        assert_eq!(merged, MergeOutcome::Merged { commit });
        // The chat's work is one commit on its branch, with the message.
        assert_eq!(last_message(&chat.path), "Fix the caret blink");
        assert_eq!(short_status(&chat.worktree), [""; 0]);
        // The project got a merge commit with git's message.
        assert_eq!(last_message(main), "Merge branch 'glint/fix-it'");
        let parents = git(main, &["log", "-1", "--format=%P"]);
        let work = head(&chat.path);
        assert_eq!(parents.trim(), format!("{start} {work}"));
        assert_eq!(main.read("a.rs").as_deref(), Some("a1\nA2\na3\n"));
        assert_eq!(main.read("new.rs").as_deref(), Some("brand new\n"));
        let local = [".M other.rs", ".? scratch.txt"];
        assert_eq!(short_status(&chat.project), local);

        // Nothing differs any more; a later merge takes only what came since.
        assert_eq!(chat.preview().files, []);
        let again = chat.merge("Again").expect("merge");
        assert_eq!(again, MergeOutcome::NothingToMerge);
        chat.write("b.rs", "b1\nB2\nb3\n");
        let more = chat.merge("More").expect("merge");
        let commit = head(main);
        assert_eq!(more, MergeOutcome::Merged { commit });
        assert_eq!(main.read("b.rs").as_deref(), Some("b1\nB2\nb3\n"));
    }

    #[cfg(unix)]
    #[test]
    fn a_refusing_hook_stops_the_merge() {
        let chat = Chat::new("merge-hook");
        let hook = "echo 'no commits today' >&2; exit 1";
        chat.main.script(".git/hooks/pre-commit", hook);
        chat.write("a.rs", "a1\nA2\na3\n");
        let before = head(&chat.main);
        let err = chat.merge("Blocked").unwrap_err();
        assert!(err.words().contains("no commits today"), "{err}");
        assert_eq!(head(&chat.main), before);
        assert_eq!(short_status(&chat.project), [""; 0]);
        assert_eq!(short_status(&chat.worktree), ["M. a.rs"]);
    }

    #[test]
    fn conflicts_are_found_first_and_left_only_by_merge_anyway() {
        let chat = Chat::conflicting("merge-conflicts");
        let main = &chat.main;
        main.write("other.rs", "local\n");
        let index = || std::fs::read(main.path().join(".git/index")).expect("index");
        let before = (head(main), short_status(&chat.project), index());
        let files: Vec<PathBuf> = vec!["a.rs".into(), "b.rs".into()];
        let conflicts = MergeOutcome::Conflicts {
            files: files.clone(),
        };
        assert_eq!(chat.merge("Chat work").expect("merge"), conflicts);
        // The project is as it was: files, index, HEAD, no merge in progress.
        let after = (head(main), short_status(&chat.project), index());
        assert_eq!(after, before);
        assert_eq!(operation_in_progress(&chat.project), None);
        // The chat's work is committed on its branch.
        assert_eq!(short_status(&chat.worktree), [""; 0]);
        assert_eq!(last_message(&chat.path), "Chat work");

        // Merge Anyway goes only into the base, checked out in a project at rest.
        git(main, &["switch", "-q", "-c", "elsewhere"]);
        assert!(is_refused(chat.merge_anyway()), "another branch");
        git(main, &["switch", "-q", "main"]);
        assert!(!git_status(main, &["cherry-pick", "glint/fix-it"]));
        assert!(is_refused(chat.merge_anyway()), "in the middle of another");
        git(main, &["cherry-pick", "--abort"]);
        assert_eq!(head(main), before.0);

        let anyway = chat.merge_anyway().expect("merge anyway");
        assert_eq!(anyway, AnywayOutcome::Conflicted { files });
        let merging = Some(Operation::Merge);
        assert_eq!(operation_in_progress(&chat.project), merging);
        assert!(main.read("a.rs").expect("a.rs").contains("<<<<<<<"));
        // The file only the chat changed is merged in.
        let left = ["A. c.rs", ".M other.rs", "UU a.rs", "UU b.rs"];
        assert_eq!(short_status(&chat.project), left);
    }

    /// The agent's own merge of the base, stopped at conflicts in the worktree, stands in
    /// the way: committing it would land the conflict markers in the project. So do
    /// conflicted files left without an operation (a `stash pop`).
    #[test]
    fn a_worktree_mid_merge_stands_in_the_way() {
        let chat = Chat::conflicting("merge-worktree-mid");
        commit_all(&chat.path, "chat work");
        assert!(!git_status(&chat.path, &["merge", "main"]));
        let said = "The chat's worktree is in the middle of a merge. Finish it there first.";
        assert_eq!(chat.in_the_way(), [said]);
        let before = head(&chat.main);
        assert!(is_refused(chat.merge("Chat work")));
        assert_eq!(head(&chat.main), before);
        assert_eq!(short_status(&chat.project), [""; 0]);
        git(&chat.path, &["merge", "--abort"]);

        chat.write("other.rs", "stashed\n");
        git(&chat.path, &["stash", "-q"]);
        chat.write("other.rs", "committed\n");
        commit_all(&chat.path, "other");
        assert!(!git_status(&chat.path, &["stash", "pop", "-q"]));
        let said = "The chat's worktree has conflicts in other.rs. Resolve them there first.";
        assert_eq!(chat.in_the_way(), [said]);
        assert!(is_refused(chat.merge("Chat work")));
    }

    /// Work that reached the base by a fast-forward or a squash is there; work that did not,
    /// or that conflicts with the base, is not.
    #[test]
    fn landed_work_is_known() {
        let chat = Chat::new("merge-landed");
        let main = &chat.main;
        let branch = worktree_rev(&chat.worktree).expect("the branch");
        let landed = || has_landed(&chat.project, "main", &branch).expect("landed");
        let work = |file: &str, text: &str| {
            chat.write(file, text);
            commit_all(&chat.path, text);
        };
        work("a.rs", "a1\nA2\na3\n");
        work("b.rs", "b1\nB2\nb3\n");
        assert!(!landed());
        git(main, &["merge", "-q", "--squash", &branch]);
        commit_all(main, "squashed");
        assert!(landed(), "after a squash");
        main.write("other.rs", "main moves on\n");
        commit_all(main, "later");
        assert!(landed(), "after a squash and more work");
        work("a.rs", "a1\nnewer\na3\n");
        assert!(!landed(), "with a newer commit");
        git(&chat.path, &["merge", "-q", "-X", "ours", "main"]);
        git(main, &["merge", "-q", "--ff-only", &branch]);
        assert!(landed(), "after a fast-forward");
        work("a.rs", "a1\nbranch\na3\n");
        main.write("a.rs", "a1\nmain\na3\n");
        commit_all(main, "the same line");
        assert!(!landed(), "in conflict");
    }
}
