//! The branch a chat works on, and what git does with it: reads it for the bar and the cards,
//! commits, pushes, merges, and says what its removal would lose. Its worktree is a folder here, or
//! one on the machine the chat works on; then its files stay there, and its commits are brought
//! into the project here ([`remote_work`]).
//!
//! Every call but the names is blocking, and goes over the network for a worktree there.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use anyhow::Context as _;
use glint_platform::remote::{Error, Machine};
use glint_project::git::merge::{self, AnywayOutcome, MergeBase, MergeOutcome, Preview};
use glint_project::git::publish::{self, Publish};
use glint_project::git::remote_machine::Git;
use glint_project::git::remote_work::{self, Work, WorkError};
use glint_project::git::worktree::{self as git_worktree, Loss, short_id};
use glint_project::git::{GitOptions, Head, Repository};
use glint_tools::errors::in_git_words;

/// A chat's branch.
#[derive(Clone, Debug)]
pub(super) struct ChatBranch {
    /// The project here the branch is of.
    pub(super) project: PathBuf,
    /// Its name (or short commit, for a detached worktree Glint did not make).
    pub(super) name: String,
    /// Where its merge goes and where it started.
    pub(super) base: MergeBase,
    /// Where it is checked out.
    pub(super) at: At,
}

/// Where a chat's branch is checked out.
#[derive(Clone, Debug)]
pub(super) enum At {
    /// In this folder here.
    Here(PathBuf),
    /// On another machine.
    There(Box<Far>),
}

/// A chat's worktree on another machine.
#[derive(Clone, Debug)]
pub(super) struct Far {
    /// The machine's id in `glint.machines`.
    pub(super) id: String,
    /// How it is reached.
    pub(super) machine: Machine,
    /// The machine's name.
    pub(super) name: String,
    /// The repository there.
    pub(super) clone: String,
    /// The worktree there.
    pub(super) worktree: String,
    /// The chat's record: its work is kept here under this name.
    pub(super) chat: String,
    /// Held while git runs in the worktree there ([`Far::one_at_a_time`]).
    pub(super) one_at_a_time: Arc<Mutex<()>>,
}

/// What git says of a chat's branch now.
pub(super) struct BranchState {
    /// What it changed, and what stands in the way of its merge.
    pub(super) preview: Preview,
    /// Where a pull request would go, and what the remote has.
    pub(super) publish: Option<Publish>,
    /// The commits brought from the other machine, for a worktree there.
    pub(super) work: Option<Work>,
}

/// Why a chat's branch could not be read.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Unread {
    /// Its worktree is not there any more.
    Gone,
    /// The other machine does not answer.
    Away,
    /// git refused, or the other machine did.
    Refused(String),
}

/// What of a branch the remote does not have.
pub(super) struct Unpushed {
    /// How many commits.
    pub(super) commits: u32,
    /// Its last commit.
    pub(super) head: Option<String>,
}

/// The repository of the worktree at `path`.
fn open_worktree(path: &Path, git: &GitOptions) -> anyhow::Result<Repository> {
    Repository::discover_with(path, git.clone())
        .map_err(in_git_words)?
        .context("The worktree is not there any more.")
}

/// `git push -u <remote> <branch>` from the worktree, with git's own credentials, as the Git
/// tool's Publish pushes. A refusal is git's words.
fn push(repo: &Repository, remote: &str, branch: &str) -> anyhow::Result<()> {
    if remote.starts_with('-') || branch.starts_with('-') {
        anyhow::bail!("{remote} {branch} cannot be pushed");
    }
    repo.run(["push", "-q", "-u", remote, branch])
        .map(drop)
        .map_err(in_git_words)
}

/// What the remote has, when git can say it.
fn known(publish: Result<Publish, glint_project::git::GitError>) -> Option<Publish> {
    publish
        .map_err(|error| log::debug!("worktree: the remote: {}", error.words()))
        .ok()
}

