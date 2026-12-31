//! The worktrees of done tasks: each goes, with its build folders, when its task moves to Done, and
//! comes back when the task does.
//!
//! - **When.** Every pass of the runner compares the tasks' stages with those of the pass
//!   before ([`WorkCleanupParts::clean_up_done`]). A task seen moving to Done is checked with
//!   `glint_tasks::cleanup::verdict`. What was Done when the project was opened is the backlog:
//!   only "Work: Remove Done Worktrees" removes it.
//! - **What is safe.** The worktree is read right before its cleanup commands and again right
//!   before git removes it. Files that are not committed keep it until the person agrees to lose
//!   those very files; commits stay on the branch.
//! - **Undo and reopening** make the worktree again on the task's branch.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use glint_agent_ui::agent::removal::{self, CleanupFailure};
use glint_agent_ui::agent::worktree::read_worktree;
use glint_agent_ui::agent::{WorktreeInfo, WorktreeOptions};
use glint_editor::io::human_size;
use glint_l10n::{Locale, tr, trn};
use glint_project::git::worktree::{self, Record, WorktreeError};
use glint_project::git::{GitOptions, Repository};
use glint_settings::Settings;
use glint_settings::settings::{GlintSettings, WorkRemoveWorktree};
use glint_tasks::cleanup::{Busy, Kept, RemoveWhen, State, Verdict, folder_size, verdict};
use glint_tasks::{Place, Stage};
use glint_work_ui::gates::MergeProgress;
use glint_work_ui::worktree_note::kept_reason;
use glint_work_ui::{Loses, TaskEntry, WorktreeAction, WorktreeNote};
use gpui_kit::{AppContext as _, AsyncApp, Context, Task, WeakEntity, Window};

use super::work_asks::*;
use glint_base::notifications::Notification;

/// The Undo of a removed worktree's notification; its argument is the Work host and the task.
pub const UNDO_COMMAND: &str = "glint.work.undoRemoveWorktree";
/// The summary's Show Kept; its argument is the Work host.
pub const SHOW_KEPT_COMMAND: &str = "glint.work.showKeptWorktrees";
/// How many kept tasks the summary names; Show Kept lists them all.
const NAMED_KEPT: usize = 3;

/// What the runner keeps of done tasks' worktrees between passes.
#[derive(Default)]
pub(super) struct Cleanups {
    /// Each task's stage at the last pass, by its folder's name: a number may go to another
    /// task, and a task seen first in Done is the backlog's.
    seen: HashMap<String, Stage>,
    /// Tasks whose worktree is still to go, with what was asked: they moved to Done, or the
    /// person asked while something ran in it.
    pending: HashMap<u32, Request>,
    /// Removals under way; `None` for one of the backlog's.
    running: HashMap<u32, Option<Task<()>>>,
    /// What each task's Overview says of its worktree.
    notes: HashMap<u32, WorktreeNote>,
    /// What the person agreed to lose, by task, until the removal ends.
    agreed: HashMap<u32, Loses>,
    /// Tasks Glint merged: git does not always see it (a squash, a branch deleted after).
    merged: HashSet<u32>,
    /// Removed worktrees whose branch is still there.
    removed: HashMap<u32, Gone>,
    /// Worktrees made again whose setup has not run: the task's next chat runs it first.
    unset: HashSet<u32>,
    /// Tasks whose worktree was made again or removed a moment ago, and the read of the tasks
    /// that will say so: until it, the tasks as last read are wrong about them. One that came
    /// back is held from the runner (`taking`) as long.
    back: HashMap<u32, usize>,
    gone: HashMap<u32, usize>,
    /// "Remove Done Worktrees" at work.
    backlog: Option<Task<()>>,
    /// What it kept last, and why.
    kept: Vec<(u32, String)>,
    /// The read of the tasks after which the kept worktrees were last read again.
    refreshed: usize,
    refreshing: Option<Task<()>>,
}

/// A removed worktree that can come back.
#[derive(Clone)]
pub(super) struct Gone {
    branch: String,
    path: PathBuf,
    record: Option<Record>,
    /// The notification with its Undo.
    notice: Option<u64>,
}

/// What a removal was asked to do.
#[derive(Clone, Debug, Default)]
pub(super) struct Request {
    /// The person asked, so `glint.work.removeWorktree` does not matter.
    person: bool,
    /// What they agreed to lose.
    agreed: Option<Loses>,
    /// Remove Anyway: the cleanup commands failed already.
    skip_cleanup: bool,
}

/// How a removal ended.
pub(super) enum Outcome {
    /// The worktree is gone.
    Removed(Box<Removed>),
    /// It stays, with what a removal would lose.
    Kept(Kept, Loses),
    /// Something runs in it.
    Waiting(Busy),
    CleanupFailed(CleanupFailure),
    /// git refused, in its words.
    Failed(String),
    /// The task has no worktree any more, or is not done.
    Nothing,
}

pub(super) struct Removed {
    branch: Option<String>,
    branch_deleted: bool,
    commits: u32,
    freed: Option<u64>,
    path: PathBuf,
    record: Option<Record>,
}

impl Removed {
    /// The branch the task's work is still on.
    fn kept_branch(&self) -> Option<&String> {
        self.branch.as_ref().filter(|_| !self.branch_deleted)
    }
}

