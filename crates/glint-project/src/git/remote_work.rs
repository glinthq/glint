//! What a chat has done in its worktree on another machine, read into this machine's repository:
//! there the files stay as they are, and here they are commits under `refs/glint/chats/`, which
//! no list of branches and no history shows. What is changed, compared and merged is then read
//! here as for any other revision, also while the machine is off.
//!
//! [`bring`] asks once: git there writes everything in the worktree, uncommitted files included,
//! as one commit on top of the branch's last, with an index of its own (the agent's index is only
//! read), and packs what this repository does not have (`git bundle`). The script that does it is
//! given to git as an alias, so it runs in the shell git itself brings, on Windows too, and takes
//! one round trip.
//!
//! Every call is blocking and goes over the network: never on the UI thread.

use std::path::PathBuf;

use glint_platform::remote::Error;

use super::commit::check_rev;
use super::merge::{MergeBase, Obstacle, Operation};
use super::remote_machine::Git;
use super::worktree::{Loss, commits_between};
use super::{CompareTarget, GitError, GitOptions, Repository};

/// Where the work of chats on other machines is kept here: one ref for each chat.
pub const REFS: &str = "refs/glint/chats";

/// The ref the work is written to there. Each worktree has its own `refs/worktree/`.
const THERE: &str = "refs/worktree/glint/work";

/// What [`bring`] runs there, in the worktree. Its arguments: the branch the work started from, the
/// commit this repository had last, and commits it has now. It says what it found, one thing on a
/// line, then an empty line and the bundle, unless there is nothing to send.
///
/// Its index is a copy with the time of the agent's, by which git knows which files it must read
/// again. Each run has its own: one that was cut off here may go on there, or have left a lock.
const SCRIPT: &str = r#"!f() { set -e;
base=$1; had=$2; shift 2;
dir=$(git rev-parse --absolute-git-dir);
own="$dir/glint-index.$$"; rm -f "$own" "$own.lock";
trap 'rm -f "$own" "$own.lock"' EXIT; trap 'exit 1' HUP INT TERM;
cp -p "$dir/index" "$own" 2>/dev/null || :;
export GIT_INDEX_FILE="$own";
git add -A --ignore-errors >/dev/null 2>&1 || :;
tree=$(git write-tree);
unset GIT_INDEX_FILE;
head=$(git rev-parse HEAD); work=$head;
if [ "$tree" != "$(git rev-parse 'HEAD^{tree}')" ]; then
export GIT_AUTHOR_NAME=Glint GIT_AUTHOR_EMAIL=glint@localhost GIT_AUTHOR_DATE='@0 +0000';
export GIT_COMMITTER_NAME=Glint GIT_COMMITTER_EMAIL=glint@localhost GIT_COMMITTER_DATE='@0 +0000';
work=$(git commit-tree "$tree" -p "$head" -m 'What is not committed yet');
fi;
git update-ref REF "$work";
echo "head $head"; echo "work $work";
echo "branch $(git symbolic-ref --quiet --short HEAD || :)";
echo "base $(git merge-base HEAD "refs/remotes/origin/$base" 2>/dev/null || :)";
for state in rebase-merge rebase-apply MERGE_HEAD CHERRY_PICK_HEAD REVERT_HEAD; do
if [ -e "$dir/$state" ]; then echo "state $state"; break; fi; done;
git diff --name-only --diff-filter=U | sed 's/^/conflict /';
echo;
if [ "$work" = "$had" ]; then exit 0; fi;
not=; for one in "$@"; do
if git cat-file -e "$one^{commit}" 2>/dev/null; then not="$not ^$one"; fi; done;
if [ -n "$(git rev-list -n 1 REF $not)" ]; then git bundle create --quiet - REF $not; fi;
}; f"#;

/// The ref the branch a chat's work goes into is written to there, for the agent to merge.
const BASE_THERE: &str = "refs/worktree/glint/base";

/// What [`send_base`] runs there, with a bundle on its stdin. Its argument: the ref in the bundle.
const TAKE_BASE: &str = r#"!f() { set -e;
file=$(git rev-parse --absolute-git-dir)/glint-base.bundle;
cat > "$file";
git fetch --quiet --no-tags --no-write-fetch-head --no-auto-gc "$file" "+$1:REF";
rm -f "$file"; }; f"#;

