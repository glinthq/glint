//! The project window's runner: agents take tasks by themselves, within a limit, in the board's
//! order, and the owner stays at two gates.
//!
//! - **The queue.** After every read of the tasks and every change of a chat, the runner asks
//!   `glint_tasks::runner::plan` which task starts next ([`WorkRunnerParts::run_queue`]). The others
//!   say why they wait on their cards.
//! - **Taking a task.** A task without a worktree gets one named after its folder
//!   (`065-tasks-format` on `glint/065-tasks-format`), and a new chat starts there with the plan or
//!   build prompt, its setup first. A task that has a worktree (the build after the plan) gets a
//!   new chat in it. A JSON task records the chat before the agent starts.
//! - **The gates.** A ready plan and a task in review wait for the person: they notify, count
//!   in the title bar and the badge, and the panel shows their cards. Approve, Back to
//!   Research, Merge and Send Back are written here.
//! - **Review.** A task that reaches review gets its branch pushed and a pull request on
//!   GitHub (`glint.work.pullRequest`), and Find Issues in its build chat
//!   (`glint.work.findIssuesOnReview`).
//! - **The reviewer** (`glint.work.reviewer`). Instead of Find Issues, a task that reaches review
//!   gets a new chat with the reviewer role's agent in its worktree, which holds a slot and sees
//!   nothing of the build chat. It fixes what is small, writes the rest into `## Review` and either
//!   sets `stage: in-progress` (the build chat gets the send-back message; each round is a new
//!   reviewer chat, up to `glint.work.reviewRounds`) or `reviewed: true`, which opens the pull
//!   request and waits for the owner's merge.
//! - **Merging.** Only a successful merge requested by the person sets Done. A merge
//!   elsewhere changes the branch label while the task keeps its stage and number.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context as _;
use glint_agent::Agent;
use glint_agent_ui::agent::AgentView;
use glint_agent_ui::agent::chats_list::{self, State};
use glint_agent_ui::agent::places;
use glint_project::git::worktree;
use glint_settings::Settings;
use glint_settings::settings::GlintSettings;
use glint_tasks::format::FieldValue;
use glint_tasks::links::ReviewRounds;
use glint_tasks::runner::{Candidate, Decision, Wait, plan};
use glint_tasks::{Change, Index, Place, Role, Stage};
use glint_tools::agents::{self, Pick};
use glint_tools::errors::saying;
use glint_work_ui::gates::{PullRequestInfo, PullRequestState, ReviewFinding, ReviewerRounds};
use glint_work_ui::{MergeProgress, ReviewData, RoleChats, RunNote, TaskChecks, TaskEntry};
use gpui_kit::{App, AppContext as _, Context, Entity, EntityId, Task, WeakEntity, Window};

use super::work_asks::*;
use glint_base::notifications::Notification;
use glint_base::tools::ToolId;
use glint_tabs::items::tools::AgentItem;

/// A review saved with the task is available even without a running board.
pub(super) fn saved_pull_request(entry: &TaskEntry) -> Option<PullRequestInfo> {
    serde_json::from_value(entry.task.file.document.as_ref()?["pull_request"].clone()).ok()
}

/// What the runner keeps between passes.
#[derive(Default)]
pub(crate) struct Runner {
    manual: HashMap<EntityId, (ChatLog, Option<Linked>)>,
    /// The chats the runner started, by task.
    pub(super) chats: HashMap<u32, RunChat>,
    /// Tasks whose worktree is being made: they hold a slot.
    pub(super) taking: HashMap<u32, Task<()>>,
    /// The history a moved task's chats carry into the next chat started for it on its new machine
    /// (the handoff).
    pub(super) carried: HashMap<u32, String>,
    /// Why taking a task failed, by task.
    pub(super) failed: HashMap<u32, String>,
    /// Failed tasks whose Autostart was read back off: Autostart on again after that is the
    /// person's (the panel's switch, an edit) and lets the task be taken again.
    failed_off: HashSet<u32>,
    /// The gates already notified, so each notifies once while it lasts.
    notified: HashSet<(u32, Gate)>,
    /// Tasks whose review steps (pull request, Find Issues) ran.
    reviewed: HashSet<u32>,
    /// The pull requests opened or found for tasks in review.
    pub(super) pulls: HashMap<u32, PullRequestInfo>,
    /// How each task's merge goes.
    pub(super) merges: HashMap<u32, MergeProgress>,
    /// What goes at the end of a task's next prompt (Back to Research or Send Back with no
    /// chat open to take it).
    notes: HashMap<u32, String>,
    /// A pass is on its way.
    queued_pass: bool,
    /// Tasks whose agents work now, and the limit (the status bar).
    working: (usize, usize),
    /// Held: takes nothing and writes nothing (glint-shot's scenes).
    paused: bool,
    /// Asks for the checks again while a merge waits for them (Merge When Ready).
    ticker: Option<Task<()>>,
    /// The gates of this folder's tasks now (the window's title bar counts every folder's).
    pub(super) gates: usize,
    /// The reviewer chat of each task's current round.
    pub(super) review_chats: HashMap<u32, RunChat>,
    /// Tasks the person took back from review, until the tasks say so: no reviewer starts for
    /// one meanwhile. With the read that shows it, once that is written.
    sent_back: HashMap<u32, Option<usize>>,
    /// Reviewer chats being opened: they hold a slot.
    opening_review: HashMap<u32, Task<()>>,
    /// Review rounds set here and not written yet, by task, each with which set it was: what
    /// the window goes by until the machine's links have them.
    rounds: HashMap<u32, (u64, Option<ReviewRounds>)>,
    /// How many times rounds were set.
    rounds_set: u64,
    /// Every reviewer chat started, so a message for the builder never goes to one.
    reviewers: HashSet<EntityId>,
    /// The other machines tasks run on.
    pub(super) machines: super::work_machines::Machines,
    /// The worktrees of done tasks.
    pub(super) cleanup: super::work_cleanup::Cleanups,
    /// The failed steps of tasks and their fixers.
    pub(super) fixes: super::work_fix::Fixes,
    /// The tasks that work in rounds.
    pub(super) loops: super::work_loop::Rounds,
}

/// The chat's worktree setup must come from the same folder as its agent and prompt.
pub(super) struct ChatStart {
    pub(super) agent: Pick,
    pub(super) prompt: String,
    pub(super) settings: Arc<Settings>,
    /// The chat is a round of the task's loop, whose check is this.
    pub(super) round_of: Option<String>,
}

/// Who waits for a chat to be written into its task before its agent starts.
pub(super) struct ChatReady {
    /// Told whether the agent is to start: not for a round of a loop that had stopped.
    sender: futures_channel::oneshot::Sender<glint_tasks::Result<bool>>,
    /// As [`ChatStart::round_of`]: the round is begun with the chat.
    round_of: Option<String>,
}

// A session id and the end of its first turn can arrive in one frame.
// Serialize these writes per chat without waiting for a task lock on the UI thread.
pub(super) struct ChatLog {
    dir: PathBuf,
    tail: Option<Task<Option<String>>>,
}

impl ChatLog {
    pub(super) fn start(
        dir: PathBuf,
        meta: serde_json::Value,
        ready: Option<ChatReady>,
        cx: &App,
    ) -> Self {
        let folder = dir.clone();
        let tail = cx.background_spawn(async move {
            let result = glint_tasks::json::start_chat(&folder, meta);
            let id = result.as_ref().ok().cloned();
            if let Some(ready) = ready {
                let began = result.and_then(|id| match &ready.round_of {
                    Some(check) => glint_tasks::loop_file::begin(&folder, check, Some(&id))
                        .map(|round| round.is_some()),
                    None => Ok(true),
                });
                ready.sender.send(began).ok();
            } else if let Err(e) = result {
                log::warn!("{e}");
            }
            id
        });
        Self {
            dir,
            tail: Some(tail),
        }
    }
    fn write(
        &mut self,
        cx: &App,
        edit: impl FnOnce(&Path, &str) -> glint_tasks::Result<String> + Send + 'static,
    ) {
        let Some(previous) = self.tail.take() else {
            return;
        };
        let dir = self.dir.clone();
        self.tail = Some(cx.background_spawn(async move {
            let id = previous.await?;
            match edit(&dir, &id) {
                Ok(next) => Some(next),
                Err(e) => {
                    log::warn!("{e}");
                    Some(id)
                }
            }
        }));
    }
    pub(super) fn session(
        &mut self,
        agent: String,
        session: String,
        profile: Option<String>,
        cx: &App,
    ) {
        self.write(cx, move |dir, id| {
            glint_tasks::json::session_with_profile(dir, id, &agent, &session, profile.as_deref())
        });
    }
    fn end(&mut self, cx: &App) {
        self.write(cx, |dir, id| {
            glint_tasks::json::end_chat(dir, id)?;
            Ok(id.into())
        });
    }
}
impl Drop for ChatLog {
    fn drop(&mut self) {
        if let Some(task) = self.tail.take() {
            task.detach();
        }
    }
}

/// The session a task's record names, and the profile it runs under: a chat that goes on under the
/// next profile may keep its session, and its record follows.
pub(super) type Linked = (String, Option<String>);

pub(super) type StartedChat = (Entity<AgentView>, Option<ChatLog>);

/// A chat the runner started.
pub(super) struct RunChat {
    pub(super) view: WeakEntity<AgentView>,
    /// Keeps the chat, and so its agent, alive while its task is at the chat's stage. A tab's
    /// × only hides a runner's chat: without this the closed tab ended the agent, and the
    /// runner, seeing the task without a chat, started it again from the beginning.
    hold: Option<Entity<AgentView>>,
    /// The build chat (else the plan chat; a reviewer chat is kept apart).
    build: bool,
    /// What the task's record of the chat says it runs on.
    linked: Option<Linked>,
    document: Option<ChatLog>,
    turn_recorded: bool,
    /// Start arrived while the interrupted turn was still winding down.
    restart_when_idle: bool,
    /// A reviewer's: the read of the tasks when its turn was first seen finished. Only a read
    /// after it tells whether the reviewer decided, since the file it wrote is read later.
    finished_at: Option<usize>,
}

impl RunChat {
    /// The chat `view`, just started.
    pub(super) fn new(view: Entity<AgentView>, build: bool, document: Option<ChatLog>) -> Self {
        Self {
            view: view.downgrade(),
            hold: Some(view),
            build,
            linked: None,
            document,
            turn_recorded: false,
            restart_when_idle: false,
            finished_at: None,
        }
    }
}

/// A gate a task waits at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Gate {
    /// The plan is ready for approval.
    Plan,
    /// The work is ready for review.
    Review,
    /// Taking it failed.
    Failed,
    /// Its loop stopped by itself.
    Loop,
}

/// What a task's prompt fills in.
struct Filled<'a> {
    /// The task's folder from the checkout's root (`tasks/074-roles`).
    task: &'a str,
    number: u32,
    title: &'a str,
    /// The spec's path, or the task's `spec.md`.
    spec: &'a str,
    /// The project's lessons file (`glint.work.lessons`).
    lessons: &'a str,
    /// The branch the task's branch goes into.
    base: &'a str,
    /// The review round, from 1.
    round: u32,
}

/// `template` with the task's placeholders filled in: `{task}`, `{number}`, `{title}`, `{spec}`,
/// and the reviewer's `{lessons}`, `{base}` and `{round}`.
fn fill(template: &str, at: &Filled) -> String {
    template
        .replace("{task}", at.task)
        .replace("{number}", &glint_tasks::format_number(at.number))
        .replace("{title}", at.title)
        .replace("{spec}", at.spec)
        .replace("{lessons}", at.lessons)
        .replace("{base}", at.base)
        .replace("{round}", &at.round.to_string())
}

/// What the build chat is sent when the reviewer sends the task back.
const SEND_BACK_MESSAGE: &str = "The reviewer sent task {number} back. Fix every `open:` line in `## Review` of {task}/task.md, mark each `fixed:`, then set `stage: review` and stop.";

/// The agent of `role` for the task: its key, else `agent:`, else the project's choice
/// (`glint_tasks::roles::agent_for`), by its id in Glint.
pub(super) fn role_agent(
    entry: &TaskEntry,
    role: Role,
    settings: &glint_settings::settings::GlintSettings,
    cx: &App,
) -> Pick {
    let id = glint_tasks::roles::agent_for(
        &entry.task.file.fields,
        role,
        &super::work::role_defaults(settings),
    );
    pick_or_default(&id, settings, cx)
}

/// The agent or profile `id`. One this machine lacks (a task or a project file written on another
/// machine) runs with `glint.agent.defaultAgent`, as the role row says.
pub(super) fn pick_or_default(
    id: &str,
    settings: &glint_settings::settings::GlintSettings,
    cx: &App,
) -> Pick {
    agents::find_pick(id, cx)
        .or_else(|| agents::find_pick(settings.default_agent().as_str(), cx))
        .unwrap_or_else(|| Pick::agent(Agent::Claude))
}

/// Whether a chat's agent finished at least one turn and works no more.
fn finished_a_turn(view: &AgentView) -> bool {
    !view.is_working()
        && view
            .session()
            .thread()
            .entries()
            .iter()
            .any(|e| matches!(e.kind, glint_agent::thread::EntryKind::TurnEnd(_)))
}

impl Runner {
    /// Whether the runner is held (glint-shot's scenes, tests).
    pub(super) fn is_paused(&self) -> bool {
        self.paused
    }

    /// Forgets the chats and the state of a task that went away (a run closed because it changed
    /// nothing).
    pub(super) fn forget_task(&mut self, number: u32) {
        self.chats.remove(&number);
        self.review_chats.remove(&number);
        self.reviewed.remove(&number);
        self.notified.retain(|(n, _)| *n != number);
        self.failed.remove(&number);
        self.failed_off.remove(&number);
        self.fixes.forget(number);
        self.loops.forget(number);
    }

    /// Forgets why taking `number` failed: the person starts it again.
    pub(super) fn let_go_of_failure(&mut self, number: u32) {
        self.failed.remove(&number);
        self.failed_off.remove(&number);
    }

    /// The runner lets go of the chat of `number`, which is over.
    pub(super) fn end_chat_of(&mut self, number: u32, cx: &App) {
        if let Some(mut log) = self.chats.remove(&number).and_then(|chat| chat.document) {
            log.end(cx);
        }
    }

    /// A fresh runner that stays held when this one is (glint-shot's scenes, tests): what a
    /// change of the task folder leaves, since a number names another task there.
    pub(super) fn emptied(&self) -> Self {
        Self {
            paused: self.paused,
            ..Self::default()
        }
    }

    /// A merge waits for its pull request's checks.
    pub(super) fn waits_for_checks(&self) -> bool {
        self.merges.values().any(|m| *m == MergeProgress::WhenReady)
    }
}

/// Which Work host takes each folder's tasks: one runner per folder, across windows.
struct RunnerClaims<W> {
    by_folder: HashMap<PathBuf, Claim<W>>,
}

impl<W> Default for RunnerClaims<W> {
    fn default() -> Self {
        Self {
            by_folder: HashMap::new(),
        }
    }
}

impl<W: 'static> gpui_kit::Global for RunnerClaims<W> {}

/// A folder's runner: its window and its host.
struct Claim<W> {
    window: WeakEntity<W>,
    host: u64,
}

/// What the window asks of Work about agents that take tasks, and the gates.
pub trait WorkRunner: WorkWindow {
    /// The runner's tasks and their agents working now, and the limit: the status bar's
    /// "2 agents working · limit 2".
    fn agents_working(&self) -> (usize, usize) {
        self.work().runner.working
    }

    /// Shows where failed steps' fixers stand, as given, the runner held (glint-shot's scenes of a
    /// failed step). Call after `show_runner_state`.
    fn show_fix_notes(
        &mut self,
        fixes: HashMap<u32, glint_work_ui::FixNote>,
        cx: &mut Context<Self>,
    ) {
        self.work_mut().runner.paused = true;
        self.work_mut().snapshot.fixes = fixes;
        let settings = &self.work_settings(cx).glint;
        self.push_work_snapshot(settings, cx);
        self.sync_task_with(settings, cx);
        cx.notify();
    }