impl Far {
    /// The lock of the chat `chat`: whatever window or menu asks git there, one waits for the other,
    /// as both sides keep what was read last under the chat's name.
    pub(super) fn one_at_a_time(chat: &str) -> Arc<Mutex<()>> {
        static LOCKS: Mutex<BTreeMap<String, Weak<Mutex<()>>>> = Mutex::new(BTreeMap::new());
        let mut locks = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(lock) = locks.get(chat).and_then(Weak::upgrade) {
            return lock;
        }
        locks.retain(|_, lock| lock.strong_count() > 0);
        let lock = Arc::default();
        locks.insert(chat.to_owned(), Arc::downgrade(&lock));
        lock
    }

    fn git(&self) -> Git {
        Git::new(self.machine.clone())
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.one_at_a_time
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn bring(&self, project: &Repository, base: &MergeBase) -> Result<Work, WorkError> {
        let _one = self.lock();
        remote_work::bring(&self.git(), &self.worktree, project, &self.chat, base)
    }

    /// `error` as a card or a note says it.
    fn said(&self, error: WorkError) -> anyhow::Error {
        match error {
            WorkError::There(error) => self.refused(error),
            WorkError::Here(error) => in_git_words(error),
            error => error.into(),
        }
    }

    fn refused(&self, error: Error) -> anyhow::Error {
        match error {
            Error::Unreachable(why) => {
                log::info!("agent chat: no answer from the machine: {why}");
                anyhow::anyhow!("{} does not answer", self.name)
            }
            error => error.into(),
        }
    }
}

impl ChatBranch {
    /// The branch its merge goes into, as a person reads it.
    pub(super) fn base_label(&self) -> String {
        match &self.base.branch {
            Some(branch) => branch.clone(),
            None => short_id(&self.base.commit).to_owned(),
        }
    }

    /// Its worktree on another machine, if that is where it is.
    pub(super) fn far(&self) -> Option<&Far> {
        match &self.at {
            At::Here(_) => None,
            At::There(far) => Some(far),
        }
    }

    fn project(&self, git: &GitOptions) -> anyhow::Result<Repository> {
        Repository::discover_with(&self.project, git.clone())
            .map_err(in_git_words)?
            .context("The project is not a git repository.")
    }

    /// What it changed, and what the remote has of it.
    pub(super) fn read(&self, git: &GitOptions) -> Result<BranchState, Unread> {
        let in_words = |error: glint_project::git::GitError| Unread::Refused(error.words());
        if let At::Here(path) = &self.at
            && !path.exists()
        {
            return Err(Unread::Gone);
        }
        let project = self
            .project(git)
            .map_err(|error| Unread::Refused(error.to_string()))?;
        match &self.at {
            At::Here(path) => {
                let repo = Repository::discover_with(path, git.clone())
                    .ok()
                    .flatten()
                    .ok_or(Unread::Gone)?;
                let preview = merge::preview(&project, &repo, &self.base).map_err(in_words)?;
                let publish = publish::publish_state(
                    &repo,
                    &preview.branch,
                    self.base.branch.as_deref(),
                    &self.base.commit,
                );
                Ok(BranchState {
                    preview,
                    publish: known(publish),
                    work: None,
                })
            }
            At::There(far) => {
                let work = far
                    .bring(&project, &self.base)
                    .map_err(|error| match error {
                        WorkError::Gone { .. } => Unread::Gone,
                        WorkError::There(Error::Unreachable(_)) => Unread::Away,
                        error => Unread::Refused(far.said(error).to_string()),
                    })?;
                self.read_in(&project, work)
            }
        }
    }

    /// The same of `work`, which was brought from the other machine before.
    pub(super) fn read_work(&self, git: &GitOptions, work: Work) -> Result<BranchState, Unread> {
        let project = self
            .project(git)
            .map_err(|error| Unread::Refused(error.to_string()))?;
        self.read_in(&project, work)
    }