/// The work of a chat on another machine, as it was when it was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Work {
    /// The commit here with every file as it was there, uncommitted ones included.
    pub commit: String,
    /// The last commit of the branch there.
    pub head: String,
    /// The branch checked out there; `None` when it is detached.
    pub branch: Option<String>,
    /// The commit it is compared with: the last one it has in common with the branch it started
    /// from, here or on `origin`.
    pub base: String,
    /// What there stands in the way of a merge.
    pub obstacles: Vec<Obstacle>,
}

impl Work {
    /// Whether something there is not committed.
    pub fn uncommitted(&self) -> bool {
        self.commit != self.head
    }

    /// What removing the worktree there would lose. `base` is where the chat started.
    pub fn loss(&self, project: &Repository, base: &MergeBase) -> Result<Loss, GitError> {
        let uncommitted = match self.uncommitted() {
            true => project
                .compare(&self.head, &CompareTarget::Rev(self.commit.clone()))?
                .files
                .into_iter()
                .map(|file| file.path)
                .collect(),
            false => Vec::new(),
        };
        let label = match &base.branch {
            Some(branch) => branch.clone(),
            None => super::worktree::short_id(&base.commit).to_owned(),
        };
        Ok(Loss {
            uncommitted,
            unmerged_commits: commits_between(project, &self.base, &self.head)?,
            base: label,
            branch: self.branch.clone(),
        })
    }
}