/// What the UI thread knows of a done task's worktree as its removal starts.
pub(super) struct Job {
    root: PathBuf,
    path: PathBuf,
    options: WorktreeOptions,
    when: RemoveWhen,
    /// Without what only git and the disk know.
    state: State,
}

/// What git says of a worktree.
struct Found {
    info: WorktreeInfo,
    record: Option<Record>,
    loses: Loses,
}

impl Cleanups {
    /// Another window's runner takes this folder's tasks: what it does meanwhile is no change
    /// seen here.
    pub(super) fn not_ours(&mut self) {
        self.seen.clear();
        self.pending.clear();
        self.notes
            .retain(|_, note| !matches!(note, WorktreeNote::Waiting(_)));
    }

    /// Glint merged `number`. When the task was seen in Done before that, its removal waited
    /// for it.
    pub(super) fn merged(&mut self, number: u32) {
        self.merged.insert(number);
    }

    /// The setting changed while the worktree of `number` waited: it does not go any more.
    fn promise_nothing(&mut self, number: u32) {
        if let Some(WorktreeNote::Waiting(_)) = self.notes.get(&number) {
            self.notes.remove(&number);
        }
    }

    /// Whether the worktree of `number` is being removed.
    pub(super) fn is_removing(&self, number: u32) -> bool {
        self.running.contains_key(&number)
    }

    /// Whether the worktree of `number` was made again and not set up: the chat that asks runs
    /// the setup.
    pub(super) fn take_unset(&mut self, number: u32) -> bool {
        self.unset.remove(&number)
    }
}

