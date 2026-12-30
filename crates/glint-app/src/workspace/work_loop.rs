//! A task that works in rounds until its check passes: the rounds as the project window runs them.
//! The record, its rules and the run of the check are [`glint_tasks::rounds`]'s; what it all says
//! is [`glint_work_ui::rounds`]'s.
//!
//! - **Taking.** The queue takes a looped task as any other, and once the task has its worktree,
//!   [`Workspace::loop_taken`] goes on instead of a chat: the worktree's setup, the check before
//!   the first round, then the round. The slot stays the task's until the loop ends or stops.
//! - **A round** is a chat of its own in that worktree. When its turn has ended
//!   ([`glint_agent_ui::agent::switch::LastTurn`]) the work must be committed, the check runs,
//!   and what `glint_tasks::loop_file::end_round` answers is done: the next round, or the end.
//! - **One step at a time.** What a loop does now is its [`Phase`], and each step off the UI
//!   thread is the one task of its [`Live`]: dropping that ends the step, and the check with
//!   everything it started. Every pass of the runner looks at each loop once
//!   ([`Workspace::loops_pass`]), so a stop, a moved task and a message of the person's are
//!   seen in one place.
//! - **Whose loop.** A loop goes on by itself only in the run of Glint in which the person
//!   started or continued it ([`own`]), with the check they saw then. After a restart it is
//!   paused.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use glint_agent::thread::EntryKind;
use glint_agent::{EntryId, PermissionMode};
use glint_agent_ui::agent::AgentView;
use glint_agent_ui::agent::switch::LastTurn;
use glint_project::git::{GitOptions, Repository};
use glint_settings::settings::{GlintSettings, LOCAL_MACHINE};
use glint_tasks::fix::{Failure, Step};
use glint_tasks::loop_check::{self, CheckEnd};
use glint_tasks::loop_file::{self, Left};
use glint_tasks::rounds::{Loop, Next, State as LoopState, Why};
use glint_tasks::shell::Stopper;
use glint_tasks::{Change, Role, Stage};
use glint_work_ui::rounds::{can_loop, decides, loop_of, why_text};
use glint_work_ui::{LoopNote, LoopSetup, TaskEntry};
use gpui_kit::{App, AppContext as _, Context, Entity, Task, WeakEntity, Window};

use super::Workspace;
use super::work_machines::ChatAt;
use super::work_runner::{ChatStart, RunChat, role_agent};
use crate::loops;
use glint_base::notifications::Notification;
use glint_tabs::items::tools::AgentItem;

/// When a turn that failed is tried again.
const TRIES: [Duration; 3] = [
    Duration::from_secs(60),
    Duration::from_secs(5 * 60),
    Duration::from_secs(15 * 60),
];

/// What a round's chat is told once when its turn left work uncommitted.
pub const COMMIT_ASK: &str = "Your work is not committed, so a check that passes would not count. Commit what belongs to the task now, then stop.";

// ----- what a window's runner keeps -----

/// The loops of a folder's runner.
#[derive(Default)]
pub(super) struct Rounds {
    live: HashMap<u32, Live>,
    /// The chat of each task's latest round: its tab closes when the next begins.
    last: HashMap<u32, LastRound>,
    /// Check Now, by task.
    now: HashMap<u32, CheckingNow>,
    ids: u64,
    /// The window's end is watched, so the computer is let go to sleep then.
    watched: bool,
}

/// A run of Check Now: dropping it ends the check.
struct CheckingNow {
    _work: Rc<loops::Work>,
    _task: Task<()>,
}

struct LastRound {
    view: WeakEntity<AgentView>,
    /// What Glint wrote in it: anything else is the person's.
    sent: Vec<String>,
}

/// A loop that goes in this window.
struct Live {
    /// Which one, for a step that comes back after the loop stopped and went on.
    id: u64,
    /// The task's folder.
    dir: PathBuf,
    /// The check the person gave.
    check: String,
    cwd: PathBuf,
    branch: String,
    phase: Phase,
    /// The round's chat, once it works.
    chat: Option<WeakEntity<AgentView>>,
    /// The commit the round began at.
    head: Option<String>,
    /// The round was asked to commit what it left.
    asked: bool,
    /// How many times in a row the round's turn failed.
    failures: usize,
    /// The turn a limit stopped, and since when it waits for the reset.
    limit: Option<(EntryId, Instant)>,
    /// Since when the round waits for another try.
    retry: Option<Instant>,
    work: Rc<loops::Work>,
    step: Option<Task<()>>,
}

/// What a loop does now.
#[derive(Clone, Debug, PartialEq)]
enum Phase {
    /// The worktree's setup, and what stands between two rounds.
    Preparing,
    /// The round's chat works, or waits for the person or a reset.
    Round,
    /// The turn has ended: what it left is looked at.
    Looking,
    /// The check runs.
    Checking,
    /// How the check ended is being written.
    Writing,
    /// The turn failed, and why: it is tried again then.
    Retrying(SystemTime, String),
    /// It ended or stopped. It is kept until that is read back: before this read of the tasks
    /// the board still says that the loop goes.
    Ended(usize, LoopNote),
}

impl Rounds {
    /// Whether the loop of `number` goes, and so holds its slot.
    pub(super) fn goes(&self, number: u32) -> bool {
        self.live
            .get(&number)
            .is_some_and(|live| !matches!(live.phase, Phase::Ended(..)))
    }

    /// Whether the loop of `number` ended a moment ago, which the tasks do not say yet.
    pub(super) fn ending(&self, number: u32) -> bool {
        self.live
            .get(&number)
            .is_some_and(|live| matches!(live.phase, Phase::Ended(..)))
    }

    /// Another runner takes the folder's tasks, or the task is gone.
    pub(super) fn clear(&mut self) {
        self.live.clear();
        self.now.clear();
    }

    /// Forgets a task that went away.
    pub(super) fn forget(&mut self, number: u32) {
        self.live.remove(&number);
        self.last.remove(&number);
        self.now.remove(&number);
    }
}

/// What the check is run with.
struct CheckRun {
    check: String,
    cwd: PathBuf,
    dir: PathBuf,
    env: std::collections::BTreeMap<String, Option<String>>,
    timeout: Duration,
}

impl CheckRun {
    /// Runs it; blocking.
    fn run(mut self, stopper: &Stopper) -> CheckEnd {
        // The check is the person's: it gets the login shell's PATH, as their terminal does,
        // unless the terminal's settings give one.
        self.env
            .entry("PATH".to_owned())
            .or_insert_with(|| Some(glint_lint::login_path().to_string_lossy().into_owned()));
        loop_check::run_check(
            &self.check,
            &self.cwd,
            &self.dir,
            &self.env,
            self.timeout,
            stopper,
        )
    }
}