    /// Why taking each task failed, by task (tests).
    fn runner_failures(&self) -> &HashMap<u32, String> {
        &self.work().runner.failed
    }

    /// Holds the runner: it takes, writes and notifies nothing from now on. glint-shot's
    /// scenes draw tasks without starting agents.
    fn pause_runner(&mut self) {
        self.work_mut().runner.paused = true;
    }

    /// Shows the runner's notes, reviews and count as given, the runner held (glint-shot's scenes
    /// of the runner).
    fn show_runner_state(
        &mut self,
        runs: HashMap<u32, RunNote>,
        reviews: HashMap<u32, ReviewData>,
        working: (usize, usize),
        cx: &mut Context<Self>,
    ) {
        self.work_mut().runner.paused = true;
        self.work_mut().runner.working = working;
        self.work_mut().snapshot.runs = runs;
        self.work_mut().snapshot.reviews = reviews;
        let settings = &self.work_settings(cx).glint;
        self.push_work_snapshot(settings, cx);
        self.sync_task_with(settings, cx);
        cx.notify();
    }

    /// Shows what each task's loop does as given, the runner held (glint-shot's scenes of a loop).
    fn show_loops(&mut self, loops: HashMap<u32, glint_work_ui::LoopNote>, cx: &mut Context<Self>) {
        self.work_mut().runner.paused = true;
        self.work_mut().snapshot.loops = loops;
        let settings = &self.work_settings(cx).glint;
        self.push_work_snapshot(settings, cx);
        self.sync_task_with(settings, cx);
        cx.notify();
    }

    /// The chats the runner started for `task`: the plan chat, then the build chat (tests).
    fn runner_chats(&self, task: u32) -> Option<(Entity<AgentView>, bool)> {
        let chat = self.work().runner.chats.get(&task)?;
        Some((chat.view.upgrade()?, chat.build))
    }

    /// The reviewer chat of `task`'s current round (tests).
    fn reviewer_chat(&self, task: u32) -> Option<Entity<AgentView>> {
        self.work().runner.review_chats.get(&task)?.view.upgrade()
    }

    /// How many review rounds sent `task` back (tests).
    fn rounds_sent_back(&self, task: u32) -> u32 {
        self.rounds_of(task).sent_back
    }

    // ----- the gates -----

    /// Back to Research: `text` goes into the plan chat and `ready` is cleared; the plan
    /// agent goes on.
    fn back_to_research(&mut self, number: u32, text: &str, cx: &mut Context<Self>) {
        let settings = &self.work_settings(cx).glint;
        if self.work_folder_changed(settings, cx) {
            return;
        }
        if !self.send_to_task_chat(number, false, text, cx) {
            self.work_mut().runner.notes.insert(number, text.to_owned());
        }
        self.write_task_changes_with(number, vec![Change::Ready(false)], settings, cx);
    }

    /// Send Back to the Agent: `text` and the open findings go into the build chat, and the
    /// task returns to In Progress.
    fn send_back(&mut self, number: u32, text: &str, cx: &mut Context<Self>) {
        let settings = &self.work_settings(cx).glint;
        if self.work_folder_changed(settings, cx) {
            return;
        }
        let mut message = text.trim().to_owned();
        let open: Vec<ReviewFinding> = self
            .work()
            .snapshot
            .reviews
            .get(&number)
            .map(|r| r.findings.iter().filter(|f| f.open).cloned().collect())
            .unwrap_or_default();
        if !open.is_empty() {
            message.push_str("\n\nThe open findings of the review:\n");
            for finding in &open {
                message.push_str(&format!("- {}: {}\n", finding.place, finding.title));
            }
        }
        let looped = self.loop_on(number).is_some();
        if !looped && !self.send_to_task_chat(number, true, &message, cx) {
            self.work_mut().runner.notes.insert(number, message.clone());
        }
        self.work_mut().runner.reviewed.remove(&number);
        self.work_mut().runner.merges.remove(&number);
        // The owner's Send Back ends the reviewer's rounds: `reviewed` is cleared, and the next
        // review starts a new round 1.
        self.work_mut().runner.review_chats.remove(&number);
        self.work_mut().runner.sent_back.insert(number, None);
        self.set_rounds(number, None, cx);
        let mut changes = vec![Change::Stage(Stage::InProgress)];
        if self
            .work()
            .snapshot
            .task(number)
            .is_some_and(|t| t.task.file.fields.reviewed)
        {
            changes.push(Change::Remove("reviewed".into()));
        }
        if looped {
            self.send_back_to_loop(number, &message, changes, cx);
            return;
        }
        self.write_task_changes_with(number, changes, settings, cx);
    }

    /// Stop Task: the task's running turn and workflows stop (the reviewer's too) and its Autostart goes
    /// off.
    fn stop_task(&mut self, number: u32, cx: &mut Context<Self>) {
        if self.stop_check_now(number, cx) {
            return;
        }
        let runner = &self.work().runner;
        let mut views: Vec<Entity<AgentView>> =
            [runner.chats.get(&number), runner.review_chats.get(&number)]
                .into_iter()
                .flatten()
                .filter_map(|chat| chat.view.upgrade())
                .collect();
        views.extend(self.linked_chat(number, cx));
        self.stop_loop(number, cx);
        for view in views {
            view.update(cx, |view, cx| view.stop_work(cx));
        }
        self.write_task_changes(
            number,
            vec![Change::Field("autostart".into(), FieldValue::Bool(false))],
            cx,
        );
    }

    /// Start Task: Autostart on; the runner takes it now when a slot is free.
    fn start_task(&mut self, number: u32, cx: &mut Context<Self>) {
        // A failed step that runs again is a new round of its fixer.
        self.work_mut().runner.fixes.ran_again(number);
        self.work_mut().runner.let_go_of_failure(number);
        self.own_loop(number, cx);
        // The interrupt and the next Start can cross. Keep the running
        // chat alive until its last reply, then give the slot to the new one.
        let restarting = self
            .work()
            .snapshot
            .task(number)
            .is_some_and(|entry| !entry.task.file.fields.autostart);
        let runner = &mut self.work_mut().runner;
        for chats in [&mut runner.chats, &mut runner.review_chats] {
            if let Some(chat) = chats.get_mut(&number) {
                let busy = chat.view.upgrade().is_some_and(|view| {
                    matches!(
                        State::of(view.read(cx).activity()),
                        State::Working | State::NeedsYou
                    )
                });
                if busy {
                    chat.restart_when_idle |= restarting;
                } else if let Some(mut doc) = chats.remove(&number).and_then(|chat| chat.document) {
                    doc.end(cx);
                }
            }
        }
        self.write_task_changes(
            number,
            vec![Change::Field("autostart".into(), FieldValue::Bool(true))],
            cx,
        );
    }

    // ----- review and merge -----

    // ----- notifications -----

    /// Shows the task in the panel (a click on its notification).
    fn show_task(&mut self, number: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_tool(ToolId::Task, window, cx);
        // Picked against the tab in front, as a click in the list picks it: with no tab
        // named, the next sync took any tab in front (the board, a file) for another one
        // and the panel said the tab is not part of a task.
        self.work_mut().picked = Some((number, self.front_item_id(cx)));
        self.sync_task(cx);
    }
}

impl<W: WorkWindow> WorkRunner for W {}

/// What Work's own files share of agents that take tasks, and the gates.
pub(super) trait WorkRunnerParts: WorkWindow {
    /// Whether this host's runner is the one that takes `root`'s tasks now: no other window's
    /// does.
    fn claims_runner(&mut self, root: &Path, cx: &mut Context<Self>) -> bool {
        let host = self.work().id;
        let this = cx.entity_id();
        let other = cx
            .default_global::<RunnerClaims<Self>>()
            .by_folder
            .get(root)
            .filter(|claim| claim.host != host && claim.window.entity_id() != this)
            .map(|claim| (claim.window.clone(), claim.host));
        if let Some((window, theirs)) = other
            && window
                .upgrade()
                .is_some_and(|window| window.read(cx).work().id == theirs)
        {
            return false;
        }
        let claim = Claim {
            window: cx.entity().downgrade(),
            host,
        };
        cx.default_global::<RunnerClaims<Self>>()
            .by_folder
            .insert(root.to_path_buf(), claim);
        true
    }