    fn read_in(&self, project: &Repository, work: Work) -> Result<BranchState, Unread> {
        let branch = work.branch.as_deref().unwrap_or(&self.name);
        let preview = merge::preview_work(project, &work, &self.base, branch)
            .map_err(|error| Unread::Refused(error.words()))?;
        let publish = publish::publish_state_at(
            project,
            branch,
            &work.head,
            self.base.branch.as_deref(),
            &self.base.commit,
        );
        Ok(BranchState {
            preview,
            publish: known(publish),
            work: Some(work),
        })
    }

    /// Commits what is not committed with `message`, as a person would.
    pub(super) fn commit(&self, git: &GitOptions, message: &str) -> anyhow::Result<()> {
        match &self.at {
            At::Here(path) => {
                merge::commit_work(&open_worktree(path, git)?, message).map_err(in_git_words)?;
            }
            At::There(far) => {
                anyhow::ensure!(!message.trim().is_empty(), "the commit message is empty");
                let _one = far.lock();
                remote_work::commit_there(&far.git(), &far.worktree, message)
                    .map_err(|error| far.refused(error))?;
            }
        }
        Ok(())
    }

    /// What of it the remote does not have.
    pub(super) fn unpushed(&self, git: &GitOptions) -> anyhow::Result<Unpushed> {
        let base = self.base.branch.as_deref();
        let since = &self.base.commit;
        let (state, head) = match &self.at {
            At::Here(path) => {
                let repo = open_worktree(path, git)?;
                let head = match repo.head() {
                    Ok(Head::Branch { oid, .. } | Head::Detached { oid }) => Some(oid),
                    _ => None,
                };
                let state = publish::publish_state(&repo, &self.name, base, since);
                (state, head)
            }
            At::There(far) => {
                let project = self.project(git)?;
                let work = far
                    .bring(&project, &self.base)
                    .map_err(|error| far.said(error))?;
                let state =
                    publish::publish_state_at(&project, &self.name, &work.head, base, since);
                (state, Some(work.head))
            }
        };
        Ok(Unpushed {
            commits: state.map_err(in_git_words)?.unpushed,
            head,
        })
    }

    /// Pushes it to `remote`; from another machine to `origin`, the one both have.
    pub(super) fn push(&self, git: &GitOptions, remote: &str) -> anyhow::Result<()> {
        match &self.at {
            At::Here(path) => push(&open_worktree(path, git)?, remote, &self.name),
            At::There(far) => self.push_there(far, &self.project(git)?).map(drop),
        }
    }

    /// Pushes it from the other machine, and reads it here as it was pushed.
    fn push_there(&self, far: &Far, project: &Repository) -> anyhow::Result<Work> {
        let pushed = remote_work::push_there(&far.git(), &far.worktree, &self.name)
            .map_err(|error| far.refused(error))?;
        let work = far
            .bring(project, &self.base)
            .map_err(|error| far.said(error))?;
        remote_work::note_pushed(project, &self.name, &pushed).map_err(|error| far.said(error))?;
        Ok(work)
    }

    /// The subjects of its commits, oldest first, and the template of the repository's pull
    /// requests. `work` is what was read there last.
    pub(super) fn to_propose(
        &self,
        git: &GitOptions,
        work: Option<&Work>,
    ) -> (Vec<String>, Option<PathBuf>) {
        let since = &self.base.commit;
        let subjects = match &self.at {
            At::Here(path) => open_worktree(path, git)
                .ok()
                .and_then(|repo| publish::subjects(&repo, since).ok()),
            At::There(_) => work.and_then(|work| {
                let project = self.project(git).ok()?;
                publish::subjects_to(&project, since, &work.head).ok()
            }),
        };
        let folder = match &self.at {
            At::Here(path) => path,
            At::There(_) => &self.project,
        };
        (subjects.unwrap_or_default(), glint_github::template(folder))
    }