fn git(cwd: &Path, options: &GitOptions, args: &[&str]) -> Option<String> {
    let run = || -> anyhow::Result<String> {
        let repo = Repository::discover_with(cwd, options.clone())?
            .ok_or_else(|| anyhow::anyhow!("not a repository"))?;
        Ok(String::from_utf8_lossy(&repo.run(args)?).trim().to_owned())
    };
    run()
        .map_err(|error| log::warn!("a loop could not read {}: {error}", cwd.display()))
        .ok()
}

/// Whether work is uncommitted in `cwd`. What git cannot tell counts as uncommitted: a check
/// is never taken for a pass over work nobody saw.
fn is_dirty(cwd: &Path, options: &GitOptions) -> bool {
    git(cwd, options, &["status", "--porcelain"]).is_none_or(|status| !status.is_empty())
}

/// What a round left since `head`.
fn left_since(cwd: &Path, head: Option<&str>, options: &GitOptions) -> Left {
    let commits = head
        .and_then(|head| {
            let range = format!("{head}..HEAD");
            git(cwd, options, &["rev-list", "--count", &range])
        })
        .and_then(|count| count.parse().ok())
        .unwrap_or(0);
    Left {
        commits,
        dirty: is_dirty(cwd, options),
    }
}

/// The loop as the file has it now.
fn read_loop(dir: &Path) -> Option<Loop> {
    let document = glint_tasks::json::read(dir)
        .map_err(|error| log::warn!("{error}"))
        .ok()?;
    Loop::of(&document)?.ok()
}

/// A worktree's setup commands and where they run.
struct Setup {
    commands: Option<glint_settings::settings::worktree_setup::WorktreeCommands>,
    cwd: PathBuf,
    project: PathBuf,
    locale: glint_l10n::Locale,
}