    /// Asks the runner to look again, once, after what changed now has settled.
    fn run_queue(&mut self, cx: &mut Context<Self>) {
        if self.work().runner.queued_pass || !self.work().started {
            return;
        }
        self.work_mut().runner.queued_pass = true;
        let work_id = self.work().id;
        cx.spawn(async move |this, cx| {
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    this.work_mut().runner.queued_pass = false;
                    this.runner_pass(cx);
                })
            })
            .ok();
        })
        .detach();
    }

    fn runner_pass(&mut self, cx: &mut Context<Self>) {
        if self.work().runner.paused || !self.work().read_once {
            return;
        }
        let Some(root) = self.work_root(cx) else {
            return;
        };
        // Another window's runner takes this folder's tasks: this one only shows them.
        if !self.claims_runner(&root, cx) {
            if self.work().runner.gates != 0 {
                self.work_mut().runner.gates = 0;
                chats_list::set_task_gates(cx.entity_id().as_u64(), self.work().runner.gates, cx);
            }
            places::set_task_places(cx.entity_id().as_u64(), HashMap::new(), cx);
            self.work_mut().runner.cleanup.not_ours();
            self.work_mut().runner.loops.clear();
            return;
        }
        let project_settings = self.work_settings(cx);
        let settings = &project_settings.glint;
        if self.work_folder_changed(settings, cx) {
            return;
        }
        self.link_runner_chats(cx);
        self.link_worktree_chats(cx);
        self.end_gone_sessions(cx);
        self.settle_moves();
        self.watch_machines(settings, cx);
        let rows = self.work_chats(cx);
        let links = self.chat_links();
        let tasks = self.work().snapshot.tasks.clone();
        self.clean_up_done(&tasks, &project_settings, cx);
        self.finish_there(&tasks, settings, cx);
        self.loops_pass(&tasks, cx);
        // Runs of a template that changed nothing close instead of their review.
        let held = self.hold_empty_runs(&tasks, cx);
        // The task's open chats, by task: whether one works, waits for the person, or is open.
        let mut open: HashMap<u32, Vec<State>> = HashMap::new();
        for row in &rows {
            if let (Some(state), Some(task)) = (row.state, links.task_of_row(row)) {
                open.entry(task).or_default().push(state);
            }
        }
        let runner_state = |runner: &super::work::WorkHost, number: u32, cx: &Context<Self>| {
            runner
                .runner
                .chats
                .get(&number)
                .and_then(|chat| chat.view.upgrade())
                .map(|view| State::of(view.read(cx).activity()))
        };

        // The reviewer's rounds: a reviewer that set `stage: in-progress` sent the task back; a
        // task that left review otherwise ends its rounds.
        let reviewer_on = settings.work_reviewer;
        let read = self.work().reads;
        self.work_mut()
            .runner
            .sent_back
            .retain(|_, shown| shown.is_none_or(|at| read < at));
        let round_limit = settings.work_review_rounds.max(1);
        for entry in &tasks {
            let number = entry.number();
            match entry.stage() {
                Stage::InProgress if self.work().runner.review_chats.contains_key(&number) => {
                    self.sent_back_by_reviewer(entry, settings, cx);
                }
                Stage::Review | Stage::InProgress => {}
                _ => {
                    self.work_mut().runner.review_chats.remove(&number);
                    self.set_rounds(number, None, cx);
                }
            }
        }

        // A reviewer that finished its turn: the tasks are read once more before it counts
        // as one that stopped without deciding.
        let reads = self.work().reads;
        let mut read_again = false;
        let unread = self.unread_turns();
        for (number, chat) in &mut self.work_mut().runner.review_chats {
            if chat.finished_at.is_none()
                && !unread.contains(number)
                && chat
                    .view
                    .upgrade()
                    .is_some_and(|view| finished_a_turn(view.read(cx)))
            {
                chat.finished_at = Some(reads);
                read_again = true;
            }
        }
        if read_again {
            self.read_work_with(settings, cx);
        }

        // The gates: notify once as a task reaches one, and count them.
        let mut gates: Vec<(u32, Gate)> = Vec::new();
        for entry in &tasks {
            let fields = &entry.task.file.fields;
            let number = entry.number();
            // A template never reaches a gate; a run held for closing has no review.
            if entry.is_template() || held.contains(&number) {
                continue;
            }
            if self.work().runner.failed.contains_key(&number) {
                gates.push((number, Gate::Failed));
            } else if Self::loop_stop_words(entry, glint_ui::locale(cx)).is_some() {
                gates.push((number, Gate::Loop));
            } else if fields.stage == Stage::Plan && fields.ready && entry.writable() {
                gates.push((number, Gate::Plan));
            } else if fields.stage == Stage::Review
                && entry.writable()
                && !entry.task.merged
                && (!reviewer_on || self.review_needs_owner(entry, round_limit, cx))
            {
                gates.push((number, Gate::Review));
            }
        }
        let current: HashSet<(u32, Gate)> = gates.iter().copied().collect();
        self.work_mut()
            .runner
            .notified
            .retain(|gate| current.contains(gate));
        for (number, gate) in &gates {
            if self.work_mut().runner.notified.insert((*number, *gate)) {
                self.notify_gate(*number, *gate, cx);
            }
            // With the reviewer, the pull request waits for its approval.
            let approved = !reviewer_on
                || self
                    .work()
                    .snapshot
                    .task(*number)
                    .is_some_and(|t| t.task.file.fields.reviewed);
            if *gate == Gate::Review && approved && self.work_mut().runner.reviewed.insert(*number)
            {
                self.start_review(*number, settings, cx);
            }
        }
        self.work_mut().runner.gates = gates.len();
        chats_list::set_task_gates(cx.entity_id().as_u64(), self.work().runner.gates, cx);

        // A failed take turns Autostart off in its file a moment later. Until that write is read,
        // the failure alone keeps the task from being taken again (and its fixer from hearing of
        // the same failure twice); once read, Autostart on again is the person's and the task may
        // go.
        for entry in &tasks {
            let number = entry.number();
            if !self.work().runner.failed.contains_key(&number) {
                continue;
            }
            if !entry.task.file.fields.autostart {
                self.work_mut().runner.failed_off.insert(number);
            } else if self.work_mut().runner.failed_off.remove(&number) {
                self.work_mut().runner.failed.remove(&number);
            }
        }
        let held_by_failure = |runner: &Runner, number: u32| {
            runner.failed.contains_key(&number) && !runner.failed_off.contains(&number)
        };
        // The queue, in the board's order: Plan's cards, then In Progress's.
        let places = self.work_places();
        let at_gate = |number: u32| current.iter().any(|(n, _)| *n == number);
        let mut candidates = Vec::new();
        let mut working = 0;
        // The slots held on each machine: `local` is this one.
        // Ordinary chats on another machine take its slots too, as other windows' tasks do.
        let me = Some(cx.entity_id().as_u64());
        let mut used: HashMap<String, usize> = (settings.machines.iter())
            .map(|machine| (machine.id.clone(), places::taken_on(&machine.id, me, cx)))
            .collect();
        // The tasks that hold them, with each task's machine.
        let mut held_by: Vec<(u32, String)> = Vec::new();
        for stage in [Stage::Plan, Stage::InProgress] {
            let numbers: Vec<u32> = tasks
                .iter()
                .filter(|t| t.stage() == stage && t.writable())
                .map(TaskEntry::number)
                .collect();
            for number in glint_work_ui::board::order_in(stage, &numbers, &places) {
                let Some(entry) = tasks.iter().find(|t| t.number() == number) else {
                    continue;
                };
                let fields = &entry.task.file.fields;
                let own = self.work().runner.chats.get(&number);
                let own_state = runner_state(self.work(), number, cx);
                // The runner's chat for this stage: the plan chat in Plan, the build chat in
                // In Progress. A plan chat left open does not keep the build from starting.
                let own_here = own_state.is_some()
                    && own.is_some_and(|chat| chat.build == (stage == Stage::InProgress));
                let linked = open.get(&number).cloned().unwrap_or_default();
                let linked_busy = linked
                    .iter()
                    .any(|s| matches!(s, State::Working | State::NeedsYou));
                let busy =
                    matches!(own_state, Some(State::Working | State::NeedsYou)) || linked_busy;
                let taking = self.work().runner.taking.contains_key(&number);
                // A loop goes on by itself between its chats, and only when the person started it
                // in this run of Glint. An old round's idle chat holds nothing.
                let in_rounds = glint_work_ui::rounds::decides(entry);
                let round = self.work().runner.loops.goes(number);
                let autostart = fields.autostart
                    && (!in_rounds
                        || (self.loop_goes(entry, cx) && !self.work().runner.loops.ending(number)));
                let holds_slot = autostart
                    && !at_gate(number)
                    && if in_rounds {
                        taking || round
                    } else {
                        taking || own_here || (own.is_none() && linked_busy)
                    };
                // The status bar counts what the queue counts: the slots held.
                if holds_slot || (busy && !at_gate(number)) {
                    working += 1;
                    let machine = self.machine_for(entry);
                    held_by.push((number, machine.clone()));
                    *used.entry(machine).or_default() += 1;
                }
                candidates.push(Candidate {
                    number,
                    stage,
                    ready: fields.ready,
                    autostart: autostart && !held_by_failure(&self.work().runner, number),
                    after: fields.after.clone(),
                    owns: fields.owns.clone(),
                    merged: entry.task.merged,
                    live_chat: if in_rounds {
                        taking || round || busy
                    } else {
                        own_here || linked_busy || taking
                    },
                    holds_slot,
                });
            }
        }
        let done: HashSet<u32> = tasks
            .iter()
            .filter(|t| t.stage() == Stage::Done)
            .map(TaskEntry::number)
            .collect();
        // Every machine's limit, summed; with only this one, `maxAgents`.
        let limit = self.machines_limit(settings);
        let mut runs: HashMap<u32, RunNote> = HashMap::new();
        // Reviewers first: a review is the nearest to done. Each holds a slot.
        let mut review_slots = 0;
        if reviewer_on {
            let numbers: Vec<u32> = tasks
                .iter()
                .filter(|t| {
                    t.stage() == Stage::Review
                        && t.writable()
                        && !t.task.merged
                        && !t.task.file.fields.reviewed
                        && !held.contains(&t.number())
                })
                .map(TaskEntry::number)
                .collect();
            let mut to_start = Vec::new();
            for number in glint_work_ui::board::order_in(Stage::Review, &numbers, &places) {
                let Some(entry) = tasks.iter().find(|t| t.number() == number) else {
                    continue;
                };
                let sent_back = self.rounds_of(number).sent_back;
                if sent_back >= round_limit {
                    runs.insert(number, RunNote::OutOfRounds(sent_back));
                    continue;
                }
                let machine = self.machine_for(entry);
                if self.work().runner.opening_review.contains_key(&number) {
                    review_slots += 1;
                    held_by.push((number, machine.clone()));
                    *used.entry(machine).or_default() += 1;
                    continue;
                }
                match self
                    .work()
                    .runner
                    .review_chats
                    .get(&number)
                    .and_then(|chat| chat.view.upgrade())
                {
                    Some(view) => {
                        if matches!(
                            State::of(view.read(cx).activity()),
                            State::Working | State::NeedsYou
                        ) {
                            review_slots += 1;
                            held_by.push((number, machine.clone()));
                            *used.entry(machine).or_default() += 1;
                        }
                    }
                    // Its worktree is being made again: never a review in the main checkout
                    // meanwhile.
                    None if self.work().runner.taking.contains_key(&number) => {}
                    // The person sent it back, which the tasks do not say yet.
                    None if self.work().runner.sent_back.contains_key(&number) => {}
                    None if entry.task.file.fields.autostart => to_start.push(number),
                    None => {}
                }
            }
            for number in to_start {
                let Some(entry) = tasks.iter().find(|t| t.number() == number) else {
                    continue;
                };
                if working + review_slots < limit
                    && self.reviewer_slot(entry, &mut used, settings, cx)
                {
                    review_slots += 1;
                    held_by.push((number, self.machine_for(entry)));
                    self.open_review_chat(number, cx);
                } else {
                    runs.insert(number, RunNote::Queued(Wait::Limit(limit)));
                }
            }
            working += review_slots;
        }
        for (number, decision) in plan(&candidates, &done, limit.saturating_sub(review_slots)) {
            match decision {
                Decision::Start => {
                    // The worktree a reopened task had is still going.
                    if self.work().runner.cleanup.is_removing(number) {
                        continue;
                    }
                    let Some(entry) = tasks.iter().find(|t| t.number() == number) else {
                        continue;
                    };
                    if let Some(spot) = self.spot_for(entry, &mut used, &mut runs, settings, cx) {
                        self.take_task(number, spot, &project_settings, cx);
                        held_by.push((number, self.machine_for(entry)));
                    }
                }
                // The reviewers' slots are part of the one limit the card names.
                Decision::Queued(Wait::Limit(_)) => {
                    runs.insert(number, RunNote::Queued(Wait::Limit(limit)));
                }
                Decision::Queued(wait) => {
                    runs.insert(number, RunNote::Queued(wait));
                }
            }
        }
        // A task the reviewer sent back says so on its card while its builder works.
        for entry in tasks.iter().filter(|t| t.stage() == Stage::InProgress) {
            let sent_back = self.rounds_of(entry.number()).sent_back;
            if sent_back > 0 {
                runs.entry(entry.number())
                    .or_insert(RunNote::SentBack(sent_back));
            }
        }
        // Stopped: Autostart off on a task an agent had taken, not at a gate.
        for candidate in &candidates {
            let entry = tasks.iter().find(|t| t.number() == candidate.number);
            let taken = entry.is_some_and(|e| e.task.file.fields.branch.is_some());
            if !candidate.autostart && taken && !at_gate(candidate.number) {
                runs.insert(candidate.number, RunNote::Stopped);
            }
        }
        // The fixers asked for these retries.
        let mut retries = Vec::new();
        for entry in &tasks {
            if let Some(doc) = &entry.task.file.document {
                if doc["run"]["retry"] == true && entry.writable() {
                    retries.push(entry.number());
                }
                if entry.task.file.fields.autostart || entry.stage() == Stage::Done {
                    continue;
                }
                if let Some(failure) = glint_tasks::fix::Failure::from_value(&doc["run"]["failed"])
                {
                    runs.insert(entry.number(), RunNote::Failed(failure.summary()));
                } else if doc["run"]["stopped"] == true {
                    runs.insert(entry.number(), RunNote::Stopped);
                }
            }
        }
        self.note_lost_machines(&tasks, &mut runs, settings, cx);
        for (number, why) in &self.work().runner.failed {
            runs.insert(*number, RunNote::Failed(why.clone()));
        }
        let mut fixes = HashMap::new();
        self.fix_notes(&retries, &mut runs, &mut fixes, cx);
        let reviews = self.review_data(&tasks, settings, cx);
        let working = (working, limit);
        let roles = self.role_chats();
        let roles_config = Self::roles_config(settings);
        // Where each task's agent is and how busy each machine is.
        self.work_mut().runner.machines.used = used;
        self.work_mut().runner.machines.held_by = held_by;
        self.say_places(cx);
        if let Some(dialog) = self.new_task_dialog().cloned() {
            let auto = self.auto_for_a_new_task(settings);
            dialog.update(cx, |dialog, cx| dialog.set_auto(auto, cx));
        }
        let machine_counts = self.machine_counts(settings, cx);
        let away = self.work().runner.machines.away.clone();
        let moves = self.work().runner.machines.moves_failed.clone();
        let stay: HashMap<u32, String> = if machine_counts.is_empty() {
            HashMap::new()
        } else {
            tasks
                .iter()
                .filter_map(|t| Some((t.number(), self.move_refused(t.number(), cx)?)))
                .collect()
        };
        let worktrees = self.worktree_notes(&tasks, settings);
        let loops = self.loop_notes(&tasks, cx);
        let changed = self.work().snapshot.agent_limit != limit
            || self.work().snapshot.loops != loops
            || self.work().snapshot.worktrees != worktrees
            || self.work().snapshot.machines != machine_counts
            || self.work().snapshot.away != away
            || self.work().snapshot.moves != moves
            || self.work().snapshot.stay != stay
            || self.work().snapshot.agents_working != working.0
            || self.work().snapshot.runs != runs
            || self.work().snapshot.fixes != fixes
            || self.work().snapshot.reviews != reviews
            || self.work().snapshot.roles != roles
            || self.work().snapshot.roles_config != roles_config;
        if self.work().runner.working != working {
            self.work_mut().runner.working = working;
            cx.notify();
        }
        if changed {
            self.work_mut().snapshot.agent_limit = limit;
            self.work_mut().snapshot.agents_working = working.0;
            self.work_mut().snapshot.runs = runs;
            self.work_mut().snapshot.fixes = fixes;
            self.work_mut().snapshot.reviews = reviews;
            self.work_mut().snapshot.roles = roles;
            self.work_mut().snapshot.roles_config = roles_config;
            self.work_mut().snapshot.machines = machine_counts;
            self.work_mut().snapshot.away = away;
            self.work_mut().snapshot.moves = moves;
            self.work_mut().snapshot.stay = stay;
            self.work_mut().snapshot.worktrees = worktrees;
            self.work_mut().snapshot.loops = loops;
            self.push_work_snapshot(settings, cx);
            self.sync_task_with(settings, cx);
        }
        self.merge_when_ready(&project_settings, cx);
        self.schedule_pass(cx);
    }

    fn link_worktree_chats(&mut self, cx: &mut Context<Self>) {
        let Some(registry) = chats_list::chats_read(cx) else {
            return;
        };
        let mut live = HashSet::new();
        let work = self.work_mut();
        let runner = &mut work.runner;

        for view in registry.live() {
            let id = view.entity_id();
            live.insert(id);
            if runner
                .chats
                .values()
                .chain(runner.review_chats.values())
                .any(|c| c.view.entity_id() == id)
                || runner.fixes.has_chat(id)
            {
                continue;
            }
            let chat = view.read(cx);
            // A chat another started is shown under that one, and is no chat of the task's own.
            if chat.is_child() {
                continue;
            }
            let Some(tree) = chat.chat_worktree() else {
                continue;
            };
            let Some(entry) = work.snapshot.tasks.iter().find(|t| {
                t.is_json()
                    && t.branch
                        .as_ref()
                        .and_then(|b| b.worktree.as_ref())
                        .is_some_and(|path| {
                            path == &tree.path
                                || path.canonicalize().is_ok_and(|p| {
                                    tree.path.canonicalize().is_ok_and(|other| other == p)
                                })
                        })
            }) else {
                continue;
            };
            let Some(dir) = entry.folder.as_ref() else {
                continue;
            };
            let snap = chats_list::Snapshot::of(chat, cx);
            if snap.blank {
                continue;
            }
            let agent = snap.agent.as_str();
            let profile = chat.profile().map(|p| p.id.clone());
            if let std::collections::hash_map::Entry::Vacant(slot) = runner.manual.entry(id) {
                if let Some(session) = &snap.session
                    && entry
                        .task
                        .file
                        .document
                        .as_ref()
                        .is_some_and(|v| glint_tasks::json::is_unlinked(v, agent, session))
                {
                    continue;
                }
                if let Some(session) = &snap.session
                    && work
                        .links
                        .as_ref()
                        .and_then(|l| l.task_of(agent, session))
                        .is_some()
                {
                    continue;
                }
                let meta = serde_json::json!({"agent":agent,"folder":tree.path,"title":snap.title,"profile":profile,"session":snap.session});
                slot.insert((
                    ChatLog::start(dir.clone(), meta, None, cx),
                    snap.session.clone().map(|s| (s, profile.clone())),
                ));
            }
            if let Some((log, known)) = runner.manual.get_mut(&id)
                && let Some(session) = snap.session
                && let now = Some((session.clone(), profile.clone()))
                && *known != now
            {
                log.session(agent.into(), session, profile, cx);
                *known = now;
            }
        }
        runner.manual.retain(|id, (log, _)| {
            if live.contains(id) {
                return true;
            }
            log.end(cx);
            false
        });
    }

    /// Links each chat the runner started to its task, once its agent gave it a session, and
    /// records it as its role's latest chat; forgets the ones that were closed.
    fn link_runner_chats(&mut self, cx: &mut Context<Self>) {
        let mut to_link = Vec::new();
        let unread = self.unread_turns();
        let work = self.work_mut();
        let snapshot = &work.snapshot;
        let runner = &mut work.runner;
        for (chats, review) in [(&mut runner.chats, false), (&mut runner.review_chats, true)] {
            chats.retain(|number, chat| {
                let Some(view) = chat.view.upgrade() else {
                    if let Some(mut doc) = chat.document.take() {
                        doc.end(cx);
                    }
                    return false;
                };
                if chat.restart_when_idle
                    && !matches!(
                        State::of(view.read(cx).activity()),
                        State::Working | State::NeedsYou
                    )
                {
                    if let Some(mut doc) = chat.document.take() {
                        doc.end(cx);
                    }
                    return false;
                }
                // Once its task left the chat's stage and its agent stopped, the chat lives
                // only as long as a tab shows it, as any other chat does.
                if chat.hold.is_some() {
                    let stage = if review {
                        Stage::Review
                    } else if chat.build {
                        Stage::InProgress
                    } else {
                        Stage::Plan
                    };
                    let moved_on = snapshot.task(*number).is_none_or(|t| t.stage() != stage);
                    if moved_on && !view.read(cx).is_working() {
                        chat.hold = None;
                    }
                }
                if let Some(doc) = &mut chat.document {
                    let snap = chats_list::Snapshot::of(view.read(cx), cx);
                    let profile = view.read(cx).profile().map(|p| p.id.clone());
                    if let Some(session) = snap.session
                        && let now = Some((session.clone(), profile.clone()))
                        && chat.linked != now
                    {
                        doc.session(snap.agent.as_str().into(), session, profile, cx);
                        chat.linked = now;
                    }
                    let thread = view.read(cx).session().thread();
                    if view.read(cx).is_working() {
                        chat.turn_recorded = false;
                    } else if !chat.turn_recorded
                        && finished_a_turn(view.read(cx))
                        && !unread.contains(number)
                    {
                        chat.turn_recorded = true;
                        let text = thread
                            .entries()
                            .iter()
                            .rev()
                            .find_map(|e| match &e.kind {
                                glint_agent::thread::EntryKind::Text { text, .. } => {
                                    text.trim().lines().next_back().map(|line| {
                                        let start = line.char_indices().rev().find(|(i, c)| {
                                            matches!(c, '.' | '!' | '?' | '…')
                                                && line[i + c.len_utf8()..]
                                                    .starts_with(char::is_whitespace)
                                        });
                                        start.map_or(line, |(i, c)| {
                                            line[i + c.len_utf8()..].trim_start()
                                        })
                                    })
                                }
                                _ => None,
                            })
                            .unwrap_or_default()
                            .to_owned();

                        let stage = if review {
                            Stage::Review
                        } else if chat.build {
                            Stage::InProgress
                        } else {
                            Stage::Plan
                        };
                        doc.write(cx, move |dir, id| {
                            glint_tasks::json::update(dir, |v| {
                                if v["stage"] == stage.as_str()
                                    && let Some(chat) = v["chats"]
                                        .as_array_mut()
                                        .and_then(|cs| cs.iter_mut().find(|c| c["id"] == id))
                                {
                                    chat["stopped_at"] = serde_json::json!(stage);
                                    chat["last_sentence"] = serde_json::json!(text);
                                }
                                Ok(())
                            })?;
                            Ok(id.into())
                        });
                    }
                    return true;
                }
                {
                    let snapshot = chats_list::Snapshot::of(view.read(cx), cx);
                    if let Some(session) = snapshot.session {
                        // The machine's links name no profile: only a new session is new.
                        if chat
                            .linked
                            .as_ref()
                            .is_some_and(|(known, _)| *known == session)
                        {
                            return true;
                        }
                        chat.linked = Some((session.clone(), None));
                        let role = match (review, chat.build) {
                            (true, _) => Role::Review,
                            (false, true) => Role::Build,
                            (false, false) => Role::Plan,
                        };
                        to_link.push((
                            (snapshot.agent.as_str().to_owned(), session),
                            *number,
                            role,
                        ));
                    }
                }
                true
            });
        }
        if let Some(links) = self.work_mut().links.as_mut() {
            // The role goes with the link, so a restart still knows the reviewer's chat.
            for ((agent, session), number, role) in to_link {
                if let Err(err) = links.link_as(&agent, &session, number, Some(role)) {
                    log::warn!("work: could not link a task's chat: {err}");
                }
            }
        }
    }

    /// Each task's role chats as the panel shows them, with the rounds sent back.
    fn role_chats(&self) -> HashMap<u32, RoleChats> {
        let mut out: HashMap<u32, RoleChats> = HashMap::new();
        let Some(links) = &self.work().links else {
            return out;
        };
        // Oldest link first: the latest chat of each role wins.
        for link in links.all() {
            if let Some(role) = links.role_of(&link.agent, &link.session) {
                out.entry(link.task)
                    .or_default()
                    .set(role, (link.agent.clone(), link.session.clone()));
            }
        }
        for entry in &self.work().snapshot.tasks {
            let sent_back = self.rounds_of(entry.number()).sent_back;
            if sent_back > 0 {
                out.entry(entry.number()).or_default().sent_back = sent_back;
            }
        }
        out
    }

    /// The review rounds that sent `number` back, as the machine's links keep them.
    fn rounds_of(&self, number: u32) -> ReviewRounds {
        self.known_rounds(number).cloned().unwrap_or(ReviewRounds {
            task: number,
            ..Default::default()
        })
    }

    /// The task's review rounds: the ones on their way to the file, else the ones read from it.
    fn known_rounds(&self, number: u32) -> Option<&ReviewRounds> {
        match self.work().runner.rounds.get(&number) {
            Some((_, rounds)) => rounds.as_ref(),
            None => self.work().links.as_ref()?.rounds(number),
        }
    }

    /// Keeps the task's review rounds (`None` forgets them) in the machine's links. They count
    /// at once; the write waits in the background, since another program may hold the task's
    /// lock for seconds. Rounds that could not be written stay the window's until it closes:
    /// the limit holds either way.
    fn set_rounds(&mut self, number: u32, rounds: Option<ReviewRounds>, cx: &mut Context<Self>) {
        if self.work().links.is_none() || self.known_rounds(number) == rounds.as_ref() {
            return;
        }
        let runner = &mut self.work_mut().runner;
        runner.rounds_set += 1;
        let set = runner.rounds_set;
        runner.rounds.insert(number, (set, rounds.clone()));
        self.queue_links_write(
            move |links| links.set_rounds(number, rounds),
            move |this, result, _| match result {
                // Later rounds of the same task may be behind this write in the queue.
                Ok(()) => {
                    let rounds = &mut this.work_mut().runner.rounds;
                    if rounds.get(&number).is_some_and(|(last, _)| *last == set) {
                        rounds.remove(&number);
                    }
                }
                Err(err) => {
                    log::warn!("work: could not keep task {number}'s review rounds: {err}");
                }
            },
            cx,
        );
    }

    /// Whether a task in review waits for the owner with the reviewer on: approved, out of
    /// rounds, or its reviewer finished a turn without deciding.
    fn review_needs_owner(&self, entry: &TaskEntry, round_limit: u32, cx: &Context<Self>) -> bool {
        let number = entry.number();
        // Approved, or no reviewer will start (Autostart off): the owner's.
        if entry.task.file.fields.reviewed
            || (!entry.task.file.fields.autostart
                && !self.work().runner.review_chats.contains_key(&number))
        {
            return true;
        }
        let sent_back = self.rounds_of(number).sent_back;
        if sent_back >= round_limit {
            return true;
        }
        self.work()
            .runner
            .review_chats
            .get(&number)
            .is_some_and(|chat| {
                chat.finished_at.is_some_and(|at| self.work().reads > at)
                    && chat
                        .view
                        .upgrade()
                        .is_some_and(|view| finished_a_turn(view.read(cx)))
            })
    }

    /// The reviewer set `stage: in-progress`: the round counts, and the build chat (a new one
    /// when it is gone) is told to fix the open lines.
    fn sent_back_by_reviewer(
        &mut self,
        entry: &TaskEntry,
        settings: &glint_settings::settings::GlintSettings,
        cx: &mut Context<Self>,
    ) {
        let number = entry.number();
        if self
            .work_mut()
            .runner
            .review_chats
            .remove(&number)
            .is_none()
        {
            return;
        }
        let open: Vec<String> = glint_tasks::roles::findings(&entry.task.file)
            .into_iter()
            .filter(|f| f.state == glint_tasks::roles::FindingState::Open)
            .map(|f| f.text)
            .collect();
        let mut rounds = self.rounds_of(number);
        rounds.sent_back += 1;
        rounds.sent_open.extend(open);
        let round = rounds.sent_back;
        self.set_rounds(number, Some(rounds), cx);
        // The next round of a loop reads the open findings itself.
        if glint_work_ui::rounds::decides(entry) {
            return;
        }
        let message = self.fill_for(entry,if entry.is_json(){r#"The reviewer sent task {number} back. Run `"$GLINT" task show`, fix each open finding, record it with `"$GLINT" task finding fixed "text"`, then run `"$GLINT" task status review` and stop."#}else{SEND_BACK_MESSAGE}, round, settings);
        if !self.send_to_task_chat(number, true, &message, cx) {
            self.work_mut().runner.notes.insert(number, message);
        }
    }

    /// `template` filled in for `entry`, in round `round`.
    fn fill_for(
        &self,
        entry: &TaskEntry,
        template: &str,
        round: u32,
        settings: &glint_settings::settings::GlintSettings,
    ) -> String {
        use glint_settings::settings::{WORK_BUILD_PROMPT, WORK_PLAN_PROMPT, WORK_REVIEW_PROMPT};
        let built_in =
            [WORK_PLAN_PROMPT, WORK_BUILD_PROMPT, WORK_REVIEW_PROMPT].contains(&template);
        let there = matches!(entry.task.live, Place::Machine { .. })
            || self.machine_for(entry) != glint_settings::settings::LOCAL_MACHINE;
        let template = if entry.is_json() {
            template
        } else if there {
            // The legacy remote runner has a checkout-relative Markdown copy and
            // cannot resolve the host's executable or its main checkout.
            match template {
                WORK_PLAN_PROMPT => {
                    "Read {lessons} first if it exists. Read {task}/task.md. Write research.md and spec.md in {task}. List steps in {task}/task.md and set ready: true there when ready for approval."
                }
                WORK_BUILD_PROMPT => {
                    "Read {lessons} first if it exists. Do task {number} in {task}. Implement {task}/spec.md and run the checks. Record decisions and pain points in {task}/task.md. After the checks and commit, set stage: review there."
                }
                WORK_REVIEW_PROMPT => {
                    "Review task {number} in {task} with a fresh eye. Read {lessons} and {task}/spec.md. Check git diff {base}...HEAD. Run the checks and record findings in {task}/task.md. Set stage: in-progress for outstanding fixes, otherwise set reviewed: true."
                }
                _ => template,
            }
        } else {
            match template {
                WORK_PLAN_PROMPT => {
                    r#"Read {lessons} first if it exists. Read {task} with `"$GLINT" task show`. Write research.md and spec.md in $GLINT_TASK. List steps in $GLINT_TASK/task.md and set ready: true there when ready for approval."#
                }
                WORK_BUILD_PROMPT => {
                    r#"Read {lessons} first if it exists. Do task {number} in {task}. Run `"$GLINT" task show` and implement {spec}. Test first, record decisions and pain points in $GLINT_TASK/task.md. After the checks and commit, set stage: review there."#
                }
                WORK_REVIEW_PROMPT => {
                    r#"Read {lessons} first if it exists. Review task {number} in {task} with a fresh eye. Run `"$GLINT" task show` and review {spec} against git diff {base}...HEAD. Run the checks. Record findings in $GLINT_TASK/task.md. Set stage: in-progress there for outstanding fixes, otherwise set reviewed: true."#
                }
                _ => template,
            }
        };
        // The copy the agent works with on another machine.
        let copy = self
            .work()
            .runner
            .machines
            .placed
            .get(&entry.task.name)
            .filter(|_| there && entry.is_json())
            .map(|(placed, _)| move |below: &str| placed.in_copy(below));
        let in_copy = |below: &str| copy.as_ref().and_then(|path| path(below));
        let folder = self.work().snapshot.folder.join(&entry.task.name);
        // A Markdown task that git does not have is not in the agent's worktree, so a path from
        // there would name nothing. A text that names the task's files ({task}/task.md in the
        // project's own prompt, or on a send-back) gets the folder they are in. The built-in
        // prompts take the files from $GLINT_TASK, and {task} is only the task's name there.
        let away = !there
            && !built_in
            && entry.folder.as_ref().is_some_and(|folder| {
                !entry
                    .branch
                    .as_ref()
                    .and_then(|b| b.worktree.as_ref())
                    .is_some_and(|tree| folder.starts_with(tree))
            });
        let task_path = if let Some(copy) = in_copy("") {
            copy
        } else if entry.is_json() || away {
            entry
                .folder
                .as_deref()
                .unwrap_or(&folder)
                .display()
                .to_string()
        } else {
            glint_tasks_path(&folder)
        };
        let spec = entry
            .task
            .file
            .fields
            .spec
            .clone()
            .map(|p| {
                if entry.is_json() {
                    // A versioned spec belongs to the agent's checkout, where
                    // the planner committed it, even before it reaches main.
                    let dir = entry.folder.as_deref().unwrap_or(&folder);
                    entry
                        .checkout
                        .as_deref()
                        .and_then(|root| {
                            glint_tasks::json::project_spec(dir, root, Path::new(&p))
                                .map(glint_tasks_path)
                        })
                        .or_else(|| in_copy(&p))
                        .unwrap_or_else(|| Path::new(&task_path).join(&p).display().to_string())
                } else {
                    p
                }
            })
            .unwrap_or_else(|| match (in_copy("spec.md"), &entry.folder) {
                (Some(spec), _) => spec,
                (None, Some(dir)) => dir.join("spec.md").display().to_string(),
                (None, None) => format!("{task_path}/spec.md"),
            });
        let base = entry
            .branch
            .as_ref()
            .and_then(|b| b.base.clone())
            .unwrap_or_else(|| "main".to_owned());
        // The clone there has the base only as `origin` has it.
        let base = if in_copy("").is_some() && !base.starts_with("origin/") {
            format!("origin/{base}")
        } else {
            base
        };
        // The lessons beside the tasks: in `tasks/` while a project's tasks are still there.
        let mut placed = glint_tasks::Config::new(&settings.work_folder, &[])
            .with_lessons(&settings.work_lessons);
        if self.work().legacy {
            placed = glint_tasks::place::legacy(placed);
        }
        let lessons = placed.lessons.to_string_lossy().into_owned();
        fill(
            template,
            &Filled {
                task: &task_path,
                number: entry.number(),
                title: &entry.task.title,
                spec: &spec,
                lessons: &lessons,
                base: &base,
                round,
            },
        )
    }

    /// Opens the reviewer chat of the task's next round, in its worktree, once the window can
    /// take it.
    fn open_review_chat(&mut self, number: u32, cx: &mut Context<Self>) {
        let Some(handle) = self.work().window else {
            return;
        };
        let work_id = self.work().id;
        let task = cx.spawn(async move |this, cx| {
            cx.update_window(handle, |_, window, cx| {
                this.update(cx, |this, cx| {
                    this.with_work(work_id, cx, |this, cx| {
                        this.work_mut().runner.opening_review.remove(&number);
                        this.start_reviewer(number, window, cx);
                        this.run_queue(cx);
                    })
                })
                .ok();
            })
            .ok();
        });
        self.work_mut().runner.opening_review.insert(number, task);
    }

    /// Starts the reviewer: a new chat (never a resume or fork of another) whose first
    /// message is the review prompt and nothing else.
    fn start_reviewer(&mut self, number: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.work().snapshot.task(number).cloned() else {
            return;
        };
        if entry.stage() != Stage::Review || entry.task.file.fields.reviewed {
            return;
        }
        let project_settings = self.work_settings(cx);
        let settings = &project_settings.glint;
        if self.work_folder_changed(settings, cx) {
            return;
        }
        // A task on another machine is reviewed there, in its worktree.
        let there = match &entry.task.live {
            Place::Machine { .. } => match self.chat_there(&entry.task.name, settings) {
                Some(there) => Some(there),
                None => return,
            },
            _ => None,
        };
        let Some(cwd) = entry
            .branch
            .as_ref()
            .and_then(|b| b.worktree.clone())
            .or_else(|| entry.checkout.clone())
        else {
            return;
        };
        let branch = entry
            .branch
            .as_ref()
            .map(|b| b.name.clone())
            .unwrap_or_default();
        let round = self.rounds_of(number).sent_back + 1;
        let mut prompt = self.fill_for(&entry, &settings.work_review_prompt, round, settings);
        if round > 1 {
            prompt.push_str(&format!("\n\nThis is round {round}."));
        }
        if let Some(line) = Self::loop_review_line(&entry) {
            prompt.push_str("\n\n");
            prompt.push_str(&line);
        }
        let agent = role_agent(&entry, Role::Review, settings, cx);
        let at = match there {
            Some((folder, remote)) => super::work_machines::ChatAt::There {
                folder,
                remote: Box::new(remote),
            },
            None => super::work_machines::ChatAt::Here {
                cwd: &cwd,
                branch: &branch,
                // Made again for the review: its setup has not run yet.
                new: self.work_mut().runner.cleanup.take_unset(number),
            },
        };
        let start = ChatStart {
            agent,
            prompt,
            settings: project_settings,
            round_of: None,
        };
        let Some((view, document)) = self.start_chat(number, at, start, window, cx) else {
            return;
        };
        self.work_mut().runner.reviewers.insert(view.entity_id());
        self.work_mut()
            .runner
            .review_chats
            .insert(number, RunChat::new(view, false, document));
    }

    /// Takes the task `number`: makes its worktree and moves the task there when it has
    /// none, then starts its chat with the prompt of its stage.
    fn take_task(
        &mut self,
        number: u32,
        spot: super::work_machines::Spot,
        settings: &Settings,
        cx: &mut Context<Self>,
    ) {
        self.assign_machine(number, &spot);
        match spot {
            super::work_machines::Spot::Here => self.take_task_here(number, settings, cx),
            super::work_machines::Spot::There(machine) => {
                self.take_task_there(number, machine, settings, cx);
            }
        }
    }

    /// Takes the task on another machine: the project there, the worktree and the task's folder
    /// there, the setup there; a task there already only gets its chat.
    fn take_task_there(
        &mut self,
        number: u32,
        machine: String,
        settings: &Settings,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.work().snapshot.task(number).cloned() else {
            return;
        };
        let Some(root) = self.work_root(cx) else {
            return;
        };
        let Some(data) = glint_base::persistence::data_dir() else {
            return;
        };
        let Some(machine_settings) = settings
            .glint
            .machines
            .iter()
            .find(|m| m.id == machine)
            .cloned()
        else {
            return;
        };
        let there_already = matches!(entry.task.live, Place::Machine { .. });
        let (options, _) =
            glint_tabs::items::tools::worktree_options(self.project().as_ref(), settings, cx);
        let take = glint_pickers::machines::Take {
            project: root,
            data,
            number,
            stage: entry.stage(),
            config: self.work_config_with(&settings.glint, cx),
            settings: machine_settings,
            ssh: PathBuf::new(),
            branch_prefix: options.settings.branch_prefix,
            setup: settings.glint.agent_worktree_setup.clone(),
            locale: glint_ui::locale(cx),
        };
        let name = entry.task.name;
        let configured_ssh = settings.glint.ssh_path.clone();
        let made = cx.background_spawn(async move {
            let ssh = glint_pickers::machines::ssh_program(&configured_ssh);
            let record = || glint_pickers::machines::placed_task(&take.data, &take.project, &name);
            let found = there_already.then(record);
            // Its setup there failed before: the take goes on from there.
            let unfinished = matches!(&found, Some(Some((placed, _))) if placed.unfinished);
            if let Some(found) = found.filter(|_| !unfinished) {
                // Its agent may still run in its session there: the sessions are read before its
                // chat starts, so the chat takes it up.
                let sessions = (take.settings.kind == glint_settings::settings::MachineKind::Link)
                    .then(|| {
                        glint_pickers::machines::reach(&take.settings, &ssh, &take.data)
                            .and_then(|machine| glint_pickers::machines::sessions_there(&machine))
                            .ok()
                    })
                    .flatten();
                return match found {
                    Some((placed, dir)) => Ok((placed, dir, ssh, sessions)),
                    None => Err((
                        glint_pickers::machines::Refusal::Failed(format!(
                            "The record of {name} on {} is gone.",
                            take.settings.shown_name()
                        )),
                        None,
                    )),
                };
            }
            let taken = glint_pickers::machines::Take {
                ssh: ssh.clone(),
                ..take.clone()
            };
            match glint_pickers::machines::take_there(&taken) {
                Ok((placed, dir)) => Ok((placed, dir, ssh, None)),
                // What is there already, for the fixer.
                Err(refusal) => Err((refusal, record().map(|(placed, dir)| (placed, dir, ssh)))),
            }
        });
        let handle = self.work().window;
        let work_id = self.work().id;
        let task = cx.spawn(async move |this, cx| {
            let made = made.await;
            let made = this
                .update(cx, |this, cx| {
                    this.with_work(work_id, cx, |this, cx| {
                        this.work_mut().runner.taking.remove(&number);
                        match made {
                            Ok((placed, dir, ssh, sessions)) => {
                                if let Some(sessions) = sessions {
                                    this.work_mut()
                                        .runner
                                        .machines
                                        .sessions
                                        .insert(placed.machine.clone(), sessions);
                                }
                                this.remember_placed(placed.clone(), dir.clone(), ssh.clone());
                                Some((placed, dir, ssh))
                            }
                            Err((refusal, begun)) => {
                                if let Some((placed, dir, ssh)) = begun {
                                    this.remember_placed(placed, dir, ssh);
                                }
                                this.refused_there(number, &machine, refusal, cx);
                                None
                            }
                        }
                    })
                })
                .ok()
                .flatten()
                .flatten();
            let (Some((placed, dir, ssh)), Some(handle)) = (made, handle) else {
                return;
            };
            cx.update_window(handle, |_, window, cx| {
                this.update(cx, |this, cx| {
                    this.with_work(work_id, cx, |this, cx| {
                        let settings = this.work_settings(cx);
                        match Self::remote_of(&placed, &dir, &settings.glint, &ssh) {
                            Some((folder, remote)) => {
                                let at = super::work_machines::ChatAt::There {
                                    folder,
                                    remote: Box::new(remote),
                                };
                                this.open_task_chat(number, at, None, settings.clone(), window, cx);
                            }
                            None => this.take_failed(
                                number,
                                glint_tasks::fix::Failure::new(
                                    glint_tasks::fix::Step::Unknown,
                                    placed.machine.clone(),
                                    "",
                                    "",
                                    &glint_l10n::tr!(
                                        glint_ui::locale(cx),
                                        "{machine} is not in glint.machines any more.",
                                        machine = placed.machine
                                    ),
                                    None,
                                ),
                                cx,
                            ),
                        }
                        this.read_work_with(&settings.glint, cx);
                    })
                })
                .ok();
            })
            .ok();
        });
        self.work_mut().runner.taking.insert(number, task);
    }

    /// Takes the task here: makes its worktree and moves the task there when it has none,
    /// then starts its chat with the prompt of its stage.
    fn take_task_here(&mut self, number: u32, settings: &Settings, cx: &mut Context<Self>) {
        let Some(entry) = self.work().snapshot.task(number).cloned() else {
            return;
        };
        let Some(root) = self.work_root(cx) else {
            return;
        };

        let existing = match &entry.task.live {
            Place::Main => entry.branch.as_ref().and_then(|b| {
                let folder = b.worktree.as_ref().or(b.switched.as_ref())?;
                Some((folder.clone(), b.name.clone()))
            }),
            Place::Worktree { path, branch } => entry
                .checkout
                .clone()
                .or_else(|| Some(path.clone()))
                .zip(branch.clone()),
            _ => None,
        };
        let config = self.work_config_with(&settings.glint, cx);
        let (options, _) =
            glint_tabs::items::tools::worktree_options(self.project().as_ref(), settings, cx);
        let unset = existing.is_some() && self.work_mut().runner.cleanup.take_unset(number);
        // A task taken before, whose worktree is gone: its work is on this branch.
        let branch = entry.task.file.fields.branch.clone();
        // The tasks were read before this worktree is made. A Markdown task that git has is in it
        // too, and the prompt means that copy.
        let in_tree =
            (!entry.is_json()).then(|| self.work().snapshot.folder.join(&entry.task.name));
        let name = entry.task.name;
        let locale = glint_ui::locale(cx);
        let made = cx.background_spawn(async move {
            if let Some((cwd, branch)) = existing {
                return Ok((cwd, branch, unset));
            }
            if let Some(branch) = branch
                && worktree::has_branch(&root, &branch, &options.git)
            {
                let again = worktree::create_on_branch(
                    &root,
                    &branch,
                    &name,
                    None,
                    &options.settings,
                    &options.git,
                )
                .map_err(|err| {
                    worktree_failure(
                        &root,
                        &name,
                        &format!("git worktree add {name} {branch}"),
                        err,
                        locale,
                    )
                })?;
                return Ok((again.cwd, again.branch, true));
            }
            let created = worktree::create_named(&root, &name, &options.settings, &options.git)
                .map_err(|err| {
                    worktree_failure(
                        &root,
                        &name,
                        &format!("git worktree add {name}"),
                        err,
                        locale,
                    )
                })?;
            glint_tasks::bind_worktree(&root, number, &created.cwd, &config).map_err(|err| {
                glint_tasks::fix::Failure::new(
                    glint_tasks::fix::Step::TaskFiles,
                    glint_settings::settings::LOCAL_MACHINE,
                    created.cwd.display().to_string(),
                    "bind the task to its worktree",
                    &err.to_string(),
                    None,
                )
            })?;
            Ok::<_, glint_tasks::fix::Failure>((created.cwd, created.branch, true))
        });
        let handle = self.work().window;
        let work_id = self.work().id;
        let task = cx.spawn(async move |this, cx| {
            let made = made.await;
            // Before `taking` lets go of this task: nothing is awaited after that.
            let copy = match (&made, in_tree) {
                (Ok((cwd, ..)), Some(folder)) => {
                    let copy = cwd.join(folder);
                    cx.background_spawn(async move {
                        copy.join(glint_tasks::TASK_FILE).is_file().then_some(copy)
                    })
                    .await
                }
                _ => None,
            };
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    this.work_mut().runner.taking.remove(&number);
                    if let Err(failure) = &made {
                        this.take_failed(number, failure.clone(), cx);
                    }
                })
            })
            .ok();
            let Ok((cwd, branch, new)) = made else {
                return;
            };
            // A loop goes on from here in its own steps.
            let looped = this
                .update(cx, |this, cx| {
                    this.with_work(work_id, cx, |this, cx| {
                        let looped = this
                            .work()
                            .snapshot
                            .task(number)
                            .is_some_and(glint_work_ui::rounds::decides);
                        if looped {
                            this.loop_taken(number, cwd.clone(), branch.clone(), new, cx);
                            this.read_work(cx);
                        }
                        looped
                    })
                })
                .ok()
                .flatten()
                .unwrap_or(false);
            if looped {
                return;
            }
            let Some(handle) = handle else {
                return;
            };
            cx.update_window(handle, |_, window, cx| {
                this.update(cx, |this, cx| {
                    this.with_work(work_id, cx, |this, cx| {
                        let at = super::work_machines::ChatAt::Here {
                            cwd: &cwd,
                            branch: &branch,
                            new,
                        };
                        let settings = this.work_settings(cx);
                        this.open_task_chat(number, at, copy, settings.clone(), window, cx);
                        this.read_work_with(&settings.glint, cx);
                    })
                })
                .ok();
            })
            .ok();
        });
        self.work_mut().runner.taking.insert(number, task);
    }

    /// Opens the task's chat in its worktree, in the chats' dock, and starts it with the prompt of
    /// the task's stage and the agent of its role. `copy` is a Markdown task's folder in that
    /// worktree, when git put one there.
    fn open_task_chat(
        &mut self,
        number: u32,
        at: super::work_machines::ChatAt,
        copy: Option<PathBuf>,
        project_settings: Arc<Settings>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut entry) = self.work().snapshot.task(number).cloned() else {
            return;
        };
        let settings = &project_settings.glint;
        if self.work_folder_changed(settings, cx) {
            return;
        }
        if let (Some(copy), super::work_machines::ChatAt::Here { cwd, branch, .. }) = (copy, &at) {
            entry.folder = Some(copy);
            let info = entry.branch.get_or_insert_default();
            info.name = (*branch).to_owned();
            info.worktree = Some(cwd.to_path_buf());
        }
        let build = entry.stage() == Stage::InProgress;
        let template = if build {
            &settings.work_build_prompt
        } else {
            &settings.work_plan_prompt
        };
        let mut prompt = self.fill_for(&entry, template, 1, settings);
        if let Some(note) = self.work_mut().runner.notes.remove(&number) {
            prompt.push_str("\n\n");
            prompt.push_str(&note);
        }
        let role = if build { Role::Build } else { Role::Plan };
        let agent = role_agent(&entry, role, settings, cx);
        let start = ChatStart {
            agent,
            prompt,
            settings: project_settings,
            round_of: None,
        };
        let Some((view, document)) = self.start_chat(number, at, start, window, cx) else {
            return;
        };
        self.work_mut()
            .runner
            .chats
            .insert(number, RunChat::new(view, build, document));
    }

    /// Opens a chat in the chats' dock. A failure leaves the reason on the task.
    fn start_chat(
        &mut self,
        number: u32,
        at: super::work_machines::ChatAt,
        start: ChatStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<StartedChat> {
        let mut ctx = self.tool_context_for(None, cx);
        // AgentItem seeds the app's model menu and Several Agents from its context.
        // A task in another folder needs its own choices only until its agent is picked.
        let restore = (!Arc::ptr_eq(&ctx.settings, &start.settings)).then(|| {
            // Before any chat, the app has no choices to put back: a chat of the window would
            // have given it the window's, dictation included, which is set once for the app.
            if !cx.has_global::<glint_agent_ui::agent::DictationLanguage>() {
                glint_tabs::items::tools::seed_agent_choices(&ctx.settings.glint, cx);
            }
            let picks: Vec<_> = agents::list(cx)
                .into_iter()
                .map(|info| {
                    (
                        info.agent,
                        glint_agent_ui::agent::last_picked(info.agent, cx),
                    )
                })
                .collect();
            let runs = cx
                .try_global::<glint_agent_ui::agent::KeptRuns>()
                .cloned()
                .unwrap_or_default();
            (picks, glint_agent_ui::agent::last_ultracode(cx), runs)
        });
        let glint = start.settings.clone();
        ctx.settings = start.settings;
        let item = cx.new(|cx| AgentItem::new(&ctx, window, cx));
        let view = item.read(cx).tool().clone();
        let profile = start.agent.profile.as_ref().map(|p| p.id.clone());
        let agent = start.agent.agent.as_str();
        view.update(cx, |view, cx| view.set_pick(start.agent, window, cx));
        if let Some(dir) = self
            .work()
            .snapshot
            .task(number)
            .filter(|e| !e.is_json())
            .and_then(|e| e.folder.as_ref())
        {
            view.update(cx, |view, _| view.bind_task(dir, "legacy"));
        }
        let mut document = None;
        let mut ready = None;
        if let Some(entry) = self.work().snapshot.task(number).filter(|e| e.is_json())
            && let Some(dir) = entry.folder.clone()
        {
            let role = match entry.stage() {
                Stage::Plan => "planner",
                Stage::Review => "reviewer",
                _ => "builder",
            };
            let (cwd, machine) = match &at {
                super::work_machines::ChatAt::Here { cwd, .. } => {
                    (cwd.display().to_string(), "local".to_owned())
                }
                super::work_machines::ChatAt::There { remote, .. } => {
                    (remote.cwd.clone(), remote.name.clone())
                }
            };
            let name = entry.task.name.clone();
            let there = match &at {
                super::work_machines::ChatAt::Here { .. } => None,
                super::work_machines::ChatAt::There { .. } => Some(
                    self.work()
                        .runner
                        .machines
                        .placed
                        .get(&name)
                        .and_then(|(placed, _)| placed.in_copy("")),
                ),
            };
            match there {
                None => view.update(cx, |view, _| view.bind_task(&dir, role)),
                Some(copy) => {
                    if let Some(copy) = copy {
                        view.update(cx, |view, _| view.bind_task_there(&copy, role));
                    }
                    self.exchange_before_messages(&view, &name, cx);
                }
            }
            let chat = serde_json::json!({"agent":agent,"profile":profile,"role":role,"machine":machine,"folder":cwd,"title":start.prompt.lines().next()});
            // A chat here waits for its record; one there starts at once, and its log says itself
            // when it could not be written.
            let waiting = matches!(at, super::work_machines::ChatAt::Here { .. }).then(|| {
                let (tx, rx) = futures_channel::oneshot::channel();
                ready = Some(rx);
                ChatReady {
                    sender: tx,
                    round_of: start.round_of.clone(),
                }
            });
            document = Some(ChatLog::start(dir, chat, waiting, cx));
        }
        if let Some((picks, ultracode, runs)) = restore {
            for (agent, choice) in picks {
                glint_agent_ui::agent::set_last_picked(agent, choice, cx);
            }
            glint_agent_ui::agent::set_last_ultracode(ultracode, cx);
            glint_agent_ui::agent::set_kept_runs(runs.0, cx);
        }
        self.dock_chat(item, window, cx);
        let prompt = &task_prompt(
            start.prompt,
            view.read(cx).session().agent(),
            match &at {
                super::work_machines::ChatAt::Here { .. } => glint_platform::Platform::native(),
                super::work_machines::ChatAt::There { remote, .. } => remote.machine.platform,
            },
        );
        // A task moved from another machine carries its chats' history.
        let carried = self.work_mut().runner.carried.remove(&number);
        if let Some(history) = carried {
            view.update(cx, |view, _| view.carry_history(history));
        }
        if let (Some(ready), super::work_machines::ChatAt::Here { cwd, branch, new }) = (ready, &at)
        {
            let (cwd, branch, new, prompt) =
                (cwd.to_path_buf(), branch.to_string(), *new, prompt.clone());
            let work_id = self.work().id;
            let pending = view.downgrade();
            let round = start.round_of.is_some();
            cx.spawn(async move |this, cx| {
                let Ok(result) = ready.await else {
                    return;
                };
                this.update(cx, |this, cx| {
                    this.with_work(work_id, cx, |this, cx| {
                        let Some(view) = pending.upgrade() else {
                            return;
                        };
                        if round
                            && let Ok(began) = result
                            && !this.round_began(number, &view, began, cx)
                        {
                            return;
                        }
                        if let Err(e) = result {
                            let failure = glint_tasks::fix::Failure::new(
                                glint_tasks::fix::Step::TaskFiles,
                                glint_settings::settings::LOCAL_MACHINE,
                                cwd.display().to_string(),
                                "record the chat in task.json",
                                &e.to_string(),
                                None,
                            );
                            this.take_failed(number, failure, cx);
                            return;
                        }
                        if !this
                            .work()
                            .snapshot
                            .task(number)
                            .is_some_and(|t| t.task.file.fields.autostart)
                        {
                            return;
                        }
                        if view.update(cx, |v, cx| v.start_task(&cwd, &branch, new, &prompt, cx)) {
                            this.step_worked(number);
                            if round {
                                this.round_goes(number, cx);
                            }
                        } else {
                            let agent = view.read(cx).session().agent();
                            let failure = agent_start_failure(
                                glint_settings::settings::LOCAL_MACHINE,
                                &cwd.display().to_string(),
                                agent,
                                cx,
                            );
                            this.take_failed(number, failure, cx);
                        }
                        this.schedule_save(cx);
                    })
                })
                .ok();
            })
            .detach();
            return Some((view, document));
        }
        let (started, cwd, machine) = match at {
            super::work_machines::ChatAt::Here { cwd, branch, new } => (
                view.update(cx, |view, cx| view.start_task(cwd, branch, new, prompt, cx)),
                cwd.display().to_string(),
                glint_settings::settings::LOCAL_MACHINE.to_owned(),
            ),
            super::work_machines::ChatAt::There { folder, mut remote } => {
                // On a machine paired by code the agent runs in a session there that goes on
                // without this machine; one still there is taken up.
                let agent = view.read(cx).session().agent();
                let taken_up = self.session_for(number, &mut remote, agent, &glint.glint, cx);
                let note = glint_l10n::tr!(
                    glint_ui::locale(cx),
                    "Taken up on {machine}: it went on while Glint was closed.",
                    machine = remote.name
                );
                let kept = (*remote).clone();
                let started = view.update(cx, |view, cx| {
                    if taken_up {
                        view.take_up_remote_task(&folder, *remote, &note, cx)
                    } else {
                        view.start_remote_task(&folder, *remote, prompt, cx)
                    }
                });
                if started {
                    // Its turn begins at once, and a quick one can end before the runner's
                    // next pass, which would then see only an idle chat: the task files
                    // there would wait for the 30 s timer.
                    self.work_mut()
                        .runner
                        .machines
                        .working
                        .insert(view.entity_id());
                    self.track_session(&view, number, &kept, taken_up);
                }
                (started, kept.cwd.clone(), kept.id.clone())
            }
        };
        if !started {
            let agent = view.read(cx).session().agent();
            let failure = agent_start_failure(&machine, &cwd, agent, cx);
            self.take_failed(number, failure, cx);
            return None;
        }
        self.step_worked(number);
        self.schedule_save(cx);
        Some((view, document))
    }

    /// Makes `changes` in the task's live copy in order, off the main thread, then reads
    /// again.
    fn write_task_changes(&mut self, number: u32, changes: Vec<Change>, cx: &mut Context<Self>) {
        self.write_task_changes_with(number, changes, &self.work_settings(cx).glint, cx);
    }

    fn write_task_changes_with(
        &mut self,
        number: u32,
        changes: Vec<Change>,
        settings: &GlintSettings,
        cx: &mut Context<Self>,
    ) {
        if self.work_folder_changed(settings, cx) {
            return;
        }
        let Some(root) = self.work_root(cx) else {
            return;
        };
        let config = self.work_config_with(settings, cx);
        let write = cx.background_spawn(async move {
            let mut index = Index::load(&root, config)?;
            for change in &changes {
                index.write(number, change)?;
            }
            Ok::<_, glint_tasks::Error>(())
        });
        let work_id = self.work().id;
        cx.spawn(async move |this, cx| {
            let result = write.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    if let Err(err) = result {
                        this.notify(
                            Notification::error(format!(
                                "Could not change task {}",
                                glint_tasks::format_number(number)
                            ))
                            .message(err.to_string()),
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

    /// What the person's Send Back changes in task `number` is written, or could not be: the
    /// next read says which.
    fn sent_back_written(&mut self, number: u32) {
        let read = self.work().reads + 1 + usize::from(self.work().reading.is_some());
        if let Some(shown) = self.work_mut().runner.sent_back.get_mut(&number) {
            shown.get_or_insert(read);
        }
    }

    // ----- the gates -----

    /// Approve (gate 1): In Progress, `ready` cleared; the runner takes it when a slot is
    /// free.
    fn approve_plan(&mut self, number: u32, cx: &mut Context<Self>) {
        self.let_go_of_ending(number, cx);
        let ready = self
            .work()
            .snapshot
            .task(number)
            .is_some_and(|t| t.task.file.fields.ready && t.stage() == Stage::Plan);
        if !ready {
            self.notify(
                Notification::info(glint_l10n::tr!(
                    glint_ui::locale(cx),
                    "The plan is not ready for approval yet."
                )),
                cx,
            );
            return;
        }
        self.write_task_changes(
            number,
            vec![Change::Stage(Stage::InProgress), Change::Ready(false)],
            cx,
        );
    }

    /// Sends `text` to the task's open chat (the build chat when `build`, else the plan
    /// chat; a chat linked to it when the runner started none). `false`: none is open.
    fn send_to_task_chat(
        &mut self,
        number: u32,
        build: bool,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let own = self
            .work()
            .runner
            .chats
            .get(&number)
            .filter(|chat| chat.build == build)
            .and_then(|chat| chat.view.upgrade());
        let view = own.or_else(|| self.linked_chat(number, cx));
        match view {
            Some(view) => {
                if view.read(cx).remote().is_some() {
                    // As at a chat's start: its turn can end before the runner looks.
                    self.work_mut()
                        .runner
                        .machines
                        .working
                        .insert(view.entity_id());
                }
                view.update(cx, |view, cx| {
                    let platform = view
                        .remote()
                        .map_or_else(glint_platform::Platform::native, |remote| {
                            remote.machine.platform
                        });
                    view.send_text(
                        &task_prompt(text.to_owned(), view.session().agent(), platform),
                        cx,
                    )
                });
                true
            }
            None => false,
        }
    }

    /// The newest open chat linked to the task, not a reviewer's.
    fn linked_chat(&self, number: u32, cx: &Context<Self>) -> Option<Entity<AgentView>> {
        let links = self.chat_links();
        self.work_chats(cx).into_iter().find_map(|row| {
            if links.task_of_row(&row) != Some(number) {
                return None;
            }
            match row.item {
                chats_list::Item::Live(view)
                    if !self.work().runner.reviewers.contains(&view.entity_id())
                        && !self.work().runner.fixes.has_chat(view.entity_id())
                        && !self.is_reviewer_row(&row) =>
                {
                    Some(view)
                }
                _ => None,
            }
        })
    }

    /// Whether the machine's links say `row` is a reviewer's chat.
    fn is_reviewer_row(&self, row: &chats_list::Row) -> bool {
        let (Some(links), Some(session)) = (&self.work().links, row.session.as_deref()) else {
            return false;
        };
        links.role_of(row.agent.as_str(), session) == Some(Role::Review)
    }

    /// What a move of a task by its card or a menu means: from Plan to In Progress approves
    /// (refused while the plan is not ready and a plan chat works); from Review to Done merges,
    /// when there is something to merge. `true`: handled here, nothing else is written.
    fn gate_move(&mut self, number: u32, to: Stage, cx: &mut Context<Self>) -> bool {
        let Some(entry) = self.work().snapshot.task(number) else {
            return false;
        };
        let from = entry.stage();
        let ready = entry.task.file.fields.ready;
        match (from, to) {
            (Stage::Plan, Stage::InProgress) if ready => {
                self.approve_plan(number, cx);
                true
            }
            (Stage::Plan, Stage::InProgress) => {
                let working = self
                    .work()
                    .runner
                    .chats
                    .get(&number)
                    .filter(|chat| !chat.build)
                    .and_then(|chat| chat.view.upgrade())
                    .is_some_and(|view| {
                        matches!(
                            State::of(view.read(cx).activity()),
                            State::Working | State::NeedsYou
                        )
                    });
                if !working {
                    return false;
                }
                for board in self.boards(cx) {
                    board.update(cx, |board, cx| board.drop_pending(number, cx));
                }
                self.notify(
                    Notification::info(glint_l10n::tr!(
                        glint_ui::locale(cx),
                        "The plan is not ready: its agent is still writing it."
                    )),
                    cx,
                );
                true
            }
            // The owner takes the task back from review: the reviewer's round ends without
            // counting as one that sent it back.
            (Stage::Review, Stage::InProgress) => {
                if let Some(view) = self
                    .work_mut()
                    .runner
                    .review_chats
                    .remove(&number)
                    .and_then(|chat| chat.view.upgrade())
                {
                    view.update(cx, |view, cx| view.stop_work(cx));
                }
                self.work_mut().runner.sent_back.insert(number, None);
                self.let_go_of_ending(number, cx);
                false
            }
            // It never had a branch: the task is just done. So is one merged already on another
            // machine, which may be off now. A branch here is looked at by the merge itself,
            // which knows what reached the base since the tasks were read.
            (Stage::Review, Stage::Done)
                if entry.branch.is_none()
                    || (entry.task.merged && matches!(entry.task.live, Place::Machine { .. })) =>
            {
                false
            }
            (Stage::Review, Stage::Done) => {
                for board in self.boards(cx) {
                    board.update(cx, |board, cx| board.drop_pending(number, cx));
                }
                self.merge_task(number, cx);
                true
            }
            _ => false,
        }
    }

    // ----- review and merge -----

    /// The task reached review: a pull request when the key and a GitHub remote allow, and
    /// Find Issues in its build chat when the key is on.
    fn start_review(&mut self, number: u32, settings: &GlintSettings, cx: &mut Context<Self>) {
        let Some(entry) = self.work().snapshot.task(number).cloned() else {
            return;
        };
        // With the reviewer on, its chat is the review: no Find Issues.
        if settings.work_find_issues_on_review
            && !settings.work_reviewer
            && let Some(view) = self
                .work()
                .runner
                .chats
                .get(&number)
                .filter(|chat| chat.build)
                .and_then(|chat| chat.view.upgrade())
                .or_else(|| self.linked_chat(number, cx))
        {
            if entry.task.file.document.as_ref().is_some_and(|document| {
                matches!(glint_tasks::rounds::Loop::of(document), Some(Ok(l)) if l.is_on())
            }) {
                crate::loops::quiet_once(view.entity_id(), cx);
            }
            view.update(cx, |view, cx| {
                view.find_issues(cx);
            });
        }
        // A task on another machine: its branch is pushed from there first.
        if matches!(entry.task.live, Place::Machine { .. }) {
            self.review_there(number, &entry, settings, cx);
            return;
        }
        if settings.work_pull_request == glint_settings::settings::WorkPullRequest::Never {
            return;
        }
        let Some(client) = glint_base::github::account(cx).read(cx).client() else {
            return;
        };
        let (Some(root), Some(branch)) = (self.work_root(cx), entry.branch.clone()) else {
            return;
        };
        let Some(worktree) = branch.worktree.clone() else {
            return;
        };
        let config = self.work_config_with(settings, cx);
        let draft = settings.agent_pull_request_draft;
        let title = entry.task.title;
        let locale = glint_ui::locale(cx);
        let opened = cx.background_spawn(async move {
            open_pull_request(
                &root,
                Some(&worktree),
                &branch.name,
                branch.base.as_deref(),
                &title,
                draft,
                &config,
                &client,
                locale,
            )
        });
        let work_id = self.work().id;
        let folder = self.work().snapshot.folder.clone();
        cx.spawn(async move |this, cx| {
            let opened = opened.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    if this.work().snapshot.folder != folder {
                        return;
                    }
                    match opened {
                        Ok(Some(pull)) => {
                            this.work_mut().runner.pulls.insert(number, pull);
                        }
                        Ok(None) => {}
                        Err(why) => this.notify(
                            Notification::error(glint_l10n::tr!(
                                glint_ui::locale(cx),
                                "Could not open a pull request for task {number}",
                                number = glint_tasks::format_number(number)
                            ))
                            .message(why.to_string()),
                            cx,
                        ),
                    }
                    this.run_queue(cx);
                })
            })
            .ok();
        })
        .detach();
    }

    /// Review of a task on another machine: its branch is pushed from there to `origin` and fetched
    /// here, then its pull request opens as a task's here does.
    fn review_there(
        &mut self,
        number: u32,
        entry: &TaskEntry,
        settings: &GlintSettings,
        cx: &mut Context<Self>,
    ) {
        let Some((placed, _)) = self
            .work()
            .runner
            .machines
            .placed
            .get(&entry.task.name)
            .cloned()
        else {
            // Its record is read first; the next pass reviews it.
            self.work_mut().runner.reviewed.remove(&number);
            self.sync_machines_with(settings, cx);
            return;
        };
        let Some(machine_settings) = settings
            .machines
            .iter()
            .find(|m| m.id == placed.machine)
            .cloned()
        else {
            return;
        };
        let Some(root) = self.work_root(cx) else {
            return;
        };
        let config = self.work_config_with(settings, cx);
        let client = (settings.work_pull_request
            != glint_settings::settings::WorkPullRequest::Never)
            .then(|| glint_base::github::account(cx).read(cx).client())
            .flatten();
        let draft = settings.agent_pull_request_draft;
        let title = entry.task.title.clone();
        let base = entry.branch.as_ref().and_then(|b| b.base.clone());
        let locale = glint_ui::locale(cx);
        let configured_ssh = settings.ssh_path.clone();
        let name = machine_settings.shown_name().to_owned();
        let exchange = self.exchange_of(&entry.task.name, settings, cx);
        let opened = cx.background_spawn(async move {
            let ssh = glint_pickers::machines::ssh_program(&configured_ssh);
            let machine = glint_pickers::machines::machine_of(&placed, &machine_settings, &ssh);
            if let Some(exchange) = exchange {
                exchange.exchange()?;
            }
            glint_pickers::machines::push_there(&machine, &placed, &root, &config.git)?;
            match client {
                Some(client) => open_pull_request(
                    &root,
                    None,
                    &placed.branch,
                    base.as_deref(),
                    &title,
                    draft,
                    &config,
                    &client,
                    locale,
                ),
                None => Ok(None),
            }
        });
        let work_id = self.work().id;
        let folder = self.work().snapshot.folder.clone();
        cx.spawn(async move |this, cx| {
            let opened = opened.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    if this.work().snapshot.folder != folder {
                        return;
                    }
                    match opened {
                        Ok(Some(pull)) => {
                            this.work_mut().runner.pulls.insert(number, pull);
                        }
                        Ok(None) => {}
                        Err(why) => this.notify(
                            Notification::error(glint_l10n::tr!(
                                glint_ui::locale(cx),
                                "Could not push task {number} from {machine}",
                                number = glint_tasks::format_number(number),
                                machine = name
                            ))
                            .message(why.to_string()),
                            cx,
                        ),
                    }
                    this.read_work(cx);
                    this.run_queue(cx);
                })
            })
            .ok();
        })
        .detach();
    }

    /// What the Review part shows of each task in review.
    fn review_data(
        &self,
        tasks: &[TaskEntry],
        settings: &GlintSettings,
        cx: &Context<Self>,
    ) -> HashMap<u32, ReviewData> {
        let mut out = HashMap::new();
        for entry in tasks.iter().filter(|t| {
            t.stage() == Stage::Review
                || (t.is_json() && self.work().runner.pulls.contains_key(&t.number()))
        }) {
            let number = entry.number();
            let findings = entry
                .branch
                .as_ref()
                .and_then(|b| b.worktree.as_ref())
                .and_then(|worktree| glint_git_ui::diff::findings::existing_findings(worktree, cx))
                .map(|store| {
                    store
                        .read(cx)
                        .reviews()
                        .iter()
                        .flat_map(|review| review.findings.iter())
                        .filter(|f| f.state != glint_git_ui::diff::findings::State::Dismissed)
                        .map(|f| ReviewFinding {
                            title: f.title.clone(),
                            place: format!("{}:{}", f.path.display(), f.row + 1),
                            open: f.state == glint_git_ui::diff::findings::State::Open,
                        })
                        .collect()
                })
                .unwrap_or_default();
            out.insert(
                number,
                ReviewData {
                    pull_request: self
                        .work()
                        .runner
                        .pulls
                        .get(&number)
                        .cloned()
                        .or_else(|| saved_pull_request(entry)),
                    findings,
                    merge: self
                        .work()
                        .runner
                        .merges
                        .get(&number)
                        .cloned()
                        .unwrap_or_default(),
                    reviewer: settings.work_reviewer.then(|| {
                        let rounds = self.rounds_of(number);
                        let working = self.work().runner.opening_review.contains_key(&number)
                            || self
                                .work()
                                .runner
                                .review_chats
                                .get(&number)
                                .and_then(|chat| chat.view.upgrade())
                                .is_some_and(|view| {
                                    matches!(
                                        State::of(view.read(cx).activity()),
                                        State::Working | State::NeedsYou
                                    )
                                });
                        ReviewerRounds {
                            round: rounds.sent_back + 1,
                            sent_back: rounds.sent_back,
                            limit: settings.work_review_rounds.max(1),
                            working,
                            sent_open: rounds.sent_open,
                        }
                    }),
                },
            );
        }
        out
    }

    /// Merge into main (gate 2): a taken number is renumbered, `stage: done` committed in
    /// the branch, then the pull request merged (or once its checks pass), or the branch
    /// merged locally; the worktree is removed after.
    fn merge_task(&mut self, number: u32, cx: &mut Context<Self>) {
        // A failed step that runs again is a new round of its fixer.
        self.work_mut().runner.fixes.ran_again(number);
        self.merge_task_with(number, &self.work_settings(cx), cx);
    }

    fn merge_task_with(&mut self, number: u32, settings: &Settings, cx: &mut Context<Self>) {
        if self.work_folder_changed(&settings.glint, cx) {
            return;
        }
        // Two branches may have taken the same number; the one in review is meant.
        let Some(entry) = self
            .work()
            .snapshot
            .tasks
            .iter()
            .find(|t| t.number() == number && t.stage() == Stage::Review)
            .or_else(|| self.work().snapshot.task(number))
            .cloned()
        else {
            return;
        };
        if entry.stage() != Stage::Review {
            self.notify(
                Notification::info(glint_l10n::tr!(
                    glint_ui::locale(cx),
                    "Only a task in review can be merged."
                )),
                cx,
            );
            return;
        }
        if matches!(
            self.work().runner.merges.get(&number),
            Some(MergeProgress::Merging | MergeProgress::WhenReady)
        ) {
            return;
        }
        let Some(branch) = entry.branch.clone() else {
            return;
        };
        // A task on another machine merges here, on its branch fetched from `origin`.
        if matches!(entry.task.live, Place::Machine { .. }) {
            self.merge_there(number, &entry, branch, settings, cx);
            return;
        }
        let Some(root) = self.work_root(cx) else {
            return;
        };
        let use_github =
            settings.glint.work_pull_request != glint_settings::settings::WorkPullRequest::Never;
        let client = use_github
            .then(|| glint_base::github::account(cx).read(cx).client())
            .flatten();
        // While its checks run, GitHub's merge waits for them (Merge When Ready).
        let checks_running = matches!(branch.checks, Some(TaskChecks::Running));
        let method = glint_tabs::items::tools::merge_method(settings);
        let config = self.work_config_with(&settings.glint, cx);
        let checkout = branch.worktree;
        let pull_merged = entry
            .task
            .file
            .document
            .as_ref()
            .is_some_and(|doc| doc["pull_request"]["state"] == "merged");
        let title = entry.task.title;
        self.work_mut()
            .runner
            .merges
            .insert(number, MergeProgress::Merging);
        self.run_queue(cx);
        let locale = glint_ui::locale(cx);
        let merged = cx.background_spawn(async move {
            merge_steps(MergeJob {
                root,
                checkout,
                number,
                title,
                branch: branch.name,
                base: branch.base,
                config,
                pull_merged,
                client,
                method,
                checks_running,
                locale,
            })
        });
        let work_id = self.work().id;
        let folder = self.work().snapshot.folder.clone();
        cx.spawn(async move |this, cx| {
            let merged = merged.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    if this.work().snapshot.folder != folder {
                        return;
                    }
                    match merged {
                        Ok(MergeEnd::Merged) => {
                            this.work_mut().runner.merges.remove(&number);
                            this.after_merge(number, cx);
                        }
                        Ok(MergeEnd::WhenReady) => {
                            this.work_mut()
                                .runner
                                .merges
                                .insert(number, MergeProgress::WhenReady);
                            this.tick_checks(cx);
                        }
                        Ok(MergeEnd::NoWorktree) => {
                            this.work_mut().runner.merges.remove(&number);
                            this.notify_no_worktree(cx);
                        }
                        Err(MergeStop { why, failure }) => {
                            // A conflict or failing checks are the work's own: no fixer.
                            if let Some(failure) = failure {
                                this.fix_failure(number, *failure, cx);
                            }
                            this.work_mut()
                                .runner
                                .merges
                                .insert(number, MergeProgress::Failed(why));
                        }
                    }
                    this.read_work(cx);
                    this.run_queue(cx);
                })
            })
            .ok();
        })
        .detach();
    }

    /// Says that a branch with work of its own has no worktree to merge it from.
    fn notify_no_worktree(&mut self, cx: &mut Context<Self>) {
        self.notify(
            Notification::info(glint_l10n::tr!(
                glint_ui::locale(cx),
                "The task's worktree is not there: merge its branch by hand, or delete the branch if its work is merged already. Then mark the task done."
            )),
            cx,
        );
    }

    /// The merge of a task on another machine: its branch is pushed from there and fetched here,
    /// checked out in a worktree here, and merged as a task here is; after it, the worktrees here
    /// and there and the task's mirror go.
    fn merge_there(
        &mut self,
        number: u32,
        entry: &TaskEntry,
        branch: glint_work_ui::BranchInfo,
        settings: &Settings,
        cx: &mut Context<Self>,
    ) {
        let Some((placed, dir)) = self
            .work()
            .runner
            .machines
            .placed
            .get(&entry.task.name)
            .cloned()
        else {
            self.notify(
                Notification::info(glint_l10n::tr!(
                    glint_ui::locale(cx),
                    "The task's machine was not read yet: try again in a moment."
                )),
                cx,
            );
            self.sync_machines_with(&settings.glint, cx);
            return;
        };
        let Some(machine_settings) = settings
            .glint
            .machines
            .iter()
            .find(|m| m.id == placed.machine)
            .cloned()
        else {
            return;
        };
        let Some(root) = self.work_root(cx) else {
            return;
        };
        let use_github =
            settings.glint.work_pull_request != glint_settings::settings::WorkPullRequest::Never;
        let client = use_github
            .then(|| glint_base::github::account(cx).read(cx).client())
            .flatten();
        let checks_running = matches!(branch.checks, Some(TaskChecks::Running));
        let method = glint_tabs::items::tools::merge_method(settings);
        // The merge reads the worktree here, not the mirror of the one there.
        let mut config = self.work_config_with(&settings.glint, cx);
        config.machine_source = None;
        config.machines.clear();
        let title = entry.task.title.clone();
        let configured_ssh = settings.glint.ssh_path.clone();
        self.work_mut()
            .runner
            .merges
            .insert(number, MergeProgress::Merging);
        self.run_queue(cx);
        let locale = glint_ui::locale(cx);
        let there_id = placed.machine.clone();
        let exchange = self.exchange_of(&entry.task.name, &settings.glint, cx);
        let merged = cx.background_spawn(async move {
            let ssh = glint_pickers::machines::ssh_program(&configured_ssh);
            let machine = glint_pickers::machines::machine_of(&placed, &machine_settings, &ssh);
            // A machine that went away or runs another Glint is no failure for a fixer; a push
            // there that failed is, on that machine.
            let pushed = |why: glint_pickers::machines::Refusal| match why {
                glint_pickers::machines::Refusal::Step(failure) => MergeStop {
                    why: failure.summary(),
                    failure: Some(failure),
                },
                glint_pickers::machines::Refusal::Failed(why) => MergeStop {
                    failure: Some(Box::new(glint_tasks::fix::Failure::new(
                        glint_tasks::fix::Step::Push,
                        there_id.clone(),
                        "",
                        "git push",
                        &why,
                        None,
                    ))),
                    why,
                },
                other => MergeStop {
                    why: other.to_string(),
                    failure: None,
                },
            };
            if let Some(exchange) = &exchange {
                exchange.exchange().map_err(|why| MergeStop {
                    why: why.to_string(),
                    failure: None,
                })?;
            }
            glint_pickers::machines::push_there(&machine, &placed, &root, &config.git)
                .map_err(pushed)?;
            let here = dir.with_extension("merge");
            let checkout =
                glint_pickers::machines::worktree_here(&root, &here, &placed.branch, &config.git)
                    .map_err(pushed)?;
            let end = merge_steps(MergeJob {
                root: root.clone(),
                checkout: Some(checkout.clone()),
                number,
                title,
                branch: placed.branch.clone(),
                base: branch.base,
                config: config.clone(),
                pull_merged: false,
                client,
                method,
                checks_running,
                locale,
            })?;
            let mut left = None;
            if matches!(end, MergeEnd::Merged) {
                glint_pickers::machines::remove_here(&root, &checkout, &config.git);
                if let Some(exchange) = &exchange {
                    left = exchange.leave(true);
                } else if let Err(why) =
                    glint_pickers::machines::remove_there(&machine, &placed, &dir, true)
                {
                    log::warn!("machines: could not clean up {}: {why}", placed.task);
                }
            }
            Ok::<_, MergeStop>((end, placed.task, left))
        });
        let work_id = self.work().id;
        let folder = self.work().snapshot.folder.clone();
        cx.spawn(async move |this, cx| {
            let merged = merged.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    if this.work().snapshot.folder != folder {
                        return;
                    }
                    match merged {
                        Ok((MergeEnd::Merged, task, left)) => {
                            if let Some(left) = left {
                                this.say_left_there(left, cx);
                            }
                            this.work_mut().runner.merges.remove(&number);
                            this.work_mut().runner.machines.placed.remove(&task);
                            this.after_merge(number, cx);
                        }
                        Ok((MergeEnd::WhenReady, ..)) => {
                            this.work_mut()
                                .runner
                                .merges
                                .insert(number, MergeProgress::WhenReady);
                            this.tick_checks(cx);
                        }
                        Ok((MergeEnd::NoWorktree, ..)) => {
                            this.work_mut().runner.merges.remove(&number);
                            this.notify_no_worktree(cx);
                        }
                        Err(stop) => {
                            if let Some(failure) = stop.failure {
                                this.fix_failure(number, *failure, cx);
                            }
                            this.work_mut()
                                .runner
                                .merges
                                .insert(number, MergeProgress::Failed(stop.why));
                        }
                    }
                    this.read_work(cx);
                    this.run_queue(cx);
                })
            })
            .ok();
        })
        .detach();
    }

    /// While a merge waits for its checks, asks GitHub for them every few seconds: nothing
    /// on disk changes when they pass.
    fn tick_checks(&mut self, cx: &mut Context<Self>) {
        if self.work().runner.ticker.is_some() {
            return;
        }
        let work_id = self.work().id;
        self.work_mut().runner.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(5))
                    .await;
                let going = this
                    .update(cx, |this, cx| {
                        this.with_work(work_id, cx, |this, cx| {
                            if !this.work().runner.waits_for_checks() {
                                this.work_mut().runner.ticker = None;
                                return false;
                            }
                            this.read_work_checks(&this.work_settings(cx).glint, cx);
                            true
                        })
                    })
                    .ok()
                    .flatten()
                    .unwrap_or(false);
                if !going {
                    break;
                }
            }
        }));
    }

    /// After a merge the task has no review and no chats of its own any more. Its worktree goes as
    /// the task is seen in Done.
    fn after_merge(&mut self, number: u32, cx: &mut Context<Self>) {
        self.step_worked(number);
        self.let_go_of_chats(number, cx);
        self.work_mut().runner.cleanup.merged(number);
    }

    /// Ends what the runner keeps for a task whose work is over: its review and its chats, so
    /// a reopened task starts a new one. Their tabs stay.
    fn let_go_of_chats(&mut self, number: u32, cx: &mut Context<Self>) {
        let runner = &mut self.work_mut().runner;
        runner.pulls.remove(&number);
        runner.reviewed.remove(&number);
        for chat in [
            runner.review_chats.remove(&number),
            runner.chats.remove(&number),
        ] {
            if let Some(mut log) = chat.and_then(|chat| chat.document) {
                log.end(cx);
            }
        }
        self.set_rounds(number, None, cx);
    }

    // ----- notifications -----

    fn notify_gate(&mut self, number: u32, gate: Gate, cx: &mut Context<Self>) {
        let Some(entry) = self.work().snapshot.task(number) else {
            return;
        };
        let news = match gate {
            Gate::Plan => TaskNews::PlanReady,
            Gate::Review => TaskNews::Review,
            Gate::Loop => TaskNews::LoopStopped(
                Self::loop_stop_words(entry, glint_ui::locale(cx)).unwrap_or_default(),
            ),
            Gate::Failed => TaskNews::Failed(
                self.work()
                    .runner
                    .failed
                    .get(&number)
                    .cloned()
                    .unwrap_or_default(),
            ),
        };
        self.notify_task_news(number, news, cx);
    }

    /// Posts `news` of task `number`; a click on it shows the task.
    fn notify_task_news(&mut self, number: u32, news: TaskNews, cx: &mut Context<Self>) {
        let Some(entry) = self.work().snapshot.task(number) else {
            return;
        };
        let title = format!(
            "{} {}",
            glint_tasks::format_number(number),
            entry.task.title
        );
        self.post_task_news(number, &title, news, cx);
    }

    /// Import Specs: a task for every spec that is not done and has none.
    fn import_specs(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.work_root(cx) else {
            return;
        };
        let config = self.work_config(cx);
        if config.also_numbered.is_empty() {
            self.notify(
                Notification::info(glint_l10n::tr!(
                    glint_ui::locale(cx),
                    "No spec folder is set: glint.work.alsoNumbered is empty."
                )),
                cx,
            );
            return;
        }
        let import = cx.background_spawn(async move {
            // The displayed cards can still belong to the previous task directory.
            let index = Index::load(&root, config.clone())?;
            let existing = index.tasks().iter().map(|task| task.number).collect();
            glint_tasks::runner::import_specs(&root, &config, &existing)
        });
        let work_id = self.work().id;
        cx.spawn(async move |this, cx| {
            let imported = import.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    let locale = glint_ui::locale(cx);
                    match imported {
                        Ok(done) => {
                            let made = done.made.len();
                            this.notify(
                                Notification::info(glint_l10n::trn!(
                                    locale,
                                    made,
                                    "{n} task made",
                                    "{n} tasks made"
                                ))
                                .message(glint_l10n::trn!(
                                    locale,
                                    done.skipped,
                                    "{n} spec already has one",
                                    "{n} specs already have one"
                                )),
                                cx,
                            );
                        }
                        Err(err) => this.notify(
                            Notification::error(glint_l10n::tr!(
                                locale,
                                "Could not import the specs"
                            ))
                            .message(err.to_string()),
                            cx,
                        ),
                    }
                    this.read_work(cx);
                })
            })
            .ok();
        })
        .detach();
    }

    /// A merge waiting for checks goes once they passed; failed checks end the wait.
    fn merge_when_ready(&mut self, settings: &Settings, cx: &mut Context<Self>) {
        let waiting: Vec<u32> = self
            .work()
            .runner
            .merges
            .iter()
            .filter(|(_, m)| **m == MergeProgress::WhenReady)
            .map(|(n, _)| *n)
            .collect();
        for number in waiting {
            let checks = self
                .work()
                .snapshot
                .task(number)
                .and_then(|t| t.branch.as_ref())
                .and_then(|b| b.checks);
            match checks {
                Some(TaskChecks::Done { .. } | TaskChecks::None) => {
                    self.work_mut().runner.merges.remove(&number);
                    self.merge_task_with(number, settings, cx);
                }
                Some(TaskChecks::Failing(n)) => {
                    self.work_mut().runner.merges.insert(
                        number,
                        MergeProgress::Failed(glint_l10n::tr!(
                            glint_ui::locale(cx),
                            "{n} checks failed: nothing was merged.",
                            n = n
                        )),
                    );
                }
                _ => {}
            }
        }
    }
}