/// Whether two paths name one folder.
fn same_folder(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

fn remove_when(settings: &GlintSettings) -> RemoveWhen {
    match settings.work_remove_worktree {
        WorkRemoveWorktree::OnDone => RemoveWhen::OnDone,
        WorkRemoveWorktree::OnMerge => RemoveWhen::OnMerge,
        WorkRemoveWorktree::Never => RemoveWhen::Never,
    }
}

/// The worktree of a task that runs on this computer.
fn worktree_of(entry: &TaskEntry) -> Option<&PathBuf> {
    if matches!(entry.task.live, Place::Machine { .. }) {
        return None;
    }
    let branch = entry.branch.as_ref()?;
    branch.worktree.as_ref().or(branch.switched.as_ref())
}

/// Reads the worktree at `path` of the project at `root`; `None` when it is not there.
fn read(root: &Path, path: &Path, git: &GitOptions) -> Result<Option<Found>, WorktreeError> {
    if !path.exists() {
        return Ok(None);
    }
    // The project may be a folder of its repository: its place in the worktree is the same.
    let inside = Repository::discover_with(root, git.clone())
        .ok()
        .flatten()
        .and_then(|repo| repo.relative_path(root).ok())
        .map(|inside| path.join(inside))
        .filter(|cwd| cwd.is_dir());
    let cwd = inside.unwrap_or_else(|| path.to_path_buf());
    let Some(info) = read_worktree(root, &cwd, git) else {
        return Ok(None);
    };
    let loses = match worktree::removal_loss(&info.path, git) {
        Ok(loss) => Loses {
            loose_commits: if loss.branch.is_none() {
                loss.unmerged_commits
            } else {
                0
            },
            branch: loss.branch,
            files: loss.uncommitted,
            unmerged_commits: loss.unmerged_commits,
            base: loss.base,
        },
        // The verdict says it from `made_by_glint`.
        Err(WorktreeError::NotMadeByGlint) => Loses::default(),
        Err(err) => return Err(err),
    };
    Ok(Some(Found {
        record: worktree::record_of(&info.path, git),
        info,
        loses,
    }))
}

/// `state` with what git says of the worktree. What the person agreed to lose does not keep it;
/// anything that came after they were asked does.
fn with_loses(mut state: State, found: &Found, agreed: Option<&Loses>) -> State {
    let agreed_to_all = agreed.is_some_and(|agreed| {
        found
            .loses
            .files
            .iter()
            .all(|file| agreed.files.contains(file))
            && found.loses.loose_commits <= agreed.loose_commits
    });
    state.made_by_glint = found.info.made_by_glint;
    if !agreed_to_all {
        state.uncommitted = found.loses.files.len();
        state.loose_commits = found.loses.loose_commits;
    }
    state
}

/// Removes the worktree of the done task `number`, or says why it stays. Runs beside the
/// interface; dropping it stops the cleanup commands.
async fn remove_one<W: WorkWindow>(
    this: &WeakEntity<W>,
    work_id: u64,
    number: u32,
    request: Request,
    cx: &mut AsyncApp,
) -> Outcome {
    let person = request.person;
    let on_host = |cx: &mut AsyncApp| {
        this.update(cx, |this, cx| {
            this.with_work(work_id, cx, |this, cx| this.removal_job(number, person, cx))
        })
        .ok()
        .flatten()
        .flatten()
    };
    let Some(job) = on_host(cx) else {
        return Outcome::Nothing;
    };
    let git = job.options.git.clone();
    let (root, path) = (job.root.clone(), job.path.clone());
    let look = {
        let git = git.clone();
        move || read(&root, &path, &git)
    };
    let found = match cx
        .background_spawn({
            let look = look.clone();
            async move { look() }
        })
        .await
    {
        Ok(Some(found)) => found,
        Ok(None) => return Outcome::Nothing,
        Err(err) => return Outcome::Failed(err.to_string()),
    };
    match verdict(
        &with_loses(job.state, &found, request.agreed.as_ref()),
        job.when,
    ) {
        Verdict::Remove => {}
        Verdict::Wait(busy) => return Outcome::Waiting(busy),
        Verdict::Keep(why) => return Outcome::Kept(why, found.loses),
    }
    this.update(cx, |this, cx| {
        this.with_work(work_id, cx, |this, cx| {
            let cleanup = &mut this.work_mut().runner.cleanup;
            cleanup.notes.insert(number, WorktreeNote::Removing);
            this.run_queue(cx);
        })
    })
    .ok();
    if !request.skip_cleanup {
        let ran = cx.update(|cx| removal::run_cleanup(&found.info, &job.options, cx));
        if let Err(failure) = ran.await {
            return Outcome::CleanupFailed(failure);
        }
    }
    let measured = found.info.path.clone();
    let freed = cx
        .background_spawn(async move { folder_size(&measured) })
        .await
        .inspect_err(|err| log::debug!("work: a worktree's size: {err}"))
        .ok();
    // Seconds may have passed: a file saved meanwhile is work too.
    let found = match cx.background_spawn(async move { look() }).await {
        Ok(Some(found)) => found,
        Ok(None) => return Outcome::Nothing,
        Err(err) => return Outcome::Failed(err.to_string()),
    };
    // The task may have been reopened, or a chat started.
    let Some(job) = on_host(cx) else {
        return Outcome::Nothing;
    };
    match verdict(
        &with_loses(job.state, &found, request.agreed.as_ref()),
        job.when,
    ) {
        Verdict::Remove => {}
        Verdict::Wait(busy) => return Outcome::Waiting(busy),
        Verdict::Keep(why) => return Outcome::Kept(why, found.loses),
    }
    let removed = cx.update(|cx| removal::remove_worktree(&found.info, &git, cx));
    match removed.await {
        Ok(removed) => Outcome::Removed(Box::new(Removed {
            branch: removed.branch,
            branch_deleted: removed.branch_deleted,
            commits: found.loses.unmerged_commits,
            freed: freed.filter(|bytes| *bytes > 0),
            path: found.info.path,
            record: found.record,
        })),
        Err(err) => Outcome::Failed(err.to_string()),
    }
}

/// The host and the task that an Undo names.
fn removal_of(argument: Option<&str>) -> Option<(u64, u32)> {
    let (host, number) = argument?.split_once(':')?;
    Some((host.parse().ok()?, number.parse().ok()?))
}

/// What the window asks of Work about the worktrees of done tasks.
pub trait WorkCleanup: WorkWindow {
    // ----- when a task moves to Done, and back -----

    // ----- what the Overview says -----

    // ----- Undo and reopening -----

    /// Whether the Undo of a removed worktree's notification can still bring it back.
    fn can_undo_worktree_removal(&self, argument: Option<&str>) -> bool {
        removal_of(argument).is_some_and(|(host, number)| {
            self.work().id == host && self.work().runner.cleanup.removed.contains_key(&number)
        })
    }

    /// The Undo of a removed worktree's notification.
    fn undo_worktree_removal(&mut self, argument: Option<&str>, cx: &mut Context<Self>) {
        let Some((host, number)) = removal_of(argument) else {
            return;
        };
        self.with_work(host, cx, |this, cx| {
            if let Some(gone) = this.work().runner.cleanup.removed.get(&number).cloned() {
                this.bring_back(number, gone, cx);
            }
        });
    }

    // ----- the backlog -----

    /// Whether Show Kept, about the tasks of `host`, has any to show.
    fn has_kept_worktrees(&self, host: Option<&str>) -> bool {
        host.and_then(|host| host.parse().ok()) == Some(self.work().id)
            && !self.work().runner.cleanup.kept.is_empty()
    }

    /// Show Kept: the tasks the last "Remove Done Worktrees" kept, with why.
    fn show_kept_worktrees(
        &mut self,
        host: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if host.and_then(|host| host.parse().ok()) == Some(self.work().id) {
            self.open_work_picker(super::work_picker::Pick::KeptWorktree, window, cx);
        }
    }

    /// The tasks whose worktree the last "Remove Done Worktrees" kept: number, title, why.
    fn kept_worktrees(&self) -> Vec<(u32, String, String)> {
        self.work()
            .runner
            .cleanup
            .kept
            .iter()
            .filter_map(|(number, why)| {
                let entry = self.work().snapshot.task(*number)?;
                Some((*number, entry.task.title.clone(), why.clone()))
            })
            .collect()
    }

    /// Shows `notes` as the worktrees' of the done tasks, the runner held (glint-shot's scenes).
    fn show_worktree_notes(&mut self, notes: HashMap<u32, WorktreeNote>, cx: &mut Context<Self>) {
        self.pause_runner();
        self.work_mut().snapshot.worktrees = notes;
        self.sync_task(cx);
    }

    /// The notification of the removed worktree of `number`, as given (glint-shot's scenes).
    fn show_worktree_removed(
        &mut self,
        number: u32,
        branch: &str,
        commits: u32,
        freed: u64,
        cx: &mut Context<Self>,
    ) {
        let removed = Removed {
            branch: Some(branch.to_owned()),
            branch_deleted: false,
            commits,
            freed: Some(freed),
            path: PathBuf::new(),
            record: None,
        };
        self.removed(number, removed, true, cx);
    }

    /// The backlog's summary, as given (glint-shot's scenes).
    fn show_worktree_summary(
        &mut self,
        removed: usize,
        freed: u64,
        kept: Vec<(u32, WorktreeNote)>,
        cx: &mut Context<Self>,
    ) {
        let locale = glint_ui::locale(cx);
        let kept: Vec<(u32, String)> = kept
            .into_iter()
            .map(|(number, note)| (number, kept_reason(&note, locale)))
            .collect();
        let said = summary(removed, Some(freed), &kept, self.work().id, locale);
        self.work_mut().runner.cleanup.kept = kept;
        self.notify(said, cx);
    }
}

impl<W: WorkWindow> WorkCleanup for W {}

/// What Work's own files share of the worktrees of done tasks.
pub(super) trait WorkCleanupParts: WorkWindow {
    // ----- when a task moves to Done, and back -----

    /// Looks at what moved since the last pass: a task that came to Done has its worktree
    /// removed, one that left Done gets it back.
    fn clean_up_done(&mut self, tasks: &[TaskEntry], settings: &Settings, cx: &mut Context<Self>) {
        let when = remove_when(&settings.glint);
        self.end_waits_for_reads();
        let cleanup = &mut self.work_mut().runner.cleanup;
        let mut reopened = Vec::new();
        for entry in tasks.iter().filter(|entry| !entry.is_template()) {
            let (number, stage) = (entry.number(), entry.stage());
            match (cleanup.seen.insert(entry.task.name.clone(), stage), stage) {
                (Some(was), Stage::Done) if was != Stage::Done => {
                    cleanup.pending.insert(number, Request::default());
                }
                (Some(Stage::Done), now) if now != Stage::Done => reopened.push(number),
                _ => {}
            }
        }
        cleanup
            .seen
            .retain(|name, _| tasks.iter().any(|entry| entry.task.name == *name));
        for number in reopened {
            self.reopened(number, cx);
        }
        self.drop_old_notes();
        self.read_kept_again(settings, cx);

        for (number, request) in self.work().runner.cleanup.pending.clone() {
            // Its worktree is being made at this moment.
            if self.work().runner.taking.contains_key(&number)
                || self.work().runner.cleanup.is_removing(number)
            {
                continue;
            }
            let Some((entry, path)) = self.done_worktree(number) else {
                self.work_mut().runner.cleanup.pending.remove(&number);
                continue;
            };
            match when {
                _ if request.person => {}
                RemoveWhen::Never => {
                    self.work_mut().runner.cleanup.pending.remove(&number);
                    self.work_mut().runner.cleanup.promise_nothing(number);
                    continue;
                }
                // The branch may still be merged elsewhere while the window is open.
                RemoveWhen::OnMerge if !self.is_merged(entry) => {
                    self.work_mut().runner.cleanup.promise_nothing(number);
                    continue;
                }
                RemoveWhen::OnDone | RemoveWhen::OnMerge => {}
            }
            // Asked of git once; after that only whether what ran in it ended.
            let waits = matches!(
                self.work().runner.cleanup.notes.get(&number),
                Some(WorktreeNote::Waiting(_))
            );
            if waits && let Some(busy) = self.busy_with(number, &path, cx) {
                self.work_mut()
                    .runner
                    .cleanup
                    .notes
                    .insert(number, WorktreeNote::Waiting(busy));
                continue;
            }
            self.work_mut().runner.cleanup.pending.remove(&number);
            self.start_removal(number, request, cx);
        }
    }

    /// The read of the tasks that will show what was just done to a worktree: the one asked
    /// for next, after any that is under way.
    fn next_read(&self) -> usize {
        self.work().reads + 1 + usize::from(self.work().reading.is_some())
    }

    fn end_waits_for_reads(&mut self) {
        let reads = self.work().reads;
        let back: Vec<u32> = self
            .work()
            .runner
            .cleanup
            .back
            .iter()
            .filter(|(number, read)| {
                **read <= reads
                    || self
                        .work()
                        .snapshot
                        .task(**number)
                        .is_some_and(|entry| worktree_of(entry).is_some())
            })
            .map(|(number, _)| *number)
            .collect();
        for number in back {
            self.work_mut().runner.cleanup.back.remove(&number);
            self.work_mut().runner.taking.remove(&number);
        }
        self.work_mut()
            .runner
            .cleanup
            .gone
            .retain(|_, read| *read > reads);
    }

    /// The done task `number` and its worktree here. A number two tasks share names neither.
    fn done_worktree(&self, number: u32) -> Option<(&TaskEntry, PathBuf)> {
        let mut named = self
            .work()
            .snapshot
            .tasks
            .iter()
            .filter(|entry| entry.number() == number);
        let entry = named.next().filter(|_| named.next().is_none())?;
        if entry.stage() != Stage::Done || entry.is_template() {
            return None;
        }
        Some((entry, worktree_of(entry)?.clone()))
    }

    fn is_merged(&self, entry: &TaskEntry) -> bool {
        entry.task.merged || self.work().runner.cleanup.merged.contains(&entry.number())
    }

    /// What runs in the worktree of `number`: a merge of the task, or any chat's work.
    fn busy_with(&self, number: u32, path: &Path, cx: &Context<Self>) -> Option<Busy> {
        if self.work().runner.merges.get(&number) == Some(&MergeProgress::Merging) {
            return Some(Busy::Merge);
        }
        removal::busy_in(path, cx)
    }

    /// What a removal of `number` starts from; `None` when it is not done or has no worktree.
    fn removal_job(&self, number: u32, person: bool, cx: &mut Context<Self>) -> Option<Job> {
        let (entry, path) = self.done_worktree(number)?;
        let settings = self.work_settings(cx);
        let state = State {
            task_inside: matches!(
                &entry.task.live,
                Place::Worktree { path: live, .. } if same_folder(live, &path)
            ),
            shared: self.work().snapshot.tasks.iter().any(|other| {
                other.number() != number
                    && other.stage() != Stage::Done
                    && (worktree_of(other).is_some_and(|theirs| same_folder(theirs, &path))
                        || matches!(
                            &other.task.live,
                            Place::Worktree { path: live, .. } if same_folder(live, &path)
                        ))
            }),
            busy: self.busy_with(number, &path, cx),
            merged: self.is_merged(entry),
            ..State::default()
        };
        let (options, _) =
            glint_tabs::items::tools::worktree_options(self.project().as_ref(), &settings, cx);
        Some(Job {
            root: self.work_root(cx)?,
            path,
            options,
            // The person asked for this one: their setting is about what goes by itself.
            when: if person {
                RemoveWhen::OnDone
            } else {
                remove_when(&settings.glint)
            },
            state,
        })
    }

    fn start_removal(&mut self, number: u32, request: Request, cx: &mut Context<Self>) {
        if self.work().runner.cleanup.is_removing(number) {
            return;
        }
        let work_id = self.work().id;
        let task = cx.spawn(async move |this, cx| {
            let outcome = remove_one(&this, work_id, number, request.clone(), cx).await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    if let Outcome::Waiting(_) = &outcome {
                        let pending = &mut this.work_mut().runner.cleanup.pending;
                        pending.insert(number, request.clone());
                    }
                    this.settle(number, outcome, &request, true, cx);
                })
            })
            .ok();
        });
        self.work_mut()
            .runner
            .cleanup
            .running
            .insert(number, Some(task));
    }

    /// The worktree of `number` is gone: its chats are let go, and the person is told.
    fn removed(&mut self, number: u32, removed: Removed, alone: bool, cx: &mut Context<Self>) {
        self.let_go_of_chats(number, cx);
        let cleanup = &mut self.work_mut().runner.cleanup;
        cleanup.agreed.remove(&number);
        cleanup.merged.remove(&number);
        cleanup.unset.remove(&number);
        let read = self.next_read();
        self.work_mut().runner.cleanup.gone.insert(number, read);
        let kept_branch = removed.branch.clone().filter(|_| !removed.branch_deleted);
        let mut notice = None;
        if alone && let Some(entry) = self.work().snapshot.task(number) {
            let task = format!(
                "{} {}",
                glint_tasks::format_number(number),
                entry.task.title
            );
            let said = removed_card(
                &task,
                &removed,
                number,
                self.work().id,
                glint_ui::locale(cx),
            );
            notice = Some(self.keep_notice(said, cx));
        }
        if let Some(branch) = kept_branch {
            self.work_mut().runner.cleanup.removed.insert(
                number,
                Gone {
                    branch,
                    path: removed.path,
                    record: removed.record,
                    notice,
                },
            );
        }
        self.read_work(cx);
    }

    // ----- what the Overview says -----

    /// A note goes with its worktree: removed by hand, from its chat, or its task reopened.
    fn drop_old_notes(&mut self) {
        let old: Vec<u32> = self
            .work()
            .runner
            .cleanup
            .notes
            .keys()
            .copied()
            .filter(|number| {
                !self.work().runner.cleanup.is_removing(*number)
                    && self.done_worktree(*number).is_none()
            })
            .collect();
        for number in old {
            self.work_mut().runner.cleanup.notes.remove(&number);
            self.work_mut().runner.cleanup.agreed.remove(&number);
        }
    }

    /// After each read of the tasks, counts again what keeps the worktrees that stayed: the
    /// person may have committed it.
    fn read_kept_again(&mut self, settings: &Settings, cx: &mut Context<Self>) {
        let reads = self.work().reads;
        if self.work().runner.cleanup.refreshed == reads {
            return;
        }
        self.work_mut().runner.cleanup.refreshed = reads;
        let kept: Vec<(u32, PathBuf)> = self
            .work()
            .runner
            .cleanup
            .notes
            .iter()
            .filter(|(_, note)| {
                matches!(
                    note,
                    WorktreeNote::Kept(Kept::Uncommitted(_) | Kept::LooseCommits(_))
                )
            })
            .filter_map(|(number, _)| Some((*number, self.done_worktree(*number)?.1)))
            .collect();
        let Some(root) = self.work_root(cx).filter(|_| !kept.is_empty()) else {
            return;
        };
        let (options, _) =
            glint_tabs::items::tools::worktree_options(self.project().as_ref(), settings, cx);
        let counted = cx.background_spawn(async move {
            kept.into_iter()
                .filter_map(|(number, path)| {
                    let found = read(&root, &path, &options.git).ok()??;
                    Some((number, found.loses))
                })
                .collect::<Vec<_>>()
        });
        let work_id = self.work().id;
        self.work_mut().runner.cleanup.refreshing = Some(cx.spawn(async move |this, cx| {
            let counted = counted.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    let notes = &mut this.work_mut().runner.cleanup.notes;
                    let mut changed = false;
                    for (number, loses) in counted {
                        // Asked about, removed or reopened meanwhile: that note is newer.
                        let Some(WorktreeNote::Kept(why)) = notes.get(&number) else {
                            continue;
                        };
                        let now = kept_by(&loses);
                        if now != Some(*why) {
                            changed = true;
                            match now {
                                Some(why) => notes.insert(number, WorktreeNote::Kept(why)),
                                None => notes.insert(number, WorktreeNote::OnDisk),
                            };
                        }
                    }
                    if changed {
                        this.run_queue(cx);
                    }
                })
            })
            .ok();
        }));
    }

    /// A button of the Overview's line or card.
    fn worktree_action(&mut self, number: u32, action: WorktreeAction, cx: &mut Context<Self>) {
        let cleanup = &mut self.work_mut().runner.cleanup;
        let person = Request {
            person: true,
            ..Request::default()
        };
        match action {
            WorktreeAction::Remove => self.start_removal(number, person, cx),
            WorktreeAction::Confirm => {
                if let Some(WorktreeNote::Asking(loses)) = cleanup.notes.get(&number).cloned() {
                    let request = Request {
                        agreed: Some(loses),
                        ..person
                    };
                    self.start_removal(number, request, cx);
                }
            }
            WorktreeAction::Cancel => {
                if let Some(WorktreeNote::Asking(loses)) = cleanup.notes.get(&number) {
                    let note = kept_by(loses).map_or(WorktreeNote::OnDisk, WorktreeNote::Kept);
                    cleanup.notes.insert(number, note);
                }
            }
            WorktreeAction::RemoveAnyway => {
                let request = Request {
                    agreed: cleanup.agreed.get(&number).cloned(),
                    skip_cleanup: true,
                    ..person
                };
                self.start_removal(number, request, cx);
            }
            WorktreeAction::Keep => {
                cleanup.notes.remove(&number);
                cleanup.agreed.remove(&number);
            }
        }
        self.run_queue(cx);
    }

    // ----- Undo and reopening -----

    /// The task left Done: nothing of its removal goes on, and a removed worktree comes back.
    fn reopened(&mut self, number: u32, cx: &mut Context<Self>) {
        let cleanup = &mut self.work_mut().runner.cleanup;
        cleanup.pending.remove(&number);
        if cleanup.is_removing(number) {
            // It ends before git runs, or the worktree comes back once it is gone.
            return;
        }
        cleanup.notes.remove(&number);
        cleanup.agreed.remove(&number);
        cleanup.merged.remove(&number);
        let gone = cleanup.removed.get(&number).cloned();
        let Some(entry) = self.work().snapshot.task(number) else {
            return;
        };
        if matches!(entry.task.live, Place::Machine { .. }) {
            return;
        }
        // A worktree removed a moment ago may still be in the tasks as last read.
        if gone.is_none() && worktree_of(entry).is_some() {
            return;
        }
        let gone = gone.or_else(|| {
            Some(Gone {
                branch: entry.task.file.fields.branch.clone()?,
                path: PathBuf::new(),
                record: None,
                notice: None,
            })
        });
        if let Some(gone) = gone {
            self.bring_back(number, gone, cx);
        }
    }

    /// Makes the worktree of `number` again on its branch. The runner starts no agent for the
    /// task meanwhile. With the branch gone there is nothing to bring back: the runner takes the
    /// task as a new one.
    fn bring_back(&mut self, number: u32, gone: Gone, cx: &mut Context<Self>) {
        if self.work().runner.taking.contains_key(&number) {
            return;
        }
        let (Some(root), Some(entry)) = (self.work_root(cx), self.work().snapshot.task(number))
        else {
            return;
        };
        let settings = self.work_settings(cx);
        let (options, _) =
            glint_tabs::items::tools::worktree_options(self.project().as_ref(), &settings, cx);
        // The folder it had; a task whose worktree went earlier has only its own name.
        let name = gone.path.file_name().map_or_else(
            || entry.task.name.clone(),
            |name| name.to_string_lossy().into_owned(),
        );
        let was = gone.path.clone();
        let made = cx.background_spawn(async move {
            if !worktree::has_branch(&root, &gone.branch, &options.git) {
                return Ok(None);
            }
            let created = worktree::create_on_branch(
                &root,
                &gone.branch,
                &name,
                gone.record,
                &options.settings,
                &options.git,
            )?;
            Ok::<_, WorktreeError>(read_worktree(&root, &created.cwd, &options.git))
        });
        let work_id = self.work().id;
        let task = cx.spawn(async move |this, cx| {
            let made = made.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    match made {
                        Ok(made) => {
                            if made.is_some() {
                                let read = this.next_read();
                                this.work_mut().runner.cleanup.back.insert(number, read);
                            } else {
                                this.work_mut().runner.taking.remove(&number);
                            }
                            let gone = this.work_mut().runner.cleanup.removed.remove(&number);
                            if let Some(notice) = gone.and_then(|gone| gone.notice) {
                                this.take_back_notice(notice, cx);
                            }
                            if let Some(info) = made
                                && !removal::worktree_is_back(&[was], &info, cx)
                            {
                                // No chat of it is open: the task's next one sets it up.
                                this.work_mut().runner.cleanup.unset.insert(number);
                            }
                        }
                        Err(why) => {
                            this.work_mut().runner.taking.remove(&number);
                            let locale = glint_ui::locale(cx);
                            this.notify(
                                Notification::error(tr!(
                                    locale,
                                    "Could not bring back the worktree of task {number}",
                                    number = glint_tasks::format_number(number)
                                ))
                                .message(why.to_string()),
                                cx,
                            );
                        }
                    }
                    this.read_work(cx);
                    this.run_queue(cx);
                })
            })
            .ok();
        });
        self.work_mut().runner.taking.insert(number, task);
    }

    // ----- the backlog -----

    /// "Work: Remove Done Worktrees": every done task's worktree that nothing keeps, one at a
    /// time, then what went and what stayed.
    fn remove_done_worktrees(&mut self, cx: &mut Context<Self>) {
        let locale = glint_ui::locale(cx);
        if !self.work().read_once {
            self.notify(
                Notification::info(tr!(
                    locale,
                    "Reading the project's tasks. Run the command again in a moment."
                )),
                cx,
            );
            return;
        }
        if self.work().runner.cleanup.backlog.is_some() {
            return;
        }
        let numbers: Vec<u32> = self
            .work()
            .snapshot
            .tasks
            .iter()
            .map(TaskEntry::number)
            .filter(|number| {
                self.done_worktree(*number).is_some()
                    && !self.work().runner.cleanup.is_removing(*number)
            })
            .collect();
        if numbers.is_empty() {
            self.notify(
                Notification::info(tr!(locale, "No done task has a worktree.")),
                cx,
            );
            return;
        }
        let progress = self.keep_notice(
            Notification::info(trn!(
                locale,
                numbers.len(),
                "Removing {n} worktree…",
                "Removing {n} worktrees…"
            )),
            cx,
        );
        // What a task's own move to Done still waits for is waited for after this as well.
        let mut waits = HashMap::new();
        for number in &numbers {
            let cleanup = &mut self.work_mut().runner.cleanup;
            if let Some(request) = cleanup.pending.remove(number) {
                waits.insert(*number, request);
            }
            cleanup.running.insert(*number, None);
        }
        let work_id = self.work().id;
        let task = cx.spawn(async move |this, cx| {
            let mut removed = 0;
            let mut freed: Option<u64> = None;
            let mut kept = Vec::new();
            for number in numbers {
                let request = Request {
                    person: true,
                    ..Request::default()
                };
                let outcome = remove_one(&this, work_id, number, request.clone(), cx).await;
                if let Outcome::Removed(gone) = &outcome {
                    removed += 1;
                    if let Some(bytes) = gone.freed {
                        freed = Some(freed.unwrap_or(0).saturating_add(bytes));
                    }
                }
                this.update(cx, |this, cx| {
                    this.with_work(work_id, cx, |this, cx| {
                        if let Some(note) = this.settle(number, outcome, &request, false, cx) {
                            kept.push((number, kept_reason(&note, locale)));
                            if let (WorktreeNote::Waiting(_), Some(request)) =
                                (&note, waits.remove(&number))
                            {
                                let cleanup = &mut this.work_mut().runner.cleanup;
                                cleanup.pending.insert(number, request);
                                cleanup.notes.insert(number, note);
                                this.run_queue(cx);
                            }
                        }
                    })
                })
                .ok();
            }
            this.update(cx, |this, cx| {
                this.take_back_notice(progress, cx);
                this.with_work(work_id, cx, |this, cx| {
                    let host = this.work().id;
                    let cleanup = &mut this.work_mut().runner.cleanup;
                    cleanup.backlog = None;
                    cleanup.kept = kept.clone();
                    this.notify(summary(removed, freed, &kept, host, locale), cx);
                });
            })
            .ok();
        });
        self.work_mut().runner.cleanup.backlog = Some(task);
    }

    /// Takes in how the removal of `number` ended; `alone`: it is not one of the backlog's, so
    /// it has a notification of its own. Returns what the task's Overview says now.
    fn settle(
        &mut self,
        number: u32,
        outcome: Outcome,
        request: &Request,
        alone: bool,
        cx: &mut Context<Self>,
    ) -> Option<WorktreeNote> {
        let cleanup = &mut self.work_mut().runner.cleanup;
        // The task that runs this is the one removed here: it has nothing left to await.
        cleanup.running.remove(&number);
        let note = match outcome {
            Outcome::Removed(removed) => {
                self.removed(number, *removed, alone, cx);
                None
            }
            Outcome::Nothing | Outcome::Kept(Kept::Setting, _) => None,
            Outcome::Kept(Kept::Uncommitted(_) | Kept::LooseCommits(_), loses)
                if request.person && alone =>
            {
                Some(WorktreeNote::Asking(loses))
            }
            Outcome::Kept(why, _) => Some(WorktreeNote::Kept(why)),
            Outcome::Waiting(busy) => Some(WorktreeNote::Waiting(busy)),
            Outcome::Failed(why) => Some(WorktreeNote::Failed(why)),
            Outcome::CleanupFailed(CleanupFailure { why, lines }) => {
                // Remove Anyway goes on with what was agreed to before the commands ran.
                if let Some(agreed) = &request.agreed {
                    self.work_mut()
                        .runner
                        .cleanup
                        .agreed
                        .insert(number, agreed.clone());
                }
                Some(WorktreeNote::CleanupFailed { why, lines })
            }
        };
        let notes = &mut self.work_mut().runner.cleanup.notes;
        match &note {
            // The backlog does not come back for it: "goes when the agent stops" would be false.
            Some(WorktreeNote::Waiting(_)) if !alone => notes.remove(&number),
            Some(note) => notes.insert(number, note.clone()),
            None => notes.remove(&number),
        };
        // Reopened while its worktree was going: it comes back.
        if self
            .work()
            .snapshot
            .task(number)
            .is_some_and(|entry| entry.stage() != Stage::Done)
        {
            self.reopened(number, cx);
        }
        self.run_queue(cx);
        note
    }

    /// Where each done task's worktree stands, for the snapshot.
    fn worktree_notes(
        &self,
        tasks: &[TaskEntry],
        settings: &GlintSettings,
    ) -> HashMap<u32, WorktreeNote> {
        let cleanup = &self.work().runner.cleanup;
        let mut notes = cleanup.notes.clone();
        // With the other two values a worktree that stays is what the person chose.
        if remove_when(settings) == RemoveWhen::OnDone {
            for entry in tasks {
                let number = entry.number();
                if !notes.contains_key(&number)
                    && !cleanup.pending.contains_key(&number)
                    && !cleanup.gone.contains_key(&number)
                    && !cleanup.is_removing(number)
                    && self.done_worktree(number).is_some()
                {
                    notes.insert(number, WorktreeNote::OnDisk);
                }
            }
        }
        notes
    }
}