impl Setup {
    /// Runs them; blocking. The rule of a chat's worktree holds: commands the project's own files
    /// name run only in a trusted folder.
    fn run(self, stopper: &Stopper) -> Result<(), Box<Failure>> {
        use glint_agent::worktree_setup::{SetupEnd, SetupEvent, SetupJob, SetupRun};
        use std::sync::mpsc::RecvTimeoutError;
        let folder = self.cwd.display().to_string();
        let failed = |command: &str, output: &str, code: Option<i32>| {
            Box::new(Failure::new(
                Step::Setup,
                LOCAL_MACHINE,
                &*folder,
                command,
                output,
                code,
            ))
        };
        let setup = glint_settings::settings::worktree_setup::find_setup(
            self.commands.as_ref(),
            &self.cwd,
            &self.project,
            glint_platform::Platform::native(),
            self.locale,
        )
        .map_err(|error| failed("", &error.message, None))?;
        let Some(setup) = setup.filter(|_| glint_agent::acp::starts_in(&self.project)) else {
            return Ok(());
        };
        let commands = setup.commands.clone();
        let command = |index: usize| commands.get(index).cloned().unwrap_or_default();
        let run = SetupRun::start(SetupJob::new(
            setup.commands,
            self.cwd.clone(),
            self.project,
            self.cwd,
        ));
        let mut output: Vec<String> = Vec::new();
        loop {
            match run.events().recv_timeout(Duration::from_millis(50)) {
                Ok(SetupEvent::Started(_)) => output.clear(),
                Ok(SetupEvent::Output(lines)) => output.extend(lines),
                Ok(SetupEvent::Ended(end)) => {
                    return match end {
                        SetupEnd::Done | SetupEnd::Stopped { .. } => Ok(()),
                        SetupEnd::Failed { index, code } => {
                            Err(failed(&command(index), &output.join("\n"), code))
                        }
                        SetupEnd::CouldNotStart { index, error } => {
                            Err(failed(&command(index), &error.to_string(), None))
                        }
                    };
                }
                Err(RecvTimeoutError::Timeout) => {
                    if stopper.is_stopped() {
                        run.stop();
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        }
    }
}

/// What a round is opened with, read off the UI thread.
struct Opening {
    run: Loop,
    output: String,
    head: Option<String>,
}

impl Workspace {
    // ----- what the person does -----

    /// The loop of task `number`, when it can be read and is not turned off.
    pub(super) fn loop_on(&self, number: u32) -> Option<Loop> {
        loop_of(self.work.snapshot.task(number)?)?
            .ok()
            .filter(Loop::is_on)
    }

    /// The person started or continued task `number`: a loop it has goes on by itself from
    /// here. Its check stays the one they gave: another one in the file stops the loop, and is
    /// theirs only once they continue after the card has shown it, or when this run of Glint
    /// knows of none. An approval and Send Back make no loop theirs: they show no check.
    pub(super) fn own_loop(&mut self, number: u32, cx: &mut Context<Self>) {
        let Some(l) = self.loop_on(number) else {
            return;
        };
        if let Some(dir) = self
            .work
            .snapshot
            .task(number)
            .and_then(|t| t.folder.clone())
        {
            let other = loops::owned(&dir, cx).is_some_and(|check| check != l.check);
            if !other || l.why == Some(Why::CheckChanged) {
                loops::own(&dir, &l.check, cx);
            }
        }
        self.let_go_of_ending(number, cx);
    }

    /// The person wants more of task `number`: what its last round has left does not hold it.
    pub(super) fn let_go_of_ending(&mut self, number: u32, cx: &mut Context<Self>) {
        if self.work.runner.loops.ending(number) {
            self.drop_loop(number, false, cx);
        }
    }

    /// Whether loops may run commands here: the folder of the tasks is trusted.
    fn loops_trusted(&self, cx: &App) -> bool {
        let host = match &self.work.root {
            None => Some(self.host().clone()),
            Some(root) => self.guest_host(root),
        };
        match (host, &self.work.root) {
            (Some(host), _) => host.read(cx).folder_trusted(),
            // The guest folder is closed: its host has gone, its tasks may still work.
            (None, Some(root)) => glint_base::persistence::is_trusted(root),
            (None, None) => false,
        }
    }

    /// Start Loop (Loop After Approval, Continue with another check): writes the loop, and
    /// the queue takes the task. `rounds` 0 is no limit.
    pub fn start_loop(&mut self, number: u32, check: String, rounds: u32, cx: &mut Context<Self>) {
        let Some(entry) = self.work.snapshot.task(number) else {
            return;
        };
        let Some(dir) = entry
            .folder
            .clone()
            .filter(|_| can_loop(entry) && entry.writable() && self.loops_trusted(cx))
        else {
            return;
        };
        let check = check.trim().to_owned();
        loops::own(&dir, &check, cx);
        self.work.runner.fixes.ran_again(number);
        self.work.runner.let_go_of_failure(number);
        self.drop_loop(number, false, cx);
        self.write_loop(
            number,
            Vec::new(),
            move |dir| loop_file::start(dir, &check, rounds),
            cx,
        );
    }

    /// The panel's Rounds field: the most rounds of a loop that has some.
    pub fn set_loop_rounds(&mut self, number: u32, rounds: u32, cx: &mut Context<Self>) {
        self.write_loop(
            number,
            Vec::new(),
            move |dir| loop_file::set_rounds(dir, rounds),
            cx,
        );
    }

    /// Turn Off: the loop ends, its rounds stay, and the task goes on as an ordinary one.
    pub fn turn_loop_off(&mut self, number: u32, cx: &mut Context<Self>) {
        if self.loop_on(number).is_none() {
            self.notify_no_loop(cx);
            return;
        }
        self.work.runner.loops.now.remove(&number);
        self.end_loop(number, usize::MAX, LoopNote::Stopped, cx);
        self.write_loop(number, Vec::new(), loop_file::turn_off, cx);
    }

    /// Stop Task on a loop: its check ends now, and nothing begins before the stop is read.
    pub(super) fn stop_loop(&mut self, number: u32, cx: &mut Context<Self>) {
        self.end_loop(number, usize::MAX, LoopNote::Stopped, cx);
    }

    /// Stop Task while Check Now runs: ends that check. `true`: there was one, and the loop
    /// itself stood, so there is nothing else to stop.
    pub(super) fn stop_check_now(&mut self, number: u32, cx: &mut Context<Self>) -> bool {
        if self.work.runner.loops.now.remove(&number).is_none() {
            return false;
        }
        self.loops_changed(cx);
        !self
            .work
            .snapshot
            .task(number)
            .is_some_and(|entry| self.loop_goes(entry, cx))
    }

    fn notify_no_loop(&mut self, cx: &mut Context<Self>) {
        self.notify(
            Notification::info(glint_l10n::tr!(
                glint_ui::locale(cx),
                "The task has no loop."
            )),
            cx,
        );
    }

    /// Send Back by the person: what they wrote goes to the next round, not to a chat of a
    /// round that is over. `false`: the task has no loop.
    pub(super) fn send_back_to_loop(
        &mut self,
        number: u32,
        words: &str,
        changes: Vec<Change>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.loop_on(number).is_none() {
            return false;
        }
        self.let_go_of_ending(number, cx);
        let words = words.to_owned();
        self.write_loop(number, changes, move |dir| loop_file::say(dir, &words), cx);
        true
    }

    /// Writes into the loop of `number`, then `changes` into its task, off the UI thread, and
    /// reads the tasks again.
    fn write_loop(
        &mut self,
        number: u32,
        changes: Vec<Change>,
        edit: impl FnOnce(&Path) -> glint_tasks::Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(dir) = self
            .work
            .snapshot
            .task(number)
            .and_then(|t| t.folder.clone())
        else {
            return;
        };
        let written = cx.background_spawn(async move {
            edit(&dir)?;
            for change in &changes {
                glint_tasks::json::change(&dir, change)?;
            }
            Ok::<_, glint_tasks::Error>(())
        });
        let work_id = self.work.id;
        cx.spawn(async move |this, cx| {
            let written = written.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    if let Err(error) = written {
                        this.notify(
                            Notification::error(glint_l10n::tr!(
                                glint_ui::locale(cx),
                                "Could not change the loop of task {number}",
                                number = glint_tasks::format_number(number)
                            ))
                            .message(error.to_string()),
                            cx,
                        );
                    }
                    this.sent_back_written(number);
                    this.read_work(cx);
                })
            })
            .ok();
        })
        .detach();
    }

    /// Work: Run Loop Check Now. The palette shows no check, so one this run of Glint does not
    /// know of is shown first: the button is under it.
    pub(super) fn check_loop_command(
        &mut self,
        number: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let known = match self.work.snapshot.task(number).map(|t| t.folder.as_deref()) {
            Some(Some(dir)) => loops::owned(dir, cx).is_some(),
            _ => false,
        };
        if known || self.loop_on(number).is_none() || !self.open_loop_part(window, cx) {
            self.check_loop_now(number, cx);
            return;
        }
        self.notify(
            Notification::info(glint_l10n::tr!(
                glint_ui::locale(cx),
                "Nothing ran yet: this is the loop's check. Press Check Now to run it."
            )),
            cx,
        );
    }

    /// Shows the panel at its Loop part, with the Check field ready. `false`: the task in the
    /// panel has none.
    fn open_loop_part(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.focus_tool(glint_base::tools::ToolId::Task, window, cx);
        self.sync_task(cx);
        let mut opened = false;
        for item in self.work_items::<glint_tabs::items::work::TaskItem>(cx) {
            let panel = item.read(cx).panel().clone();
            opened |= panel.update(cx, |panel, cx| panel.open_loop(window, cx));
        }
        opened
    }

    /// Check Now: runs the check in the task's worktree while no round does. It starts
    /// nothing.
    pub fn check_loop_now(&mut self, number: u32, cx: &mut Context<Self>) {
        let locale = glint_ui::locale(cx);
        let Some(l) = self.loop_on(number) else {
            self.notify_no_loop(cx);
            return;
        };
        let runner = &self.work.runner.loops;
        if runner.goes(number) || runner.now.contains_key(&number) || !self.loops_trusted(cx) {
            return;
        }
        let Some((dir, cwd)) = self.work.snapshot.task(number).and_then(|entry| {
            let worktree = entry.branch.as_ref()?.worktree.clone()?;
            Some((entry.folder.clone()?, worktree))
        }) else {
            self.notify(
                Notification::info(glint_l10n::tr!(
                    locale,
                    "The task has no worktree yet, so there is nothing to check."
                )),
                cx,
            );
            return;
        };
        // Only a command the person gave runs, and this one they have not seen yet.
        if loops::owned(&dir, cx).is_some_and(|check| check != l.check) {
            self.notify(
                Notification::info(glint_l10n::tr!(
                    locale,
                    "The check was changed outside Glint, so it did not run. It is now “{check}”. Continue the loop to accept it.",
                    check = l.check
                )),
                cx,
            );
            return;
        }
        let run = self.check_run(l.check.clone(), cwd, dir.clone(), cx);
        let work = loops::new_work(true, cx);
        let stopper = work.next();
        let work_id = self.work.id;
        let task = cx.spawn(async move |this, cx| {
            let end = loops::on_thread(move || run.run(&stopper))
                .await
                .unwrap_or(CheckEnd::Stopped);
            let cannot = match &end {
                CheckEnd::CannotRun(reason) => Some(reason.clone()),
                _ => None,
            };
            let written = cx
                .background_spawn(async move {
                    loop_file::end_check(&dir, &l.check, &end, false, false).map(|_| ())
                })
                .await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    let why = match (written, cannot) {
                        (Err(error), _) => Some(error.to_string()),
                        (Ok(()), reason) => reason,
                    };
                    if let Some(reason) = why {
                        this.notify(
                            Notification::error(glint_l10n::tr!(
                                glint_ui::locale(cx),
                                "The check cannot run: {reason}",
                                reason = reason
                            )),
                            cx,
                        );
                    }
                    this.read_work(cx);
                    // Last: this task is in it.
                    this.work.runner.loops.now.remove(&number);
                    this.loops_changed(cx);
                })
            })
            .ok();
        });
        self.work.runner.loops.now.insert(
            number,
            CheckingNow {
                _work: work,
                _task: task,
            },
        );
        self.loops_changed(cx);
    }

    // ----- what the runner asks -----

    /// Whether the loop of `entry` goes on by itself: it runs, its folder is trusted, and the
    /// person started or continued it in this run of Glint.
    pub(super) fn loop_goes(&self, entry: &TaskEntry, cx: &App) -> bool {
        matches!(loop_of(entry), Some(Ok(l)) if l.is_running() && l.is_on())
            && entry
                .folder
                .as_deref()
                .is_some_and(|dir| loops::owned(dir, cx).is_some())
            && self.loops_trusted(cx)
    }

    /// Why the loop of `entry` waits for the person, when it stopped by itself or its record
    /// cannot be read.
    pub(super) fn loop_stop_words(entry: &TaskEntry, locale: glint_l10n::Locale) -> Option<String> {
        if !decides(entry) || !entry.writable() {
            return None;
        }
        match loop_of(entry)? {
            Err(reason) => Some(glint_l10n::tr!(
                locale,
                "The loop in task.json cannot be read, so nothing starts: {reason}",
                reason = reason
            )),
            Ok(l) => match (&l.state, &l.why) {
                (LoopState::Stopped, Some(why))
                    if !matches!(why, Why::Stopped | Why::Off | Why::Moved) =>
                {
                    Some(why_text(why, locale))
                }
                _ => None,
            },
        }
    }

    /// What each task's loop does now, for the card and the panel.
    pub(super) fn loop_notes(&self, tasks: &[TaskEntry], cx: &App) -> HashMap<u32, LoopNote> {
        let loops = &self.work.runner.loops;
        let mut notes = HashMap::new();
        for entry in tasks {
            let number = entry.number();
            if loops.now.contains_key(&number) {
                notes.insert(number, LoopNote::CheckingNow);
                continue;
            }
            if !decides(entry) {
                continue;
            }
            if let Some(live) = loops.live.get(&number) {
                let resets = live
                    .chat
                    .as_ref()
                    .and_then(WeakEntity::upgrade)
                    .and_then(|view| view.read(cx).retry_waiting());
                let note = match (&live.phase, resets) {
                    (Phase::Round, Some(at)) => LoopNote::ResetsAt(at),
                    (Phase::Preparing | Phase::Round | Phase::Looking, _) => LoopNote::Working,
                    (Phase::Checking | Phase::Writing, _) => LoopNote::Checking,
                    (Phase::Retrying(at, why), _) => LoopNote::TriesAgainAt(*at, why.clone()),
                    (Phase::Ended(_, note), _) => note.clone(),
                };
                notes.insert(number, note);
            } else if matches!(loop_of(entry), Some(Ok(l)) if l.is_running())
                && entry.task.file.fields.autostart
                && !self.loop_goes(entry, cx)
            {
                notes.insert(number, LoopNote::Paused);
            }
        }
        notes
    }

    /// What the panel has to know of loops here, for the task it shows.
    pub(super) fn loop_setup(
        &self,
        entry: Option<&TaskEntry>,
        settings: &GlintSettings,
        cx: &App,
    ) -> LoopSetup {
        let asks = entry
            .map(|entry| role_agent(entry, Role::Build, settings, cx))
            .filter(|pick| {
                !matches!(
                    glint_agent_ui::agent::last_mode(pick.agent, cx),
                    Some(PermissionMode::Auto | PermissionMode::Bypass)
                )
            })
            .map(|pick| pick.agent.product().to_string());
        LoopSetup {
            trusted: self.loops_trusted(cx),
            rounds: settings.work_loop_rounds,
            asks,
        }
    }

    /// Looks at every loop of this runner once: lets go of the ones that ended, and moves the
    /// others on. Called at the start of each pass.
    pub(super) fn loops_pass(&mut self, tasks: &[TaskEntry], cx: &mut Context<Self>) {
        let numbers: Vec<u32> = self.work.runner.loops.live.keys().copied().collect();
        for number in numbers {
            let entry = tasks.iter().find(|t| t.number() == number);
            let l = entry
                .filter(|entry| decides(entry))
                .and_then(loop_of)
                .and_then(Result::ok);
            let runs = entry.is_some_and(|entry| entry.task.file.fields.autostart)
                && l.as_ref().is_some_and(Loop::is_running)
                && !self.work.runner.failed.contains_key(&number);
            if !runs {
                let why = entry
                    .and_then(loop_of)
                    .and_then(Result::ok)
                    .and_then(|l| l.why);
                // An agent that said it is stuck ends its own turn, and a loop turned off
                // leaves its chat to the person.
                let stop = !matches!(why, Some(Why::Blocked { .. } | Why::Off));
                self.drop_loop(number, stop, cx);
                continue;
            }
            let Some(live) = self.work.runner.loops.live.get(&number) else {
                continue;
            };
            match live.phase {
                // The write it waited for changed nothing: the loop is taken anew.
                Phase::Ended(at, _) if self.work.reads >= at => {
                    self.drop_loop(number, false, cx);
                }
                Phase::Round => self.watch_round(number, cx),
                Phase::Looking | Phase::Checking | Phase::Retrying(..)
                    if live.chat.is_some() && self.round_works(number, cx) =>
                {
                    // The person wrote in the chat: that is part of the round.
                    self.write_wait(number, cx);
                    if let Some(live) = self.work.runner.loops.live.get_mut(&number) {
                        live.step = None;
                        live.work.next();
                    }
                    self.set_phase(number, Phase::Round, cx);
                }
                _ => {}
            }
        }
    }

    // ----- the steps -----

    /// The task has its worktree and its slot: the loop goes on there. `new`: the worktree's
    /// setup has not run.
    pub(super) fn loop_taken(
        &mut self,
        number: u32,
        cwd: PathBuf,
        branch: String,
        new: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.work.snapshot.task(number) else {
            return;
        };
        let Some(dir) = entry.folder.clone().filter(|_| self.loop_goes(entry, cx)) else {
            return;
        };
        let Some(check) = loops::owned(&dir, cx) else {
            return;
        };
        let runner = &mut self.work.runner.loops;
        runner.now.remove(&number);
        runner.ids += 1;
        let id = runner.ids;
        if !std::mem::replace(&mut runner.watched, true) {
            cx.on_release(|_, cx| cx.defer(crate::awake::sync)).detach();
        }
        let work = loops::new_work(true, cx);
        self.work.runner.loops.live.insert(
            number,
            Live {
                id,
                dir: dir.clone(),
                check,
                cwd: cwd.clone(),
                branch,
                phase: Phase::Preparing,
                chat: None,
                head: None,
                asked: false,
                failures: 0,
                limit: None,
                retry: None,
                work,
                step: None,
            },
        );
        self.loops_changed(cx);
        let settings = self.work_settings(cx);
        // One that was cut off left the worktree half made.
        let new = new || self.loop_on(number).is_some_and(|l| l.unprepared);
        let setup = new.then(|| Setup {
            commands: settings.glint.agent_worktree_setup.clone(),
            project: self.work_root(cx).unwrap_or_else(|| cwd.clone()),
            cwd,
            locale: glint_ui::locale(cx),
        });
        self.loop_step(
            number,
            cx,
            move |stopper| {
                if let Some(setup) = setup {
                    let mark = |begins| {
                        if let Err(error) = loop_file::preparing(&dir, begins) {
                            log::warn!("{error}");
                        }
                    };
                    mark(true);
                    setup.run(&stopper)?;
                    // One that failed or was cut off is done again.
                    if !stopper.is_stopped() {
                        mark(false);
                    }
                }
                Ok::<_, Box<Failure>>(read_loop(&dir))
            },
            move |this, ready, cx| match ready {
                Err(failure) => {
                    this.drop_loop(number, false, cx);
                    this.take_failed(number, *failure, cx);
                }
                Ok(Some(l)) if l.check_first => this.check_loop(number, None, cx),
                Ok(Some(_)) => this.open_round(number, cx),
                Ok(None) => this.loop_ended(number, cx),
            },
        );
    }

    /// Runs `work` on a thread of its own as the step of `number`'s loop, then `then`, unless
    /// the loop let go of it meanwhile.
    fn loop_step<T: Send + 'static>(
        &mut self,
        number: u32,
        cx: &mut Context<Self>,
        work: impl FnOnce(Stopper) -> T + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let work_id = self.work.id;
        let Some(live) = self.work.runner.loops.live.get_mut(&number) else {
            return;
        };
        let id = live.id;
        let stopper = live.work.next();
        live.step = Some(cx.spawn(async move |this, cx| {
            let Some(done) = loops::on_thread(move || work(stopper)).await else {
                return;
            };
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    if this.loop_is(number, id) {
                        then(this, done, cx);
                    }
                })
            })
            .ok();
        }));
    }

    fn loop_is(&self, number: u32, id: u64) -> bool {
        self.work
            .runner
            .loops
            .live
            .get(&number)
            .is_some_and(|live| live.id == id)
    }

    fn set_phase(&mut self, number: u32, phase: Phase, cx: &mut Context<Self>) {
        if let Some(live) = self.work.runner.loops.live.get_mut(&number) {
            // A round's own chat says whether it works, or waits for the person.
            live.work
                .busy
                .set(!matches!(phase, Phase::Round | Phase::Ended(..)));
            live.phase = phase;
        }
        self.loops_changed(cx);
    }

    /// A loop does something else now: the card says so, and the computer may sleep or not.
    fn loops_changed(&mut self, cx: &mut Context<Self>) {
        self.run_queue(cx);
        crate::awake::sync(cx);
    }

    /// Lets go of the loop of `number`, with its check. `stop`: its chat stops working too.
    fn drop_loop(&mut self, number: u32, stop: bool, cx: &mut Context<Self>) {
        self.write_wait(number, cx);
        let Some(live) = self.work.runner.loops.live.remove(&number) else {
            return;
        };
        if let Some(view) = live.chat.as_ref().and_then(WeakEntity::upgrade) {
            self.let_go_of_round(&view, cx);
            if stop && view.read(cx).last_turn().is_none() {
                view.update(cx, |view, cx| view.stop_work(cx));
            }
        }
        drop(live);
        self.loops_changed(cx);
    }

    /// The round's chat is an ordinary one from here on; the turn it is in still ends quietly.
    fn let_go_of_round(&mut self, view: &Entity<AgentView>, cx: &mut Context<Self>) {
        let works = view.read(cx).is_working();
        loops::let_go(view.entity_id(), works, cx);
    }

    /// The loop of `number` does nothing any more, which read `at` of the tasks will show.
    fn end_loop(&mut self, number: u32, at: usize, note: LoopNote, cx: &mut Context<Self>) {
        self.write_wait(number, cx);
        let Some(live) = self.work.runner.loops.live.get_mut(&number) else {
            return;
        };
        live.step = None;
        live.work.next();
        if let Some(view) = live.chat.take().and_then(|chat| chat.upgrade()) {
            self.let_go_of_round(&view, cx);
        }
        self.set_phase(number, Phase::Ended(at, note), cx);
    }

    /// The file says that the loop does not go on: it is read, and until then nothing begins.
    fn loop_ended(&mut self, number: u32, cx: &mut Context<Self>) {
        let read = self.work.reads + 1 + usize::from(self.work.reading.is_some());
        let note = match self
            .work
            .runner
            .loops
            .live
            .get(&number)
            .map(|live| &live.phase)
        {
            Some(Phase::Checking | Phase::Writing) => LoopNote::Checking,
            _ => LoopNote::Working,
        };
        self.end_loop(number, read, note, cx);
        self.read_work(cx);
    }

    fn check_run(&self, check: String, cwd: PathBuf, dir: PathBuf, cx: &App) -> CheckRun {
        let settings = self.work_settings(cx);
        CheckRun {
            check,
            cwd,
            dir,
            env: settings
                .terminal
                .env(glint_platform::Platform::native())
                .clone(),
            timeout: Duration::from_secs(u64::from(
                settings.glint.work_loop_check_timeout.clamp(10, 14_400),
            )),
        }
    }

    /// Runs the check: after a round, with what it `left`, or before one. What follows is
    /// written with how it ended, then done.
    fn check_loop(&mut self, number: u32, left: Option<Left>, cx: &mut Context<Self>) {
        let Some(live) = self.work.runner.loops.live.get(&number) else {
            return;
        };
        let (dir, check, cwd) = (live.dir.clone(), live.check.clone(), live.cwd.clone());
        let run = self.check_run(check.clone(), cwd.clone(), dir.clone(), cx);
        self.set_phase(number, Phase::Checking, cx);
        let settings = self.work_settings(cx);
        let stuck = settings.glint.work_loop_stuck_rounds.clamp(2, 10);
        let git = self.work_config_with(&settings.glint, cx).git;
        self.loop_step(
            number,
            cx,
            move |stopper| run.run(&stopper),
            move |this, end, cx| {
                this.set_phase(number, Phase::Writing, cx);
                this.loop_step(
                    number,
                    cx,
                    move |_| match left {
                        Some(left) => loop_file::end_round(&dir, &check, left, &end, stuck),
                        None => {
                            let dirty = end.passed() && is_dirty(&cwd, &git);
                            loop_file::end_check(&dir, &check, &end, dirty, true)
                        }
                    },
                    move |this, next, cx| this.after_check(number, next, cx),
                );
            },
        );
    }

    fn after_check(
        &mut self,
        number: u32,
        next: glint_tasks::Result<Option<Next>>,
        cx: &mut Context<Self>,
    ) {
        match next {
            Ok(Some(Next::Round)) => {
                self.read_work(cx);
                self.open_round(number, cx);
            }
            Ok(Some(Next::Passed)) => {
                self.loop_passed(number, cx);
                self.loop_ended(number, cx);
            }
            Ok(Some(Next::Stop(_)) | None) => self.loop_ended(number, cx),
            Err(error) => self.loop_write_failed(number, &error, cx),
        }
    }

    /// The record could not be written: the task fails as when its files cannot be made.
    fn loop_write_failed(
        &mut self,
        number: u32,
        error: &glint_tasks::Error,
        cx: &mut Context<Self>,
    ) {
        let folder = self
            .work
            .runner
            .loops
            .live
            .get(&number)
            .map(|live| live.dir.display().to_string())
            .unwrap_or_default();
        self.drop_loop(number, false, cx);
        let failure = Failure::new(
            Step::TaskFiles,
            LOCAL_MACHINE,
            folder,
            "write the loop in task.json",
            &error.to_string(),
            None,
        );
        self.take_failed(number, failure, cx);
    }

    /// The next round: a chat of its own in the worktree.
    fn open_round(&mut self, number: u32, cx: &mut Context<Self>) {
        // The person went on in the last round's chat: two agents never work in one worktree.
        // The loop waits its turn again, which comes when that chat is done.
        if self.round_works(number, cx) {
            self.drop_loop(number, false, cx);
            return;
        }
        let Some(live) = self.work.runner.loops.live.get_mut(&number) else {
            return;
        };
        live.chat = None;
        live.asked = false;
        live.failures = 0;
        live.limit = None;
        live.retry = None;
        let (dir, cwd) = (live.dir.clone(), live.cwd.clone());
        self.set_phase(number, Phase::Preparing, cx);
        let git_options = self.work_config_with(&self.work_settings(cx).glint, cx).git;
        self.loop_step(
            number,
            cx,
            move |_| {
                let run = read_loop(&dir).filter(Loop::is_running)?;
                Some(Opening {
                    output: loop_file::last_output(&dir, &run),
                    head: git(&cwd, &git_options, &["rev-parse", "HEAD"]),
                    run,
                })
            },
            move |this, opening, cx| match opening {
                None => this.loop_ended(number, cx),
                Some(opening) => this.open_round_in_window(number, opening, cx),
            },
        );
    }

    fn open_round_in_window(&mut self, number: u32, opening: Opening, cx: &mut Context<Self>) {
        let Some(handle) = self.work.window else {
            return;
        };
        let Some(id) = self.work.runner.loops.live.get(&number).map(|l| l.id) else {
            return;
        };
        let work_id = self.work.id;
        // The window is entered from outside of this update.
        cx.spawn(async move |this, cx| {
            cx.update_window(handle, |_, window, cx| {
                this.update(cx, |this, cx| {
                    this.with_work(work_id, cx, |this, cx| {
                        if this.loop_is(number, id) {
                            this.start_round(number, opening, window, cx);
                        }
                    })
                })
                .ok();
            })
            .ok();
        })
        .detach();
    }

    fn start_round(
        &mut self,
        number: u32,
        opening: Opening,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.work.snapshot.task(number).cloned() else {
            return;
        };
        let settings = self.work_settings(cx);
        let prompt = self.round_prompt(&entry, &opening, &settings.glint);
        let Some(live) = self.work.runner.loops.live.get_mut(&number) else {
            return;
        };
        live.head = opening.head;
        let (cwd, branch, check) = (live.cwd.clone(), live.branch.clone(), live.check.clone());
        self.close_last_round(number, window, cx);
        let start = ChatStart {
            agent: role_agent(&entry, Role::Build, &settings.glint, cx),
            prompt: prompt.clone(),
            settings,
            round_of: Some(check),
        };
        let at = ChatAt::Here {
            cwd: &cwd,
            branch: &branch,
            new: false,
        };
        let Some((view, document)) = self.start_chat(number, at, start, window, cx) else {
            return;
        };
        let agent = view.read(cx).session().agent();
        self.work.runner.loops.last.insert(
            number,
            LastRound {
                view: view.downgrade(),
                sent: vec![super::work_runner::task_prompt(
                    prompt,
                    agent,
                    glint_platform::Platform::native(),
                )],
            },
        );
        loops::begins(view.entity_id(), cx);
        self.work
            .runner
            .chats
            .insert(number, RunChat::new(view, true, document));
        self.read_work(cx);
    }

    /// The round's first message: `glint.work.loopPrompt` filled in, then what the review or
    /// the person wants of it.
    fn round_prompt(
        &self,
        entry: &TaskEntry,
        opening: &Opening,
        settings: &GlintSettings,
    ) -> String {
        let run = &opening.run;
        let mut prompt = self
            .fill_for(
                entry,
                &settings.work_loop_prompt,
                run.next_round(),
                settings,
            )
            .replace("{check}", &run.check)
            // Last, so nothing in it is taken for a placeholder.
            .replace("{output}", opening.output.trim_end());
        let last = run.log.iter().rev().find(|round| !round.stopped);
        if last.is_some_and(|round| round.exit == Some(0) && round.dirty) {
            prompt.push_str(
                "\n\nThe check passed after the last round, but work was left uncommitted. Look at it with `git status`: commit what belongs to the task and remove the rest.",
            );
        }
        if let Some(words) = &run.words {
            prompt.push_str(&format!(
                "\n\nThe person sent the task back from review and wrote:\n\n{words}"
            ));
        }
        let open: Vec<String> = glint_tasks::roles::findings(&entry.task.file)
            .into_iter()
            .filter(|f| f.state == glint_tasks::roles::FindingState::Open)
            .map(|f| format!("- {}", f.text))
            .collect();
        if !open.is_empty() {
            prompt.push_str(&format!(
                "\n\nThe review left these findings open. Fix them first, and record each with `\"$GLINT\" task finding fixed \"text\"`:\n\n{}",
                open.join("\n")
            ));
        }
        prompt
    }

    /// The chat the runner started for the round records it and goes (`began`), or the loop
    /// does not go on. `false`: the agent is not to be started.
    pub(super) fn round_began(
        &mut self,
        number: u32,
        view: &Entity<AgentView>,
        began: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let live = self.work.runner.loops.live.get_mut(&number);
        match live {
            Some(live) if began && live.phase == Phase::Preparing => {
                live.chat = Some(view.downgrade());
                true
            }
            _ => {
                // Its empty chat is nobody's.
                self.let_go_of_round(view, cx);
                self.work.runner.loops.last.remove(&number);
                self.work.runner.end_chat_of(number, cx);
                self.close_chat_tab(view, cx);
                self.loop_ended(number, cx);
                false
            }
        }
    }

    /// The round's agent was given its first message.
    pub(super) fn round_goes(&mut self, number: u32, cx: &mut Context<Self>) {
        if self.work.runner.loops.goes(number) {
            self.set_phase(number, Phase::Round, cx);
        }
    }

    /// The tab of the round before closes, unless it is in front or holds something of the
    /// person's. Its chat stays among the task's.
    fn close_last_round(&mut self, number: u32, _: &mut Window, cx: &mut Context<Self>) {
        self.work.runner.end_chat_of(number, cx);
        let Some(last) = self.work.runner.loops.last.remove(&number) else {
            return;
        };
        let Some(view) = last.view.upgrade() else {
            return;
        };
        self.let_go_of_round(&view, cx);
        let chat = view.read(cx);
        let wrote = chat
            .session()
            .thread()
            .entries()
            .iter()
            .any(|entry| match &entry.kind {
                EntryKind::User { text, .. } => {
                    !last.sent.contains(text) && !chat.is_continue_note(entry.id)
                }
                _ => false,
            });
        if !wrote && chat.draft(cx).trim().is_empty() && !chat.is_working() {
            self.close_chat_tab(&view, cx);
        }
    }

    /// Closes the tab of `view`, unless it is in front of its pane.
    fn close_chat_tab(&mut self, view: &Entity<AgentView>, cx: &mut Context<Self>) {
        let Some(item) = self
            .items_of::<AgentItem>(cx)
            .into_iter()
            .find(|item| item.read(cx).tool() == view)
        else {
            return;
        };
        let id = item.entity_id();
        for (_, pane) in self.all_panes() {
            let there = pane.read(cx);
            if there.index_of(id).is_none() {
                continue;
            }
            let in_front = there.active_item().is_some_and(|item| item.item_id() == id);
            if !in_front {
                pane.update(cx, |pane, cx| pane.take_item(id, cx));
                self.schedule_save(cx);
                cx.notify();
            }
            break;
        }
    }

    // ----- a round -----

    /// Whether the round's chat works, or will go on by itself.
    fn round_works(&self, number: u32, cx: &App) -> bool {
        self.work
            .runner
            .loops
            .live
            .get(&number)
            .and_then(|live| live.chat.as_ref()?.upgrade())
            .is_some_and(|view| view.read(cx).last_turn().is_none())
    }

    /// Looks whether the round's turn has ended, and how.
    fn watch_round(&mut self, number: u32, cx: &mut Context<Self>) {
        let Some(live) = self.work.runner.loops.live.get_mut(&number) else {
            return;
        };
        let Some(view) = live.chat.as_ref().and_then(WeakEntity::upgrade) else {
            // Its chat is gone: the round is begun anew.
            self.drop_loop(number, false, cx);
            return;
        };
        let (last, waits) = {
            let chat = view.read(cx);
            (chat.last_turn(), chat.retry_waiting().is_some())
        };
        // The limit has reset, and the turn went on: that time was no work.
        if !waits
            && !matches!((&last, &live.limit), (Some(LastTurn::Limit(at)), Some((from, _))) if at == from)
            && let Some((_, since)) = live.limit.take()
        {
            let (dir, time) = (live.dir.clone(), since.elapsed());
            Self::write_waited(dir, time, cx);
        }
        let Some(last) = last else {
            return;
        };
        match last {
            LastTurn::Done => {
                live.failures = 0;
                self.look_at_round(number, cx);
            }
            // Stop in the chat is Stop of the loop.
            LastTurn::Stopped => self.stop_task(number, cx),
            LastTurn::Limit(at) => {
                if live.limit.is_some() {
                    // The person called off the wait.
                    self.stop_task(number, cx);
                    return;
                }
                if view
                    .update(cx, |view, cx| view.go_on_at_reset(cx))
                    .is_some()
                {
                    live.limit = Some((at, Instant::now()));
                    self.loops_changed(cx);
                } else {
                    self.stop_loop_for(number, Why::LimitUnknown, cx);
                }
            }
            LastTurn::Failed(words) => self.try_round_again(number, words, cx),
        }
    }

    /// The round's wait, for a reset or for another try, ends before its time: what of it has
    /// passed was no work either.
    fn write_wait(&mut self, number: u32, cx: &mut Context<Self>) {
        let Some(live) = self.work.runner.loops.live.get_mut(&number) else {
            return;
        };
        let since = live.limit.take().map(|(_, since)| since);
        if let Some(since) = since.or(live.retry.take()) {
            Self::write_waited(live.dir.clone(), since.elapsed(), cx);
        }
    }

    fn write_waited(dir: PathBuf, time: Duration, cx: &mut Context<Self>) {
        cx.background_spawn(async move {
            if let Err(error) = loop_file::waited(&dir, time) {
                log::warn!("{error}");
            }
        })
        .detach();
    }

    /// The turn failed: it goes on after a minute, then five, then fifteen.
    fn try_round_again(&mut self, number: u32, words: String, cx: &mut Context<Self>) {
        let work_id = self.work.id;
        let Some(live) = self.work.runner.loops.live.get_mut(&number) else {
            return;
        };
        let Some(wait) = TRIES.get(live.failures).copied() else {
            self.stop_loop_for(number, Why::Failed { words }, cx);
            return;
        };
        live.failures += 1;
        live.retry = Some(Instant::now());
        let (id, dir) = (live.id, live.dir.clone());
        let timer = cx.background_executor().timer(wait);
        live.step = Some(cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    if !this.loop_is(number, id) {
                        return;
                    }
                    if let Some(live) = this.work.runner.loops.live.get_mut(&number) {
                        live.retry = None;
                    }
                    Self::write_waited(dir, wait, cx);
                    let view = this
                        .work
                        .runner
                        .loops
                        .live
                        .get(&number)
                        .and_then(|live| live.chat.as_ref()?.upgrade());
                    if let Some(view) = view {
                        view.update(cx, |view, cx| view.go_on(cx));
                    }
                    this.set_phase(number, Phase::Round, cx);
                })
            })
            .ok();
        }));
        self.set_phase(number, Phase::Retrying(SystemTime::now() + wait, words), cx);
    }

    /// Stops the loop for a reason of its own, which the record keeps.
    fn stop_loop_for(&mut self, number: u32, why: Why, cx: &mut Context<Self>) {
        let Some(live) = self.work.runner.loops.live.get(&number) else {
            return;
        };
        let dir = live.dir.clone();
        self.set_phase(number, Phase::Writing, cx);
        self.loop_step(
            number,
            cx,
            move |_| loop_file::stop(&dir, &why),
            move |this, stopped, cx| match stopped {
                Ok(()) => this.loop_ended(number, cx),
                Err(error) => this.loop_write_failed(number, &error, cx),
            },
        );
    }

    /// The round's turn has ended: what it left is committed first, by its own chat, asked
    /// once; then the check runs.
    fn look_at_round(&mut self, number: u32, cx: &mut Context<Self>) {
        let Some(live) = self.work.runner.loops.live.get(&number) else {
            return;
        };
        let (dir, cwd, head) = (live.dir.clone(), live.cwd.clone(), live.head.clone());
        self.set_phase(number, Phase::Looking, cx);
        let git_options = self.work_config_with(&self.work_settings(cx).glint, cx).git;
        self.loop_step(
            number,
            cx,
            move |_| {
                read_loop(&dir)
                    .filter(Loop::is_running)
                    .map(|_| left_since(&cwd, head.as_deref(), &git_options))
            },
            move |this, left, cx| {
                let Some(left) = left else {
                    this.loop_ended(number, cx);
                    return;
                };
                let Some(live) = this.work.runner.loops.live.get_mut(&number) else {
                    return;
                };
                let view = live.chat.as_ref().and_then(WeakEntity::upgrade);
                match view.filter(|_| left.dirty && !live.asked) {
                    Some(view) => {
                        live.asked = true;
                        if let Some(last) = this.work.runner.loops.last.get_mut(&number) {
                            last.sent.push(COMMIT_ASK.to_owned());
                        }
                        view.update(cx, |view, cx| view.send_text(COMMIT_ASK, cx));
                        this.set_phase(number, Phase::Round, cx);
                    }
                    None => this.check_loop(number, Some(left), cx),
                }
            },
        );
    }

    /// The check passed. With a reviewer the review comes first, and only then the person's
    /// turn: the loop's end is said here. Without one the review itself says it.
    fn loop_passed(&mut self, number: u32, cx: &mut Context<Self>) {
        if !self.work_settings(cx).glint.work_reviewer {
            return;
        }
        let Some(dir) = self
            .work
            .runner
            .loops
            .live
            .get(&number)
            .map(|live| live.dir.clone())
        else {
            return;
        };
        let read = cx.background_spawn(async move { read_loop(&dir) });
        let work_id = self.work.id;
        cx.spawn(async move |this, cx| {
            let Some(l) = read.await else {
                return;
            };
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    this.notify_task_news(
                        number,
                        crate::os_notifications::TaskNews::LoopPassed(l.used()),
                        cx,
                    );
                })
            })
            .ok();
        })
        .detach();
    }

    /// The line the reviewer gets on a task that was worked on in a loop.
    pub(super) fn loop_review_line(entry: &TaskEntry) -> Option<String> {
        let l = loop_of(entry)?.ok()?;
        (l.is_on() && !l.log.is_empty()).then(|| {
            format!(
                "The work was done in a loop until `{}` passed. Look first at whether tests, lints, the check's own files or limits were weakened to make it pass, and record each as a finding.",
                l.check
            )
        })
    }

    /// `glint.work.startLoop`: opens the panel at the Check field, or continues a loop that
    /// stands.
    pub(super) fn start_loop_command(
        &mut self,
        number: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let locale = glint_ui::locale(cx);
        let stands = self.work.snapshot.task(number).is_some_and(|entry| {
            entry.stage() == Stage::InProgress
                && entry.writable()
                && !self.work.runner.loops.goes(number)
                && !self.loop_goes(entry, cx)
        });
        if stands && self.loop_on(number).is_some() {
            self.start_task(number, cx);
            return;
        }
        let opened = self.open_loop_part(window, cx);
        let past = self
            .work
            .snapshot
            .task(number)
            .is_some_and(|entry| matches!(entry.stage(), Stage::Review | Stage::Done));
        if !opened && past {
            self.notify(
                Notification::info(glint_l10n::tr!(
                    locale,
                    "The work on this task is done. Send it back first: a loop works in In Progress."
                )),
                cx,
            );
        } else if !opened {
            self.notify(
                Notification::info(glint_l10n::tr!(
                    locale,
                    "This task cannot work in a loop: it needs the new task format, this computer and a trusted folder."
                )),
                cx,
            );
        }
    }
}