impl<W: WorkWindow> WorkRunnerParts for W {}

/// The task folder's path as a prompt names it: relative, with `/`.
fn glint_tasks_path(folder: &Path) -> String {
    folder
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// Pushes the branch from its worktree (when it is here) and opens its pull request, or finds the
/// one it has. `None` when the project has no GitHub remote.
#[allow(clippy::too_many_arguments)]
fn open_pull_request(
    root: &Path,
    worktree: Option<&Path>,
    branch: &str,
    base: Option<&str>,
    title: &str,
    draft: bool,
    config: &glint_tasks::Config,
    client: &glint_github::Client,
    locale: glint_l10n::Locale,
) -> anyhow::Result<Option<PullRequestInfo>> {
    let Some((remote, repo)) = github_remote(root, config) else {
        return Ok(None);
    };
    // A branch pushed from another machine is on the remote already.
    if let Some(worktree) = worktree {
        push(worktree, config, &remote, branch, locale)?;
    }
    if let Ok(Some(pull)) = client.branch_pull_request(&repo, branch)
        && (pull.state.is_open() || pull.state == glint_github::pulls::PullState::Merged)
    {
        return Ok(Some(info_of(&pull)));
    }
    let base = base
        .map(|b| {
            b.strip_prefix(&format!("{remote}/"))
                .unwrap_or(b)
                .to_owned()
        })
        .unwrap_or_else(|| "main".to_owned());
    let new = glint_github::pulls::NewPullRequest {
        title: title.to_owned(),
        body: String::new(),
        head: branch.to_owned(),
        base,
        draft,
    };
    match client.create_pull_request(&repo, &new) {
        Ok(pull) => Ok(Some(info_of(&pull))),
        Err(glint_github::pulls::CreateError::Exists) => Ok(client
            .branch_pull_request(&repo, branch)
            .ok()
            .flatten()
            .map(|p| info_of(&p))),
        Err(err) => Err(saying(err, |err| format!("{err:?}"))),
    }
}

pub(super) fn info_of(pull: &glint_github::pulls::PullRequest) -> PullRequestInfo {
    use glint_github::pulls::PullState;
    PullRequestInfo {
        number: pull.number,
        url: pull.html_url.clone(),
        state: match pull.state {
            PullState::Open => PullRequestState::Open,
            PullState::Draft => PullRequestState::Draft,
            PullState::Merged => PullRequestState::Merged,
            _ => PullRequestState::Closed,
        },
    }
}

/// The project's GitHub remote: its name and repository.
fn github_remote(
    root: &Path,
    config: &glint_tasks::Config,
) -> Option<(String, glint_github::Repo)> {
    let repo = glint_project::git::Repository::discover_with(root, config.git.clone()).ok()??;
    let remotes: Vec<(String, String)> = repo
        .remotes()
        .ok()?
        .into_iter()
        .map(|remote| (remote.name, remote.url))
        .collect();
    glint_github::choose_remote(&remotes, "origin")
}

/// `git push -u <remote> <branch>` from the worktree, with git's own credentials.
fn push(
    worktree: &Path,
    config: &glint_tasks::Config,
    remote: &str,
    branch: &str,
    locale: glint_l10n::Locale,
) -> anyhow::Result<()> {
    if remote.starts_with('-') || branch.starts_with('-') {
        anyhow::bail!("{remote} {branch} cannot be pushed");
    }
    let repo = glint_project::git::Repository::discover_with(worktree, config.git.clone())?
        .with_context(|| glint_l10n::tr!(locale, "The worktree is not there any more."))?;
    repo.run(["push", "-q", "-u", remote, branch])?;
    Ok(())
}

/// What a merge runs with, off the main thread.
struct MergeJob {
    root: PathBuf,
    /// The task's worktree; `None` when it is gone.
    checkout: Option<PathBuf>,
    number: u32,
    title: String,
    branch: String,
    base: Option<String>,
    config: glint_tasks::Config,
    /// The task's file says that its pull request was merged.
    pull_merged: bool,
    client: Option<std::sync::Arc<glint_github::Client>>,
    method: glint_github::MergeMethod,
    checks_running: bool,
    /// The language of what a failure says.
    locale: glint_l10n::Locale,
}

/// How a merge ended.
enum MergeEnd {
    /// The work is in the base.
    Merged,
    /// The pull request merges once its checks pass.
    WhenReady,
    /// The branch has work of its own and no worktree to merge it from: nothing was done.
    NoWorktree,
}

/// Why a merge stopped: a step that failed, which a fixer can be told about, or the work itself (a
/// conflict), which is the builder's.
struct MergeStop {
    why: String,
    failure: Option<Box<glint_tasks::fix::Failure>>,
}

impl MergeStop {
    fn step(step: glint_tasks::fix::Step, folder: &Path, command: String, why: String) -> Self {
        let failure = glint_tasks::fix::Failure::new(
            step,
            glint_settings::settings::LOCAL_MACHINE,
            folder.display().to_string(),
            command,
            &why,
            None,
        );
        MergeStop {
            why,
            failure: Some(Box::new(failure)),
        }
    }
}

impl From<String> for MergeStop {
    fn from(why: String) -> Self {
        MergeStop::step(
            glint_tasks::fix::Step::Merge,
            Path::new(""),
            "merge".into(),
            why,
        )
    }
}

fn merge_steps(job: MergeJob) -> Result<MergeEnd, MergeStop> {
    let words = |err: glint_tasks::Error| err.to_string();
    let base = job.base.clone().unwrap_or_else(|| "main".to_owned());
    let local_base = base
        .split_once('/')
        .map_or(base.as_str(), |(_, b)| b)
        .to_owned();
    // 1. With a pull request on GitHub whose checks run, nothing is written yet: the task
    // stays in review, and the merge goes again once they pass (Merge When Ready).
    let github = job
        .client
        .as_ref()
        .zip(github_remote(&job.root, &job.config));
    let newest = match &github {
        Some((client, (_, repo))) => match client.branch_pull_request(repo, &job.branch) {
            Ok(pull) => pull,
            // With no worktree nothing is merged here, and git may still say the work landed.
            Err(err) if job.checkout.is_none() => {
                log::warn!("the pull request of {}: {err}", job.branch);
                None
            }
            Err(err) => return Err(err.to_string().into()),
        },
        None => None,
    };
    let merged_head = newest
        .as_ref()
        .filter(|pull| pull.state == glint_github::pulls::PullState::Merged)
        .map(|pull| pull.head_sha.clone());
    let answered = newest.is_some();
    let pull = newest.filter(|pull| pull.state.is_open());
    let done = || -> Result<MergeEnd, MergeStop> {
        Index::load(&job.root, job.config.clone())
            .map_err(words)?
            .write(job.number, &Change::Stage(Stage::Done))
            .map_err(words)?;
        Ok(MergeEnd::Merged)
    };
    // 2. Merged already, on GitHub or by hand: the task is just done. The file's word for its
    // pull request may be from an earlier round, so it counts only when nothing newer can say.
    if (pull.is_none() || job.checkout.is_none())
        && (landed(&job, &local_base, merged_head.as_deref()).map_err(|err| err.to_string())?
            || (job.pull_merged && !answered && job.checkout.is_none()))
    {
        return done();
    }
    let Some(checkout) = job.checkout.as_deref() else {
        return Ok(MergeEnd::NoWorktree);
    };
    if pull.is_some() && job.checks_running {
        return Ok(MergeEnd::WhenReady);
    }
    let on_github = github
        .zip(pull)
        .map(|((client, (remote, repo)), pull)| OnGitHub {
            client,
            remote,
            repo,
            pull,
        });
    merge_branch(&job, checkout, &local_base, on_github)?;
    done()
}

/// Whether the branch has nothing left to merge: it is gone, or all of its work is in the base,
/// here or as last fetched, or in the merged pull request whose head is `merged_head`. Work
/// that is not committed yet is something to merge.
fn landed(
    job: &MergeJob,
    local_base: &str,
    merged_head: Option<&str>,
) -> Result<bool, glint_project::git::GitError> {
    use glint_project::git::{Repository, merge::has_landed};
    let options = || job.config.git.clone();
    if let Some(checkout) = &job.checkout {
        let Some(worktree) = Repository::discover_with(checkout, options())? else {
            return Ok(false);
        };
        if !worktree.status(Default::default())?.entries.is_empty() {
            return Ok(false);
        }
    }
    let Some(project) = Repository::discover_with(&job.root, options())? else {
        return Ok(false);
    };
    let commit = |name: &str| {
        project
            .run([
                "rev-parse",
                "--verify",
                "-q",
                "--end-of-options",
                &format!("{name}^{{commit}}"),
            ])
            .ok()
            .map(|out| String::from_utf8_lossy(&out).trim().to_owned())
    };
    let Some(tip) = commit(&format!("refs/heads/{}", job.branch))
        .or_else(|| commit(&format!("refs/remotes/origin/{}", job.branch)))
        .or_else(|| commit(&job.branch))
    else {
        return Ok(true);
    };
    if let Some(head) = merged_head.and_then(commit)
        && has_landed(&project, &head, &tip)?
    {
        return Ok(true);
    }
    for base in [
        format!("refs/heads/{local_base}"),
        format!("refs/remotes/origin/{local_base}"),
    ] {
        if let Some(base) = commit(&base)
            && has_landed(&project, &base, &tip)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A task's open pull request on GitHub, to merge.
struct OnGitHub<'a> {
    client: &'a std::sync::Arc<glint_github::Client>,
    remote: String,
    repo: glint_github::Repo,
    pull: glint_github::pulls::PullRequest,
}

/// Merges the task's branch: its pull request on GitHub when it has one, else locally.
fn merge_branch(
    job: &MergeJob,
    checkout: &Path,
    local_base: &str,
    github: Option<OnGitHub<'_>>,
) -> Result<(), MergeStop> {
    if let Some(OnGitHub {
        client,
        remote,
        repo,
        pull,
    }) = github
    {
        push(checkout, &job.config, &remote, &job.branch, job.locale).map_err(|why| {
            MergeStop::step(
                glint_tasks::fix::Step::Push,
                checkout,
                format!("git push -q -u {remote} {}", job.branch),
                why.to_string(),
            )
        })?;
        let head = glint_project::git::Repository::discover_with(checkout, job.config.git.clone())
            .ok()
            .flatten()
            .and_then(|repo| repo.run(["rev-parse", "HEAD"]).ok())
            .map(|out| String::from_utf8_lossy(&out).trim().to_owned())
            .unwrap_or(pull.head_sha.clone());
        client
            .merge_pull_request(&repo, pull.number, job.method, &head)
            // GitHub refuses a pull request it cannot merge (conflicts, checks, a review): that is
            // the builder's or the person's, not a fixer's.
            .map_err(|err| MergeStop {
                why: format!("{err:?}"),
                failure: None,
            })?;
        return Ok(());
    }
    let project = glint_project::git::Repository::discover_with(&job.root, job.config.git.clone())
        .map_err(|err| err.to_string())?
        .ok_or_else(|| {
            glint_l10n::tr!(job.locale, "The project is not a git repository.").to_string()
        })?;
    let worktree = glint_project::git::Repository::discover_with(checkout, job.config.git.clone())
        .map_err(|err| err.to_string())?
        .ok_or_else(|| {
            glint_l10n::tr!(job.locale, "The task's worktree is not there any more.").to_string()
        })?;
    let message = format!(
        "Merge task {}: {}",
        glint_tasks::format_number(job.number),
        job.title
    );
    use glint_project::git::merge::{MergeOutcome, merge};
    match merge(&project, &worktree, local_base, &message).map_err(|err| err.to_string())? {
        MergeOutcome::Merged { .. } | MergeOutcome::NothingToMerge => Ok(()),
        MergeOutcome::Conflicts { files } => Err(MergeStop {
            why: glint_l10n::tr!(
                job.locale,
                "The branch conflicts with {base} in {files}: send it back to the agent to resolve.",
                base = local_base,
                files = files
                    .iter()
                    .map(|f| f.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            failure: None,
        }),
    }
}

pub(super) fn task_prompt(
    prompt: String,
    agent: Agent,
    platform: glint_platform::Platform,
) -> String {
    if platform == glint_platform::Platform::Windows && agent == Agent::Codex {
        prompt
            .replace(r#""$GLINT" task"#, r#"& "$env:GLINT" task"#)
            .replace("$GLINT_TASK", "$env:GLINT_TASK")
    } else {
        prompt
    }
}

/// A failure of making a task's worktree here: its folder is the nearest one that exists above
/// where the worktree goes.
fn worktree_failure(
    root: &Path,
    name: &str,
    command: &str,
    error: impl std::fmt::Display,
    locale: glint_l10n::Locale,
) -> glint_tasks::fix::Failure {
    let target = root.join(".glint").join("worktrees").join(name);
    let folder = glint_tasks::fix::nearest_folder(&target).unwrap_or(root);
    glint_tasks::fix::Failure::new(
        glint_tasks::fix::Step::Worktree,
        glint_settings::settings::LOCAL_MACHINE,
        folder.display().to_string(),
        command,
        &glint_l10n::tr!(locale, "Could not make the worktree: {why}", why = error),
        None,
    )
}

/// A failure of starting a task's agent in `folder` on `machine`.
fn agent_start_failure(
    machine: &str,
    folder: &str,
    agent: Agent,
    cx: &App,
) -> glint_tasks::fix::Failure {
    glint_tasks::fix::Failure::new(
        glint_tasks::fix::Step::AgentStart,
        machine,
        folder,
        agent.as_str(),
        &glint_l10n::tr!(
            glint_ui::locale(cx),
            "Could not start the agent in {folder}.",
            folder = folder
        ),
        None,
    )
}

#[cfg(test)]
mod prompt_tests {
    use super::*;

    /// The agent's commands and the copy's paths are as its machine writes them, not this one.
    #[test]
    fn the_prompt_is_written_for_the_machine() {
        use glint_pickers::machines::{Placed, copies::CopyThere};
        let on = |shell: &str, folder: &str| Placed {
            machine: "pc".into(),
            task: "001-x".into(),
            branch: "glint/001-x".into(),
            project: "work/app".into(),
            worktree: "work/app/.glint/worktrees/001-x".into(),
            shell: shell.into(),
            copy: Some(CopyThere {
                guest: "1".into(),
                folder: folder.into(),
                checkout: "work/app/.glint/worktrees/001-x".into(),
                tasks: ".glint/tasks".into(),
            }),
            unfinished: false,
        };
        let windows = on(
            "windows:powershell",
            r"D:\work\app\.glint\guest-tasks\001-x",
        );
        let linux = on("linux:posix", "/home/me/work/app/.glint/guest-tasks/001-x");
        for (placed, platform, agent, words) in [
            (
                &windows,
                glint_platform::Platform::Windows,
                Agent::Codex,
                r#"In D:\work\app\.glint\guest-tasks\001-x run `& "$env:GLINT" task show`, then read D:\work\app\.glint\guest-tasks\001-x\notes\a.md."#,
            ),
            (
                &windows,
                glint_platform::Platform::Windows,
                Agent::Claude,
                r#"In D:\work\app\.glint\guest-tasks\001-x run `"$GLINT" task show`, then read D:\work\app\.glint\guest-tasks\001-x\notes\a.md."#,
            ),
            (
                &linux,
                glint_platform::Platform::Linux,
                Agent::Codex,
                r#"In /home/me/work/app/.glint/guest-tasks/001-x run `"$GLINT" task show`, then read /home/me/work/app/.glint/guest-tasks/001-x/notes/a.md."#,
            ),
        ] {
            let filled = fill(
                r#"In {task} run `"$GLINT" task show`, then read {spec}."#,
                &Filled {
                    task: &placed.in_copy("").expect("a copy"),
                    number: 1,
                    title: "X",
                    spec: &placed.in_copy("notes/a.md").expect("a copy"),
                    lessons: "",
                    base: "origin/main",
                    round: 1,
                },
            );
            assert_eq!(task_prompt(filled, agent, platform), words);
        }
    }

    #[test]
    fn windows_claude_keeps_bash() {
        use glint_platform::Platform::Windows;
        let bash = r#""$GLINT" task show"#;
        assert_eq!(task_prompt(bash.into(), Agent::Claude, Windows), bash);
        assert_eq!(
            task_prompt(bash.into(), Agent::Codex, Windows),
            r#"& "$env:GLINT" task show"#
        );
    }
}