impl<W: WorkWindow> WorkCleanupParts for W {}

/// Names the task and the size freed, and says what became of its branch; Undo while the branch
/// is there.
fn removed_card(
    task: &str,
    removed: &Removed,
    number: u32,
    host: u64,
    locale: Locale,
) -> Notification {
    let said = Notification::success(match removed.freed {
        Some(bytes) => tr!(
            locale,
            "Removed the worktree of {task} · {size} freed.",
            task = task,
            size = human_size(bytes)
        ),
        None => tr!(locale, "Removed the worktree of {task}.", task = task),
    });
    let Some(branch) = &removed.branch else {
        return said;
    };
    let said = said.message(if removed.branch_deleted {
        tr!(
            locale,
            "Its branch {branch} is merged and deleted.",
            branch = branch
        )
    } else if removed.commits > 0 {
        trn!(
            locale,
            removed.commits,
            "The branch {branch} keeps its {n} commit.",
            "The branch {branch} keeps its {n} commits.",
            branch = branch
        )
    } else {
        tr!(locale, "The branch {branch} stays.", branch = branch)
    });
    if removed.kept_branch().is_none() {
        return said;
    }
    said.action_with(
        tr!(locale, "Undo"),
        UNDO_COMMAND,
        format!("{host}:{number}"),
    )
}