/// Why the work could not be read.
#[derive(Debug, thiserror::Error)]
pub enum WorkError {
    /// The worktree is not there any more.
    #[error("{worktree} is not there any more.")]
    Gone {
        /// Its folder there.
        worktree: String,
    },
    /// The machine did not answer, or git there refused.
    #[error(transparent)]
    There(#[from] Error),
    /// git here refused.
    #[error(transparent)]
    Here(#[from] GitError),
    /// What came could not be put on this machine's disk.
    #[error("Could not write {path}: {source}", path = .path.display())]
    Write {
        /// The file.
        path: PathBuf,
        /// What the system said.
        source: std::io::Error,
    },
    /// git there answered something else.
    #[error("git there answered: {0}")]
    Answer(String),
}

/// What the script said, before the bundle.
#[derive(Default)]
struct Said {
    head: String,
    work: String,
    branch: Option<String>,
    base: Option<String>,
    state: Option<Operation>,
    conflicts: Vec<PathBuf>,
}

impl Said {
    fn parse(text: &str) -> Option<Self> {
        let mut said = Self::default();
        for line in text.lines() {
            let (what, value) = line.split_once(' ')?;
            let named = || Some(value.trim().to_owned()).filter(|value| !value.is_empty());
            match what {
                "head" => said.head = named()?,
                "work" => said.work = named()?,
                "branch" => said.branch = named(),
                "base" => said.base = named(),
                "state" => {
                    said.state = Some(match value {
                        "MERGE_HEAD" => Operation::Merge,
                        "CHERRY_PICK_HEAD" => Operation::CherryPick,
                        "REVERT_HEAD" => Operation::Revert,
                        _ => Operation::Rebase,
                    });
                }
                "conflict" => said.conflicts.push(value.into()),
                _ => return None,
            }
        }
        (!said.head.is_empty() && !said.work.is_empty()).then_some(said)
    }

    fn obstacles(&mut self) -> Vec<Obstacle> {
        if let Some(operation) = self.state {
            return vec![Obstacle::WorktreeInProgress(operation)];
        }
        let files = std::mem::take(&mut self.conflicts);
        match files.is_empty() {
            true => Vec::new(),
            false => vec![Obstacle::WorktreeConflicts { files }],
        }
    }
}

/// The ref here with the work of the chat `chat`.
fn ref_of(chat: &str) -> String {
    format!("{REFS}/{chat}")
}

/// Reads what is in the worktree `worktree` there into `project`, the repository here, as the work
/// of the chat `chat`. `base` is where the chat started. One at a time for a chat: both sides keep
/// what was read last under its name.
pub fn bring(
    git: &Git,
    worktree: &str,
    project: &Repository,
    chat: &str,
    base: &MergeBase,
) -> Result<Work, WorkError> {
    let kept = ref_of(chat);
    let had = commit_of(project, &kept);
    let branch = base.branch.as_deref().unwrap_or_default();
    let mut args = vec![
        "-c".to_owned(),
        "core.quotePath=false".into(),
        "-c".into(),
        "core.safecrlf=false".into(),
        "-c".into(),
        alias("glint-work", SCRIPT, THERE),
        "glint-work".into(),
        branch.to_owned(),
        had.clone().unwrap_or_default(),
    ];
    args.extend(had.iter().cloned());
    args.extend(known_here(project, base));
    let said = match git.machine.run(&git.command(worktree, args)) {
        Ok(output) => output.stdout,
        Err(error @ Error::Failed { .. }) => {
            return Err(match git.machine.is_dir(worktree) {
                Ok(false) => WorkError::Gone {
                    worktree: worktree.to_owned(),
                },
                _ => error.into(),
            });
        }
        Err(error) => return Err(error.into()),
    };
    // The empty line that ends what it says.
    let end = said.windows(2).position(|two| two == b"\n\n");
    let (words, bundle) = match end {
        Some(at) => (&said[..at], &said[at + 2..]),
        None => (&said[..], &[][..]),
    };
    let words = String::from_utf8_lossy(words);
    let mut found =
        Said::parse(&words).ok_or_else(|| WorkError::Answer(words.trim().to_owned()))?;
    if bundle.is_empty() {
        check_rev(&found.work)?;
        project.run(["update-ref", &kept, &found.work])?;
    } else {
        unpack(project, bundle, &kept)?;
    }
    Ok(Work {
        base: base_here(project, base, &found)?,
        obstacles: found.obstacles(),
        commit: found.work,
        head: found.head,
        branch: found.branch,
    })
}

/// The commit `rev` is here, if it is one.
fn commit_of(project: &Repository, rev: &str) -> Option<String> {
    let rev = format!("{rev}^{{commit}}");
    project
        .run_text(["rev-parse", "--verify", "--quiet", &rev])
        .ok()
        .filter(|commit| !commit.is_empty())
}

/// Commits of this repository the other machine may have too: what they reach is not sent. The
/// base branch goes back in ever longer steps, since either machine may have fetched last.
fn known_here(project: &Repository, base: &MergeBase) -> Vec<String> {
    let mut known: Vec<String> = commit_of(project, &base.commit).into_iter().collect();
    let Some(branch) = base.branch.as_deref() else {
        return known;
    };
    for name in [
        format!("refs/remotes/origin/{branch}"),
        format!("refs/heads/{branch}"),
    ] {
        let list = ["rev-list", "--first-parent", "-n", "4097", &name, "--"];
        // The branch is not here: nothing is known of it.
        let Ok(commits) = project.run_text(list) else {
            continue;
        };
        let commits: Vec<&str> = commits.lines().collect();
        let steps = std::iter::successors(Some(1usize), |step| step.checked_mul(2));
        known.extend(
            std::iter::once(0)
                .chain(steps)
                .map_while(|step| commits.get(step))
                .map(|commit| (*commit).to_owned()),
        );
    }
    known
}

/// Puts what `bundle` has into `project`, with its commit as `kept`.
fn unpack(project: &Repository, bundle: &[u8], kept: &str) -> Result<(), WorkError> {
    let name = format!("glint-work-{}.bundle", kept.replace('/', "-"));
    let path = glint_platform::temp::run_dir(&name);
    let done = match std::fs::write(&path, bundle) {
        Ok(()) => project
            .run([
                "fetch".into(),
                "--quiet".into(),
                "--no-tags".into(),
                "--no-write-fetch-head".into(),
                "--no-auto-gc".into(),
                path.clone().into_os_string(),
                format!("+{THERE}:{kept}").into(),
            ])
            .map(drop)
            .map_err(WorkError::from),
        Err(source) => Err(WorkError::Write {
            path: path.clone(),
            source,
        }),
    };
    if let Err(error) = std::fs::remove_file(&path) {
        log::debug!("{} was not removed: {error}", path.display());
    }
    done
}

/// The commit the work is compared with. The branch it started from may be ahead there (it starts
/// from `origin`) or here (the work was merged): of the two places where the ways part, the later.
fn base_here(project: &Repository, base: &MergeBase, found: &Said) -> Result<String, GitError> {
    let there = found
        .base
        .clone()
        .filter(|commit| commit_of(project, commit).is_some());
    let here = base.branch.as_deref().and_then(|branch| {
        let branch = format!("refs/heads/{branch}");
        project
            .run_text(["merge-base", &found.head, &branch])
            .ok()
            .filter(|commit| !commit.is_empty())
    });
    match (there, here) {
        (Some(there), Some(here)) => {
            // Nothing of `there` is missing in `here`: it is the later one, or the same.
            Ok(match commits_between(project, &here, &there)? {
                0 => here,
                _ => there,
            })
        }
        (Some(one), None) | (None, Some(one)) => Ok(one),
        (None, None) => Ok(base.commit.clone()),
    }
}

/// An alias of git's that runs `script` in the shell git itself brings, with `there` for `REF`.
fn alias(name: &str, script: &str, there: &str) -> String {
    let script = script.replace("REF", there).replace('\n', " ");
    format!("alias.{name}={script}")
}

/// Gives the worktree there the branch `work` goes into as it is here, which `origin` may not have
/// yet: the agent there merges it to resolve a conflict. Returns its last commit.
pub fn send_base(
    git: &Git,
    worktree: &str,
    project: &Repository,
    branch: &str,
    work: &Work,
) -> Result<String, WorkError> {
    check_rev(branch)?;
    let name = format!("refs/heads/{branch}");
    let commit = project.run_text(["rev-parse", "--verify", &format!("{name}^{{commit}}")])?;
    // `work.base` is on both sides.
    if commits_between(project, &work.base, &commit)? > 0 {
        let since = format!("^{}", work.base);
        let bundle = project.run(["bundle", "create", "--quiet", "-", &name, &since])?;
        let args = [
            "-c".to_owned(),
            alias("glint-base", TAKE_BASE, BASE_THERE),
            "glint-base".into(),
            name,
        ];
        git.machine
            .run_with_input(&git.command(worktree, args), &bundle)?;
    }
    Ok(commit)
}

/// Commits everything there that is not committed, with `message`, as a person would: the hooks of
/// the repository run. Returns whether there was anything.
pub fn commit_there(git: &Git, worktree: &str, message: &str) -> Result<bool, Error> {
    git.run(worktree, ["add", "-A"])?;
    let staged = git.run(worktree, ["diff", "--cached", "--name-only"])?;
    if staged.trim().is_empty() {
        return Ok(false);
    }
    git.run(worktree, ["commit", "--quiet", "-m", message])?;
    Ok(true)
}

/// Pushes `branch` from the worktree there to `origin`. Returns the commit it is at.
pub fn push_there(git: &Git, worktree: &str, branch: &str) -> Result<String, Error> {
    let commit = git.run(worktree, ["rev-parse", &format!("refs/heads/{branch}")])?;
    super::remote_machine::push(git, worktree, branch)?;
    Ok(commit.trim().to_owned())
}

/// Tells this repository that `origin` has `branch` at `commit`, as git does after a push of its
/// own. The commit came here from the other machine ([`bring`]): `origin` is not asked for it.
pub fn note_pushed(project: &Repository, branch: &str, commit: &str) -> Result<(), WorkError> {
    check_rev(commit)?;
    let name = format!("refs/remotes/origin/{branch}");
    project.run(["update-ref", &name, commit])?;
    Ok(())
}

/// Removes the worktree there; `force` one with changes too. Its branch goes with it when `merged`:
/// the base has all of it.
pub fn remove_there(
    git: &Git,
    clone: &str,
    worktree: &str,
    branch: &str,
    merged: bool,
    force: bool,
) -> Result<(), Error> {
    match super::remote_machine::worktree_remove(git, clone, worktree, force) {
        // Someone removed it already.
        Err(Error::Failed { .. }) if !git.machine.is_dir(worktree)? => {
            git.run(clone, ["worktree", "prune"])?;
        }
        done => done?,
    }
    if merged {
        git.run(clone, ["branch", "-D", "--", branch])?;
    }
    Ok(())
}

/// Forgets what was read of the chat `chat` here.
pub fn forget(project: &Repository, chat: &str) -> Result<(), GitError> {
    project.run(["update-ref", "-d", &ref_of(chat)]).map(drop)
}

/// The repository `folder` is in, with the options git runs with here.
pub fn repository(folder: &std::path::Path, options: &GitOptions) -> Result<Repository, GitError> {
    Repository::discover_with(folder, options.clone())?.ok_or(GitError::InvalidArgument(
        "the project is not a git repository",
    ))
}