    /// Merges it into `base`, checked out in the project: what is not committed is committed first
    /// with `message`. From another machine its commits are pushed there, as a task's are.
    pub(super) fn merge(
        &self,
        git: &GitOptions,
        base: &str,
        message: &str,
    ) -> anyhow::Result<MergeOutcome> {
        let project = self.project(git)?;
        let far = match &self.at {
            At::Here(path) => {
                let repo = open_worktree(path, git)?;
                return merge::merge(&project, &repo, base, message).map_err(in_git_words);
            }
            At::There(far) => far,
        };
        let before = far
            .bring(&project, &self.base)
            .map_err(|error| far.said(error))?;
        if let Some(obstacle) = before.obstacles.first() {
            anyhow::bail!(obstacle.message());
        }
        if before.uncommitted() {
            self.commit(git, message)?;
        }
        let work = self.push_there(far, &project)?;
        let name = work.branch.as_deref().unwrap_or(&self.name);
        merge::merge_brought(&project, &work, base, name).map_err(in_git_words)
    }

    /// Merges it in spite of conflicts: git leaves them in the project's files.
    pub(super) fn merge_anyway(&self, git: &GitOptions) -> anyhow::Result<AnywayOutcome> {
        let project = self.project(git)?;
        let base = self.base.branch.as_deref();
        match &self.at {
            At::Here(path) => merge::merge_anyway(&project, &open_worktree(path, git)?, base),
            At::There(far) => {
                let work = far
                    .bring(&project, &self.base)
                    .map_err(|error| far.said(error))?;
                merge::merge_anyway_at(&project, &work.head, &self.name, base)
            }
        }
        .map_err(in_git_words)
    }

    /// Gives the machine the branch its merge goes into, as it is here: the agent there merges it.
    /// Returns its last commit.
    pub(super) fn send_base(&self, git: &GitOptions, work: &Work) -> anyhow::Result<String> {
        let project = self.project(git)?;
        let (Some(far), Some(base)) = (self.far(), &self.base.branch) else {
            anyhow::bail!("the chat did not start from a branch");
        };
        let _one = far.lock();
        remote_work::send_base(&far.git(), &far.worktree, &project, base, work)
            .map_err(|error| far.said(error))
    }

    /// What removing its worktree would lose.
    pub(super) fn loss(&self, git: &GitOptions) -> Result<Loss, Unread> {
        let far = match &self.at {
            At::Here(path) => {
                return git_worktree::removal_loss(path, git)
                    .map_err(|error| Unread::Refused(error.to_string()));
            }
            At::There(far) => far,
        };
        let project = self
            .project(git)
            .map_err(|error| Unread::Refused(error.to_string()))?;
        let work = far
            .bring(&project, &self.base)
            .map_err(|error| match error {
                WorkError::Gone { .. } => Unread::Gone,
                WorkError::There(Error::Unreachable(_)) => Unread::Away,
                error => Unread::Refused(far.said(error).to_string()),
            })?;
        work.loss(&project, &self.base)
            .map_err(|error| Unread::Refused(error.words()))
    }

    /// Removes the worktree on the other machine, with the branch when the base has all of it, and
    /// what was brought of it here.
    pub(super) fn remove_there(&self, git: &GitOptions, merged: bool) -> Result<(), Unread> {
        let Some(far) = self.far() else {
            return Err(Unread::Gone);
        };
        let _one = far.lock();
        let Far {
            clone, worktree, ..
        } = far;
        match remote_work::remove_there(&far.git(), clone, worktree, &self.name, merged, true) {
            Ok(()) => {}
            Err(Error::Unreachable(_)) => return Err(Unread::Away),
            Err(error) => return Err(Unread::Refused(error.to_string())),
        }
        self.forget(git);
        Ok(())
    }

    /// Forgets what was brought here of a branch on another machine.
    pub(super) fn forget(&self, git: &GitOptions) {
        let Some(far) = self.far() else {
            return;
        };
        let forgotten = self
            .project(git)
            .and_then(|project| remote_work::forget(&project, &far.chat).map_err(in_git_words));
        if let Err(error) = forgotten {
            log::warn!("agent chat: what was brought of a removed worktree stays: {error}");
        }
    }
}