/// What keeps a worktree that would lose `loses`.
fn kept_by(loses: &Loses) -> Option<Kept> {
    if !loses.files.is_empty() {
        Some(Kept::Uncommitted(loses.files.len()))
    } else if loses.loose_commits > 0 {
        Some(Kept::LooseCommits(loses.loose_commits))
    } else {
        None
    }
}

/// "Removed 6 worktrees · 23.1 GB freed." and how many stayed, the first few with why.
fn summary(
    removed: usize,
    freed: Option<u64>,
    kept: &[(u32, String)],
    host: u64,
    locale: Locale,
) -> Notification {
    if removed == 0 && kept.is_empty() {
        return Notification::info(tr!(locale, "No done task has a worktree."));
    }
    let named = {
        let mut named: Vec<String> = kept
            .iter()
            .take(NAMED_KEPT)
            .map(|(number, why)| {
                tr!(
                    locale,
                    "{task} has {why}",
                    task = glint_tasks::format_number(*number),
                    why = why
                )
            })
            .collect();
        let more = kept.len().saturating_sub(NAMED_KEPT);
        if more > 0 {
            named.push(trn!(locale, more, "{n} more", "{n} more"));
        }
        format!("{}.", named.join("; "))
    };
    let said = match (removed, freed) {
        (0, _) => {
            return Notification::info(trn!(
                locale,
                kept.len(),
                "No worktree removed, {n} kept.",
                "No worktree removed, {n} kept."
            ))
            .message(named)
            .action_with(
                tr!(locale, "Show Kept"),
                SHOW_KEPT_COMMAND,
                host.to_string(),
            );
        }
        (removed, Some(bytes)) => trn!(
            locale,
            removed,
            "Removed {n} worktree · {size} freed.",
            "Removed {n} worktrees · {size} freed.",
            size = human_size(bytes)
        ),
        (removed, None) => trn!(
            locale,
            removed,
            "Removed {n} worktree.",
            "Removed {n} worktrees."
        ),
    };
    let said = Notification::success(said);
    if kept.is_empty() {
        return said;
    }
    said.message(tr!(
        locale,
        "Kept {n}: {tasks}",
        n = kept.len(),
        tasks = named
    ))
    .action_with(
        tr!(locale, "Show Kept"),
        SHOW_KEPT_COMMAND,
        host.to_string(),
    )
}
