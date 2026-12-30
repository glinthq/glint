//! One request to several agents, each in its own worktree.
//!
//! A blank chat's place menu has a third row, Several Agents. With it picked, the runs line
//! under the field lists the runs (the chat's own agent first) and Send makes a worktree for
//! each, from one commit: the blank chat is run 1, the host opens the others as chats right
//! after it ([`AgentEvent::StartRuns`]). The runs of one request are a group: every run's
//! field has the runs strip on its top edge, the Compare tab lists them side by side, and
//! after one is merged the others' worktrees can go.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use glint_agent::{Agent, Attachment, EntryKind, Level};
use glint_kit::button::{Button, ButtonSize};
use glint_kit::dropdown_menu::DropdownMenu as _;
use glint_l10n::{Locale, tr, trn};
use glint_platform::num::saturate;
use glint_project::git::worktree as git_worktree;
use glint_ui::Says as _;
use glint_ui::{Card, IconName, icon};
use gpui_kit::base::Selectable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Task, WeakEntity, div, px,
};
use serde_json::{Value, json};

use super::worktree::{Place, StartState, WorktreeCardText};
use super::{AgentEvent, AgentView, last_picked};

/// The most runs of one request: each is a CLI, a worktree and its setup.
pub const MAX_RUNS: usize = 4;
/// The fewest: one run is a Worktree chat.
pub const MIN_RUNS: usize = 2;

/// One run of a request: an agent and its model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunPick {
    /// The agent.
    pub agent: Agent,
    /// Its model (empty or `"default"`: the agent's own).
    pub model: String,
}

impl RunPick {
    /// "Claude Code · Opus 5.5".
    pub fn label(&self) -> String {
        format!(
            "{} · {}",
            self.agent.product(),
            glint_agent::session::model_title(self.agent, &self.model)
        )
    }

    fn to_json(&self) -> Value {
        json!({ "agent": self.agent.as_str(), "model": self.model })
    }

    fn from_json(value: &Value, cx: &App) -> Option<Self> {
        let agent = glint_tools::agents::find(value.get("agent")?.as_str()?, cx)?;
        let model = value
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        Some(Self { agent, model })
    }
}

/// `glint.agent.runs`: the runs picked last, as the host read them from the settings.
#[derive(Clone, Debug, Default)]
pub struct KeptRuns(pub Vec<RunPick>);

impl gpui_kit::Global for KeptRuns {}

/// What a new Several Agents chat starts with from here on (the settings' word when a chat
/// opens; the runs line's when the person picks).
pub fn set_kept_runs(runs: Vec<RunPick>, cx: &mut App) {
    cx.set_global(KeptRuns(runs));
}

/// The groups of runs alive in this app: which chat is which run.
#[derive(Default)]
struct RunGroups(HashMap<String, Group>);

impl gpui_kit::Global for RunGroups {}

/// One request's runs.
#[derive(Clone, Default)]
struct Group {
    /// The request's first message: the Compare tab's title.
    title: String,
    /// "main at d7f0879": where every run started.
    from: String,
    /// The commit every run starts from.
    base_commit: Option<String>,
    picks: Vec<RunPick>,
    /// The chat of each run, as it opened (or came back after a restart).
    members: Vec<Option<WeakEntity<AgentView>>>,
    /// The run merged into the base, if one was.
    merged: Option<usize>,
    /// The person kept the other runs' worktrees after the merge.
    kept: bool,
    /// What removing the other runs' worktrees would lose, one line per run that loses
    /// something; `None` while it is read.
    loss: Option<Vec<String>>,
    /// The other runs' worktrees are being removed.
    removing: bool,
}

/// A chat's place in its group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunMember {
    /// The group's id.
    pub group: String,
    /// Which run, from 0.
    pub index: usize,
}

/// What the host gets to open the other runs ([`AgentEvent::StartRuns`]).
#[derive(Clone, Debug, PartialEq)]
pub struct RunsRequest {
    /// The group's id.
    pub group: String,
    /// Every run, the first being the chat that asks.
    pub picks: Vec<RunPick>,
    /// The first message, and what was attached to it.
    pub message: String,
    /// What was attached to the message.
    pub attachments: Vec<Attachment>,
}

/// How a run is doing, as its chip and its Compare row show it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    /// Its worktree is being made or set up.
    Starting,
    /// Its agent works.
    Working,
    /// Its agent waits for the person (a permission).
    Waiting,
    /// Its turn ended.
    Done,
    /// It failed: its worktree, its setup or its agent.
    Failed,
    /// Its chat was closed.
    Closed,
}

/// The runs line, as tests read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunsLineText {
    /// Each run's chip: its label, and whether × drops it.
    pub chips: Vec<(String, bool)>,
    /// Why + Add is dimmed, if it is.
    pub add_dimmed: Option<String>,
    /// What + Add lists: "Claude Code · Opus 5.5", every agent with each of its models.
    pub add_rows: Vec<String>,
}

/// The runs strip, as tests read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunsStripText {
    /// "Run 1 of 3", or "Merged Claude Code's run".
    pub label: String,
    /// Each run's chip: its label, its state, and whether it is this chat.
    pub chips: Vec<(String, RunState, bool)>,
}

/// One row of the Compare tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompareRow {
    /// "Claude Code".
    pub agent: String,
    /// "Opus 5.5".
    pub model: String,
    /// How it is doing.
    pub state: RunState,
    /// "Working · 4 min", "Done in 6 min", "Failed", "Waiting for you".
    pub state_text: String,
    /// "3 files +42 −7", "No changes", or "" before it is read.
    pub changes: String,
    /// "$0.42", or "—".
    pub cost: String,
    /// Why Merge and Review are dimmed, if they are.
    pub blocked: Option<String>,
    /// The run was merged into the base.
    pub merged: bool,
}

/// What a chat knows of several runs.
#[derive(Default)]
pub(super) struct RunsChat {
    /// This blank chat picked Several Agents.
    several: bool,
    /// The runs after the chat's own, while it is blank.
    others: Vec<RunPick>,
    /// Its place in a group, once it sent.
    pub(super) member: Option<RunMember>,
    /// When this run started (the Compare tab's times).
    started: Option<Instant>,
    /// The group as it was last told to this chat: what it keeps across a restart.
    copy: Option<Group>,
    /// This chat's own entity, once it joined: it is read as `self`, never through the
    /// group, while it is being updated.
    own: Option<gpui_kit::EntityId>,
    _loss_task: Option<Task<()>>,
    /// The request sent while where the runs start was still read: it goes once it is.
    held: Option<(String, Vec<Attachment>)>,
    /// It came back after a restart: a run with no turn in sight is idle, not starting.
    restored: bool,
}

/// A new group's id: the time, and a counter for two in one instant.
fn new_group_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_nanos())
        .unwrap_or_default();
    format!("{nanos:x}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// "4 min": whole minutes, at least one.
fn minutes(duration: Duration, locale: Locale) -> String {
    let minutes = (duration.as_secs() + 30) / 60;
    trn!(locale, minutes.max(1) as usize, "{n} min", "{n} min")
}

fn group_of(cx: &App, id: &str) -> Option<Group> {
    cx.try_global::<RunGroups>()?.0.get(id).cloned()
}

fn update_group(cx: &mut App, id: &str, change: impl FnOnce(&mut Group)) {
    if let Some(group) = cx.default_global::<RunGroups>().0.get_mut(id) {
        change(group);
    }
}

/// Every live chat of the group `id`, by run.
fn members_of(cx: &App, id: &str) -> Vec<Option<Entity<AgentView>>> {
    group_of(cx, id)
        .map(|group| {
            group
                .members
                .iter()
                .map(|member| member.as_ref().and_then(WeakEntity::upgrade))
                .collect()
        })
        .unwrap_or_default()
}

/// Redraws every chat of the group `id`, and anything that watches them.
fn notify_group(cx: &mut App, id: &str) {
    let copy = group_of(cx, id);
    for member in members_of(cx, id).into_iter().flatten() {
        member.update(cx, |chat, cx| {
            chat.runs.copy = copy.clone();
            cx.notify();
        });
    }
}

impl AgentView {
    // ----- picking -----

    /// This blank chat will send its first message to several agents.
    pub fn several_picked(&self) -> bool {
        self.runs.several && self.place() == Place::Worktree && self.runs.member.is_none()
    }

    /// The place menu's Several Agents row: worktrees for each run, the chat's own agent
    /// first, and the runs kept from last time after it.
    pub fn pick_runs(&mut self, cx: &mut Context<Self>) {
        if self.runs.member.is_some() || self.worktree.worktree.is_some() {
            return;
        }
        if matches!(self.worktree.start, Some(StartState::Unavailable(_))) {
            return;
        }
        self.worktree.picked = Some(Place::Worktree);
        if self.worktree.start.is_none() {
            self.read_start_point(cx);
        }
        self.runs.several = true;
        if self.runs.others.is_empty() {
            self.runs.others = self.first_others(cx);
        }
        cx.notify();
    }

    /// Back to one agent (the Local or Worktree row).
    pub(super) fn unpick_runs(&mut self) {
        self.runs.several = false;
    }

    /// The runs after the chat's own one when Several Agents is picked: the kept ones after
    /// the first, or else the next agent of the list with its model.
    fn first_others(&self, cx: &App) -> Vec<RunPick> {
        let kept = cx
            .try_global::<KeptRuns>()
            .map(|kept| kept.0.clone())
            .unwrap_or_default();
        // The kept runs after the chat's own: the first kept run of the chat's agent stands
        // for it, whichever place it had (the last runs may have started from another
        // agent's chat).
        let own = self.agent();
        let mut kept = kept;
        match kept.iter().position(|pick| pick.agent == own) {
            Some(mine) => {
                kept.remove(mine);
            }
            None => {
                kept.truncate(MAX_RUNS - 1);
            }
        }
        let mut others: Vec<RunPick> = kept.into_iter().take(MAX_RUNS - 1).collect();
        if others.is_empty() {
            let next = glint_tools::agents::list(cx)
                .into_iter()
                .map(|info| info.agent)
                .find(|agent| *agent != own)
                .unwrap_or(own);
            others.push(RunPick {
                agent: next,
                model: last_picked(next, cx).model,
            });
        }
        others
    }

    /// What + Add lists, as it says it: each agent's models, and an agent that is not
    /// installed (or lacks what it needs) once, marked as the agent cards mark it.
    pub fn add_rows(&self, cx: &App) -> Vec<String> {
        let locale = glint_ui::locale(cx);
        addable(self, cx)
            .into_iter()
            .map(|pick| match self.card_label(pick.agent) {
                Some(lack) => format!(
                    "{} · {}",
                    pick.agent.product(),
                    glint_l10n::translate(locale, lack)
                ),
                None => pick.label(),
            })
            .collect()
    }

    /// The chat's own run: its agent and model.
    fn own_pick(&self) -> RunPick {
        RunPick {
            agent: self.agent(),
            model: self.session.model().to_owned(),
        }
    }

    /// Every run, the chat's own first.
    pub fn run_picks(&self) -> Vec<RunPick> {
        std::iter::once(self.own_pick())
            .chain(self.runs.others.iter().cloned())
            .collect()
    }

    /// + Add's row: one more run.
    pub fn add_run(&mut self, pick: RunPick, cx: &mut Context<Self>) {
        if !self.several_picked() || self.run_picks().len() >= MAX_RUNS {
            return;
        }
        self.runs.others.push(pick);
        cx.emit(AgentEvent::RunsPicked(self.run_picks()));
        cx.notify();
    }

    /// A run's ×: `index` counts every run, the chat's own being 0 (which has none).
    pub fn drop_run(&mut self, index: usize, cx: &mut Context<Self>) {
        if index == 0 || self.run_picks().len() <= MIN_RUNS || index > self.runs.others.len() {
            return;
        }
        self.runs.others.remove(index - 1);
        cx.emit(AgentEvent::RunsPicked(self.run_picks()));
        cx.notify();
    }

    /// What the runs line shows, while Several Agents is picked.
    pub fn runs_line(&self, cx: &App) -> Option<RunsLineText> {
        if !self.several_picked() || !self.holds_nothing() {
            return None;
        }
        let locale = glint_ui::locale(cx);
        let picks = self.run_picks();
        let removable = picks.len() > MIN_RUNS;
        Some(RunsLineText {
            chips: picks
                .iter()
                .enumerate()
                .map(|(index, pick)| (pick.label(), index > 0 && removable))
                .collect(),
            add_dimmed: (picks.len() >= MAX_RUNS)
                .then(|| tr!(locale, "Four runs at most.").to_string()),
            add_rows: self.add_rows(cx),
        })
    }

    /// The faint line under the field: "Starts 2 worktrees from main at d7f0879".
    pub(super) fn runs_note(&self, locale: Locale) -> Option<String> {
        if !self.several_picked() || !self.holds_nothing() {
            return None;
        }
        let Some(StartState::Ready(point)) = &self.worktree.start else {
            return None;
        };
        let count = self.run_picks().len();
        let from = start_label(locale, point.branch.as_deref(), &point.commit);
        let mut note = trn!(
            locale,
            count,
            "Starts {n} worktree from {from}",
            "Starts {n} worktrees from {from}",
            from = from
        );
        // What is not committed stays in the project: no run sees it.
        if point.uncommitted > 0 {
            note.push_str(" · ");
            note.push_str(&trn!(
                locale,
                point.uncommitted,
                "{n} uncommitted change stays in the project",
                "{n} uncommitted changes stay in the project"
            ));
        }
        Some(note)
    }

    /// The faint line under a blank Worktree or Several Agents chat's field.
    pub fn start_note_text(&self, cx: &App) -> Option<String> {
        self.runs_note(glint_ui::locale(cx))
            .or_else(|| self.start_note())
    }

    // ----- sending -----

    /// The first message of a Several Agents chat: this chat becomes run 1 of a new group,
    /// and the host opens the others. `None`: one agent, as usual. `Some`: the worktree name's
    /// agent part and the commit every run starts from.
    /// Holds a Several Agents request sent while where the runs start is read, so that
    /// every run starts from that commit and the Compare tab can name it.
    pub(super) fn hold_runs(&mut self, text: &str, attachments: &[Attachment]) -> bool {
        let reading = self.runs.member.is_none()
            && self.several_picked()
            && self.worktree.start_reading
            && !matches!(self.worktree.start, Some(StartState::Ready(_)));
        if reading {
            self.runs.held = Some((text.to_owned(), attachments.to_vec()));
        }
        reading
    }

    /// Sends the request held while where the runs start was read.
    pub(super) fn release_held_runs(&mut self, cx: &mut Context<Self>) {
        let Some((text, attachments)) = self.runs.held.take() else {
            return;
        };
        // No worktree can be made here: the request goes to no agent, not to one in the
        // project folder, and the field gets it back.
        if let Some(StartState::Unavailable(reason)) = &self.worktree.start {
            let reason = reason.clone();
            self.session.note_error(tr!(
                glint_ui::locale(cx),
                "Not sent to several agents: {reason}",
                reason = reason
            ));
            self.attachments = attachments;
            self.draft_back = Some(text);
            self.sync(cx);
            cx.notify();
            return;
        }
        self.attachments = attachments;
        self.send(&text, cx);
    }

    pub(super) fn begin_runs(
        &mut self,
        text: &str,
        attachments: &[Attachment],
        cx: &mut Context<Self>,
    ) -> Option<git_worktree::RunPlace> {
        if let Some(member) = &self.runs.member {
            // A run the host opened: its group is set already.
            let group = group_of(cx, &member.group)?;
            let agent = self.agent();
            return Some(git_worktree::RunPlace {
                agent: agent.as_str().to_owned(),
                base_commit: group.base_commit,
                same_before: group
                    .picks
                    .iter()
                    .take(member.index)
                    .filter(|pick| pick.agent == agent)
                    .count(),
            });
        }
        if !self.several_picked() {
            return None;
        }
        let picks = self.run_picks();
        let (from, base_commit) = match &self.worktree.start {
            Some(StartState::Ready(point)) => (
                start_label(glint_ui::locale(cx), point.branch.as_deref(), &point.commit),
                Some(point.commit.clone()),
            ),
            _ => (String::new(), None),
        };
        let id = new_group_id();
        cx.default_global::<RunGroups>().0.insert(
            id.clone(),
            Group {
                title: text.lines().next().unwrap_or_default().to_owned(),
                from,
                base_commit: base_commit.clone(),
                members: vec![None; picks.len()],
                picks: picks.clone(),
                ..Group::default()
            },
        );
        self.join_group(
            RunMember {
                group: id.clone(),
                index: 0,
            },
            cx,
        );
        cx.emit(AgentEvent::StartRuns(RunsRequest {
            group: id,
            picks,
            message: text.to_owned(),
            attachments: attachments.to_vec(),
        }));
        Some(git_worktree::RunPlace {
            agent: self.agent().as_str().to_owned(),
            base_commit,
            same_before: 0,
        })
    }

    /// A run the host opened for `request` (index 1 or more): it joins the group, picks its
    /// agent's model, and sends the same message with the same attachments.
    pub fn start_run(&mut self, request: &RunsRequest, index: usize, cx: &mut Context<Self>) {
        let Some(pick) = request.picks.get(index) else {
            return;
        };
        if !self.holds_nothing() || self.runs.member.is_some() {
            return;
        }
        self.set_run_model(pick, cx);
        self.start_in(Place::Worktree, cx);
        self.join_group(
            RunMember {
                group: request.group.clone(),
                index,
            },
            cx,
        );
        self.attachments = request.attachments.clone();
        self.send(&request.message, cx);
    }

    /// Starts the chat with `pick`'s agent and model.
    fn set_run_model(&mut self, pick: &RunPick, cx: &mut Context<Self>) {
        let mut preferences = self.preferences();
        preferences.agent = pick.agent;
        preferences.model = pick.model.clone();
        self.set_preferences(&preferences, cx);
        if self.agent() == pick.agent && !pick.model.is_empty() {
            self.session.set_model(&pick.model);
        }
    }

    fn join_group(&mut self, member: RunMember, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        let id = member.group.clone();
        update_group(cx, &id, |group| {
            if let Some(slot) = group.members.get_mut(member.index) {
                *slot = Some(weak);
            }
        });
        self.runs.copy = group_of(cx, &member.group);
        self.runs.own = Some(cx.entity_id());
        self.runs.member = Some(member);
        self.runs.several = false;
        self.runs.started.get_or_insert_with(Instant::now);
        cx.defer(move |cx| notify_group(cx, &id));
    }

    /// The chat's group changed (its state, a merge): the others redraw.
    pub(super) fn runs_changed(&self, cx: &mut Context<Self>) {
        if let Some(member) = &self.runs.member {
            let id = member.group.clone();
            // After this update: the others read this chat as it is now.
            cx.defer(move |cx| notify_group(cx, &id));
        }
    }

    // ----- the group -----

    /// The group this chat is a run of.
    pub fn run_member(&self) -> Option<&RunMember> {
        self.runs.member.as_ref()
    }

    /// How this run is doing.
    pub fn run_state(&self) -> RunState {
        if self.worktree.worktree.is_none() {
            let failed = self.session.thread().entries().iter().any(|entry| {
                matches!(
                    entry.kind,
                    EntryKind::Notice {
                        level: Level::Error,
                        ..
                    }
                )
            });
            return if failed || self.worktree.ended.is_some() {
                RunState::Failed
            } else {
                RunState::Starting
            };
        }
        if self.setup_step_failed() {
            return RunState::Failed;
        }
        if self.setup_running() {
            return RunState::Starting;
        }
        let thread = self.session.thread();
        if self.is_working() {
            return if thread.pending_permissions().is_empty() {
                RunState::Working
            } else {
                RunState::Waiting
            };
        }
        let last_end = thread
            .entries()
            .iter()
            .rev()
            .find_map(|entry| match &entry.kind {
                EntryKind::TurnEnd(end) => Some(end.clone()),
                _ => None,
            });
        match last_end {
            Some(end) if end.error.is_some() => RunState::Failed,
            Some(_) => RunState::Done,
            None => {
                // The agent could not start: its card or its error says why.
                let failed = thread.entries().iter().any(|entry| {
                    matches!(
                        entry.kind,
                        EntryKind::Notice {
                            level: Level::Error,
                            ..
                        }
                    )
                }) || self.start_failed();
                if failed {
                    RunState::Failed
                } else if self.runs.restored && !self.worktree_pending() {
                    // Back after a restart, its conversation not read again yet.
                    RunState::Done
                } else {
                    RunState::Starting
                }
            }
        }
    }

    /// The run's agent could not start: what it lacks is on its card (an added agent's,
    /// or the install card of a CLI that is not installed).
    fn start_failed(&self) -> bool {
        self.lacks().is_some() || self.offers_install()
    }

    /// The runs strip on the field's top edge, for a chat of a group.
    pub fn runs_strip(&self, cx: &App) -> Option<RunsStripText> {
        let member = self.runs.member.as_ref()?;
        let group = group_of(cx, &member.group)?;
        let locale = glint_ui::locale(cx);
        let members = members_of(cx, &member.group);
        let label = match group.merged.and_then(|index| group.picks.get(index)) {
            Some(merged) => tr!(
                locale,
                "Merged {agent}'s run",
                agent = merged.agent.product()
            ),
            None => tr!(
                locale,
                "Run {index} of {count}",
                index = member.index + 1,
                count = group.picks.len()
            ),
        };
        let chips = group
            .picks
            .iter()
            .enumerate()
            .map(|(index, pick)| {
                let state = if index == member.index {
                    self.run_state()
                } else {
                    members
                        .get(index)
                        .cloned()
                        .flatten()
                        .map_or(RunState::Closed, |chat| chat.read(cx).run_state())
                };
                (pick.label(), state, index == member.index)
            })
            .collect();
        Some(RunsStripText { label, chips })
    }

    /// A chip of the strip: that run's chat comes to the front.
    pub fn show_run(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(member) = &self.runs.member else {
            return;
        };
        if index == member.index {
            return;
        }
        if let Some(Some(chat)) = members_of(cx, &member.group).get(index).cloned() {
            chat.update(cx, |_, cx| cx.emit(AgentEvent::BringToFront));
        }
    }

    /// Compare in the strip, and `glint.agent.compareRuns`.
    pub fn compare_runs(&mut self, cx: &mut Context<Self>) {
        if let Some(member) = &self.runs.member {
            cx.emit(AgentEvent::CompareRuns {
                group: member.group.clone(),
            });
        }
    }

    /// The Compare tab's title for this chat's group: "Compare · Fix the caret blink".
    pub fn compare_title(group: &str, cx: &App) -> Option<String> {
        let group = group_of(cx, group)?;
        Some(format!(
            "{} · {}",
            tr!(glint_ui::locale(cx), "Compare", in "tab"),
            group.title
        ))
    }

    // ----- after a merge -----

    /// This run was merged into the base: the others' worktrees can go now.
    pub(super) fn run_merged(&mut self, cx: &mut Context<Self>) {
        let Some(member) = self.runs.member.clone() else {
            return;
        };
        update_group(cx, &member.group, |group| {
            group.merged = Some(member.index);
            group.loss = None;
        });
        self.refresh_loss(cx);
        self.runs_changed(cx);
    }

    /// Reads what the other runs would lose, for every card that asks: after a merge, and
    /// when a run of a merged group comes back after a restart (the loss is not saved). It
    /// is read again when the card's Remove Worktrees is pressed.
    fn refresh_loss(&mut self, cx: &mut Context<Self>) {
        let Some(member) = self.runs.member.clone() else {
            return;
        };
        let others = self.others_to_remove(cx);
        let read = self.read_loss(&others, cx);
        let id = member.group;
        self.runs._loss_task = Some(cx.spawn(async move |_, cx| {
            let (loss, _) = read.await;
            cx.update(|cx| {
                update_group(cx, &id, |group| group.loss = Some(loss));
                notify_group(cx, &id);
            });
        }));
    }

    /// Reads, in the background, what removing the worktrees of `others` would lose, as the
    /// card says it: a line for each run that would lose something or whose changes could
    /// not be read, named by its agent and branch; and whether any could not be read.
    fn read_loss(
        &self,
        others: &[Entity<AgentView>],
        cx: &mut Context<Self>,
    ) -> Task<(Vec<String>, bool)> {
        let own = cx.entity_id();
        let inputs: Vec<(
            String,
            String,
            std::path::PathBuf,
            glint_project::git::GitOptions,
        )> = others
            .iter()
            .filter_map(|chat| {
                let chat = if chat.entity_id() == own {
                    &*self
                } else {
                    chat.read(cx)
                };
                let worktree = chat.worktree.worktree.clone()?;
                Some((
                    chat.agent().product().to_owned(),
                    worktree.branch,
                    worktree.path,
                    chat.worktree.options.git.clone(),
                ))
            })
            .collect();
        let locale = glint_ui::locale(cx);
        cx.background_spawn(async move {
            let mut failed = false;
            let lines = inputs
                .into_iter()
                .filter_map(|(agent, branch, path, git)| {
                    let mut line = tr!(
                        locale,
                        "{agent}'s run on {branch}:",
                        agent = agent,
                        branch = branch
                    );
                    let loss = match git_worktree::removal_loss(&path, &git) {
                        Ok(loss) => loss,
                        Err(_) => {
                            // Not read is not "nothing to lose": the run is named, and
                            // Remove Worktrees does not remove on it.
                            failed = true;
                            line.push(' ');
                            line.push_str(tr!(locale, "what it changed could not be read"));
                            return Some(line);
                        }
                    };
                    let files = loss.uncommitted.len();
                    if files == 0 && loss.unmerged_commits == 0 {
                        return None;
                    }
                    if files > 0 {
                        line.push(' ');
                        line.push_str(&trn!(
                            locale,
                            files,
                            "{n} changed file that is not committed",
                            "{n} changed files that are not committed"
                        ));
                    }
                    if loss.unmerged_commits > 0 {
                        line.push(' ');
                        line.push_str(&trn!(
                            locale,
                            loss.unmerged_commits,
                            "{n} commit not merged",
                            "{n} commits not merged"
                        ));
                    }
                    Some(line)
                })
                .collect::<Vec<_>>();
            (lines, failed)
        })
    }

    /// The other runs whose worktrees would go: still there, not being removed, not this
    /// group's merged one.
    fn others_to_remove(&self, cx: &App) -> Vec<Entity<AgentView>> {
        let Some(member) = &self.runs.member else {
            return Vec::new();
        };
        let Some(group) = group_of(cx, &member.group) else {
            return Vec::new();
        };
        members_of(cx, &member.group)
            .into_iter()
            .enumerate()
            .filter(|(index, _)| Some(*index) != group.merged)
            .filter_map(|(_, chat)| chat)
            .filter(|chat| {
                let chat = if Some(chat.entity_id()) == self.runs.own {
                    self
                } else {
                    chat.read(cx)
                };
                chat.worktree.worktree.is_some()
                    && chat.worktree.ended.is_none()
                    && !chat.worktree.removing
                    && !chat.cleanup_pending()
            })
            .collect()
    }

    /// The first of the other runs still at work, by its agent's name: their worktrees go
    /// only once it is done, or what it writes next would go unnamed.
    fn other_at_work(&self, others: &[Entity<AgentView>], cx: &App) -> Option<String> {
        others.iter().find_map(|chat| {
            let chat = if Some(chat.entity_id()) == self.runs.own {
                self
            } else {
                chat.read(cx)
            };
            matches!(chat.run_state(), RunState::Starting | RunState::Working)
                .then(|| chat.agent().product().to_owned())
        })
    }

    /// The card after a merge, above every run's field: remove the others' worktrees, or
    /// keep them. Remove Worktrees is dimmed while what they would lose is read, and while
    /// one of them is at work.
    pub fn runs_card(&self, cx: &App) -> Option<WorktreeCardText> {
        let member = self.runs.member.as_ref()?;
        let group = group_of(cx, &member.group)?;
        group.merged?;
        if group.kept {
            return None;
        }
        let others = self.others_to_remove(cx);
        if others.is_empty() {
            return None;
        }
        let locale = glint_ui::locale(cx);
        let mut lines = vec![trn!(
            locale,
            others.len(),
            "{n} worktree, its branch and its chat's changes",
            "{n} worktrees, their branches and their chats' changes"
        )];
        lines.extend(group.loss.clone().unwrap_or_default());
        let at_work = self.other_at_work(&others, cx);
        if let Some(agent) = &at_work {
            lines.push(tr!(
                locale,
                "Remove them when {agent} is done.",
                agent = agent
            ));
        }
        let remove = tr!(locale, "Remove Worktrees").to_string();
        let dimmed = at_work.is_some() || group.loss.is_none() || group.removing;
        Some(WorktreeCardText {
            title: tr!(locale, "Remove the other runs' worktrees?").to_string(),
            lines,
            buttons: vec![
                if dimmed {
                    format!("{remove} (dimmed)")
                } else {
                    remove
                },
                tr!(locale, "Keep Them").to_string(),
            ],
        })
    }

    /// The card's Remove Worktrees: what the others would lose is read again; if it is what
    /// the card said, every other run's worktree goes, its cleanup first. If it changed, or
    /// could not be read, the card says so and nothing goes.
    pub fn remove_other_runs(&mut self, cx: &mut Context<Self>) {
        let Some(member) = self.runs.member.clone() else {
            return;
        };
        let Some(group) = group_of(cx, &member.group) else {
            return;
        };
        let others = self.others_to_remove(cx);
        let Some(shown) = group.loss.clone() else {
            return;
        };
        if others.is_empty() || group.removing || self.other_at_work(&others, cx).is_some() {
            return;
        }
        update_group(cx, &member.group, |group| group.removing = true);
        let read = self.read_loss(&others, cx);
        let id = member.group.clone();
        let task = cx.spawn(async move |this, cx| {
            let (loss, failed) = read.await;
            let gone = this
                .update(cx, |this, cx| {
                    let same = !failed && loss == shown;
                    update_group(cx, &id, |group| {
                        group.removing = false;
                        group.loss = Some(loss);
                    });
                    if same {
                        let own = cx.entity_id();
                        for chat in others {
                            // The card may be this chat's own: it is being updated already.
                            if chat.entity_id() == own {
                                this.remove_own_worktree(cx);
                            } else {
                                chat.update(cx, |chat, cx| chat.remove_own_worktree(cx));
                            }
                        }
                    }
                    let id = id.clone();
                    cx.defer(move |cx| notify_group(cx, &id));
                })
                .is_err();
            // The chat that asked is gone: the others' cards offer the removal again.
            if gone {
                cx.update(|cx| {
                    update_group(cx, &id, |group| group.removing = false);
                    notify_group(cx, &id);
                });
            }
        });
        task.detach();
        let id = member.group;
        cx.defer(move |cx| notify_group(cx, &id));
    }

    /// The card's Keep Them.
    pub fn keep_other_runs(&mut self, cx: &mut Context<Self>) {
        if let Some(member) = &self.runs.member {
            let id = member.group.clone();
            update_group(cx, &id, |group| group.kept = true);
            cx.defer(move |cx| notify_group(cx, &id));
        }
    }

    // ----- the Compare tab -----

    /// The Compare tab's header: "3 runs from main at d7f0879".
    pub fn compare_header(group: &str, cx: &App) -> Option<String> {
        let group = group_of(cx, group)?;
        let locale = glint_ui::locale(cx);
        Some(trn!(
            locale,
            group.picks.len(),
            "{n} run from {from}",
            "{n} runs from {from}",
            from = group.from
        ))
    }

    /// The Compare tab's rows: each run of the group `group`.
    pub fn compare_rows(group: &str, cx: &App) -> Vec<CompareRow> {
        let Some(found) = group_of(cx, group) else {
            return Vec::new();
        };
        let locale = glint_ui::locale(cx);
        let members = members_of(cx, group);
        found
            .picks
            .iter()
            .enumerate()
            .map(|(index, pick)| {
                let chat = members.get(index).cloned().flatten();
                let (state, state_text, changes, cost, blocked) = match &chat {
                    Some(chat) => chat.read(cx).compare_cells(locale),
                    None => (
                        RunState::Closed,
                        tr!(locale, "Closed").to_string(),
                        String::new(),
                        "—".to_owned(),
                        None,
                    ),
                };
                CompareRow {
                    agent: pick.agent.product().to_owned(),
                    model: glint_agent::session::model_title(pick.agent, &pick.model),
                    state,
                    state_text,
                    changes,
                    cost,
                    blocked,
                    merged: found.merged == Some(index),
                }
            })
            .collect()
    }

    fn compare_cells(&self, locale: Locale) -> (RunState, String, String, String, Option<String>) {
        let state = self.run_state();
        let thread = self.session.thread();
        let worked: Duration = thread
            .entries()
            .iter()
            .filter_map(|entry| match &entry.kind {
                EntryKind::TurnEnd(end) => Some(end.duration),
                _ => None,
            })
            .sum();
        let since = self
            .runs
            .started
            .map(|started| started.elapsed())
            .unwrap_or_default();
        let state_text = match state {
            RunState::Starting => tr!(locale, "Starting").to_string(),
            RunState::Working => {
                tr!(locale, "Working · {time}", time = minutes(since, locale))
            }
            RunState::Waiting => tr!(locale, "Waiting for you").to_string(),
            RunState::Done => {
                tr!(locale, "Done in {time}", time = minutes(worked, locale))
            }
            RunState::Failed => tr!(locale, "Failed").to_string(),
            RunState::Closed => tr!(locale, "Closed").to_string(),
        };
        let changes = match &self.worktree.preview {
            Some(preview) if preview.files.is_empty() => tr!(locale, "No changes").to_string(),
            Some(preview) => {
                let (added, removed) = preview.line_totals();
                format!(
                    "{} +{added} −{removed}",
                    trn!(locale, preview.files.len(), "{n} file", "{n} files")
                )
            }
            None => String::new(),
        };
        let spent = thread.cost_usd();
        let cost = if spent >= 0.005 {
            format!("${spent:.2}")
        } else {
            "—".to_owned()
        };
        // A run that changed nothing has nothing to review or merge.
        let unchanged = self
            .worktree
            .preview
            .as_ref()
            .is_some_and(|preview| preview.files.is_empty());
        let blocked = self.merge_blocked().or_else(|| {
            unchanged.then(|| {
                tr!(
                    locale,
                    "{agent} changed nothing to merge.",
                    agent = self.agent().product()
                )
            })
        });
        (state, state_text, changes, cost, blocked)
    }

    /// The Compare tab's Review for this run.
    pub fn compare_review(&mut self, cx: &mut Context<Self>) {
        self.review_worktree(cx);
    }

    // ----- restart -----

    /// What a chat of a group keeps across a restart.
    pub(super) fn runs_state(&self) -> Option<Value> {
        let member = self.runs.member.as_ref()?;
        let group = self.runs.copy.as_ref()?;
        Some(json!({
            "group": member.group,
            "index": member.index,
            "title": group.title,
            "from": group.from,
            "base": group.base_commit,
            "picks": group.picks.iter().map(RunPick::to_json).collect::<Vec<_>>(),
            "merged": group.merged,
            "kept": group.kept,
        }))
    }

    /// A chat of a group comes back after a restart: it takes its place again.
    pub(super) fn restore_runs(&mut self, state: &Value, cx: &mut Context<Self>) {
        let Some(id) = state.get("group").and_then(Value::as_str) else {
            return;
        };
        let Some(index) = state
            .get("index")
            .and_then(Value::as_u64)
            .map(saturate::<usize>)
        else {
            return;
        };
        let saved = state
            .get("picks")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let picks: Vec<RunPick> = saved
            .iter()
            .filter_map(|pick| RunPick::from_json(pick, cx))
            .collect();
        // A run whose agent is gone (an added agent removed) would shift every run after
        // it: the chat comes back as a worktree chat of its own, not a run of a group.
        if picks.len() != saved.len() || index >= picks.len() {
            return;
        }
        let text = |key: &str| {
            state
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let merged = state
            .get("merged")
            .and_then(Value::as_u64)
            .map(saturate::<usize>);
        let groups = cx.default_global::<RunGroups>();
        let group = groups.0.entry(id.to_owned()).or_insert_with(|| Group {
            title: text("title"),
            from: text("from"),
            base_commit: state.get("base").and_then(Value::as_str).map(str::to_owned),
            members: vec![None; picks.len()],
            picks: picks.clone(),
            merged,
            ..Group::default()
        });
        if group.merged.is_none() {
            group.merged = merged;
        }
        // Keep Them, answered before the restart, is not asked again.
        group.kept |= state.get("kept").and_then(Value::as_bool).unwrap_or(false);
        let unanswered = group.merged.is_some() && !group.kept;
        self.runs.restored = true;
        self.join_group(
            RunMember {
                group: id.to_owned(),
                index,
            },
            cx,
        );
        // A merged group whose card was not answered: what the others would lose is read
        // again, as each run comes back, so the card can offer the removal.
        if unanswered {
            self.refresh_loss(cx);
        }
    }

    // ----- drawing -----

    /// The runs line under a blank Several Agents chat's field.
    pub(super) fn render_runs_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let line = self.runs_line(cx)?;
        let picks = self.run_picks();
        let addable = addable(self, cx);
        let this = cx.entity().downgrade();
        let add_dimmed = line.add_dimmed.clone();
        let mut row = div()
            .id("agent-runs-line")
            .debug_selector(|| "agent-runs-line".into())
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .px(px(4.))
            .pt(px(4.));
        for (index, (pick, (label, removable))) in picks.iter().zip(line.chips).enumerate() {
            row = row.child(
                glint_kit::badge::Badge::new()
                    .outline()
                    .gap(px(4.))
                    // As high as the button in it.
                    .when(removable, |chip| chip.h(px(23.)).pr(px(1.)))
                    .child(glint_tools::agents::mark(pick.agent, px(14.), cx))
                    .child(label)
                    .when(removable, |chip| {
                        chip.child(
                            Button::new(("agent-run-drop", index))
                                .ghost()
                                .size(ButtonSize::IconXs)
                                .icon(IconName::X)
                                .says(tr!(glint_ui::locale(cx), "Remove this run").to_string())
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.drop_run(index, cx)),
                                ),
                        )
                    }),
            );
        }
        let add_labels = self.add_rows(cx);
        let add = Button::new("agent-runs-add")
            .ghost()
            .xsmall()
            .icon(IconName::Plus)
            .label(tr!(glint_ui::locale(cx), "Add").to_string())
            .disabled(add_dimmed.is_some())
            .when_some(add_dimmed, |button, reason| button.says(reason))
            .dropdown_menu_with_anchor(gpui_kit::Anchor::BottomLeft, move |mut menu, _, _| {
                for (index, pick) in addable.iter().enumerate() {
                    let this = this.clone();
                    let pick = pick.clone();
                    let label = add_labels
                        .get(index)
                        .cloned()
                        .unwrap_or_else(|| pick.label());
                    menu = menu.item(
                        glint_kit::menu::PopupMenuItem::new(SharedString::from(label)).on_click(
                            move |_, _, cx| {
                                let pick = pick.clone();
                                this.update(cx, |this, cx| this.add_run(pick, cx)).ok();
                            },
                        ),
                    );
                }
                menu
            });
        Some(row.child(add).into_any_element())
    }

    /// The runs strip, first on the field's top edge.
    pub(super) fn render_runs_strip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let strip = self.runs_strip(cx)?;
        let member = self.runs.member.clone()?;
        let group = group_of(cx, &member.group)?;
        let t = glint_theme::theme(cx).clone();
        let mut row = crate::agent::tab_bar("agent-runs-strip", &t)
            .flex_wrap()
            .child(
                div()
                    .flex_none()
                    .text_color(t.text.secondary)
                    .child(strip.label.clone()),
            );
        for (index, (pick, (label, state, current))) in
            group.picks.iter().zip(strip.chips).enumerate()
        {
            let state_mark: AnyElement = match state {
                // The merged run says so, not only that its turn ended.
                _ if group.merged == Some(index) => {
                    icon(IconName::GitMerge, px(12.), t.git.added).into_any_element()
                }
                RunState::Working | RunState::Starting => {
                    glint_ui::spinner(px(12.), t.text.muted, cx)
                }
                RunState::Done => icon(IconName::Check, px(12.), t.git.added).into_any_element(),
                RunState::Failed => icon(IconName::X, px(12.), t.git.deleted).into_any_element(),
                RunState::Waiting => div()
                    .text_color(t.git.modified)
                    .child("!")
                    .into_any_element(),
                RunState::Closed => div().into_any_element(),
            };
            // Each run by its agent and model, with its state; this chat's own is selected.
            row = row.child(
                Button::new(("agent-runs-strip-chip", index))
                    .outline()
                    .xsmall()
                    .selected(current)
                    .accessibility_label(label)
                    .child(glint_tools::agents::mark(pick.agent, px(14.), cx))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(t.text.secondary)
                            .child(chip_label(&group.picks, index)),
                    )
                    .child(state_mark)
                    .on_click(cx.listener(move |this, _, _, cx| this.show_run(index, cx))),
            );
        }
        row = row.child(div().flex_1()).child(
            Button::new("agent-runs-compare")
                .outline()
                .xsmall()
                .icon(IconName::GitCompare)
                .label(tr!(glint_ui::locale(cx), "Compare").to_string())
                .on_click(cx.listener(|this, _, _, cx| this.compare_runs(cx))),
        );
        Some(row.into_any_element())
    }

    /// The card after a merge, above the field.
    pub(super) fn render_runs_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let card = self.runs_card(cx)?;
        let t = glint_theme::theme(cx).clone();
        Some(
            Card::new("agent-runs-card")
                .debug_selector(|| "agent-runs-card".into())
                .mb(px(6.))
                .text_size(t.font.ui_size_sm)
                .title(
                    icon(IconName::GitMerge, px(14.), t.text.muted),
                    card.title.clone(),
                )
                .children(
                    card.lines
                        .iter()
                        .map(|line| div().text_color(t.text.muted).child(line.clone())),
                )
                .actions([
                    Button::new("agent-runs-remove")
                        .danger()
                        .xsmall()
                        .label(card.buttons[0].trim_end_matches(" (dimmed)").to_owned())
                        .disabled(card.buttons[0].ends_with(" (dimmed)"))
                        .on_click(cx.listener(|this, _, _, cx| this.remove_other_runs(cx))),
                    Button::new("agent-runs-keep")
                        .outline()
                        .xsmall()
                        .label(card.buttons[1].clone())
                        .on_click(cx.listener(|this, _, _, cx| this.keep_other_runs(cx))),
                ])
                .into_any_element(),
        )
    }
}

/// A strip chip's short name: the agent, or its model when the agent runs more than once
/// in the group (the mark says the agent; the tooltip and reader get the whole label).
fn chip_label(picks: &[RunPick], index: usize) -> String {
    let Some(pick) = picks.get(index) else {
        return String::new();
    };
    if picks
        .iter()
        .filter(|other| other.agent == pick.agent)
        .count()
        > 1
    {
        glint_agent::session::model_title(pick.agent, &pick.model)
    } else {
        pick.agent.product().to_owned()
    }
}

/// "main at d7f0879", or the commit alone from a detached `HEAD`.
fn start_label(locale: Locale, branch: Option<&str>, commit: &str) -> String {
    let short: String = commit.chars().take(7).collect();
    match branch {
        Some(branch) => tr!(
            locale,
            "{branch} at {commit}",
            branch = branch,
            commit = short
        ),
        None => short,
    }
}

/// What + Add lists: every agent of the list with each model it is known to have (or its
/// own default), as the model menu lists them.
fn addable(view: &AgentView, cx: &App) -> Vec<RunPick> {
    let mut rows = Vec::new();
    for info in glint_tools::agents::list(cx) {
        let models = glint_agent::session::known_models(info.agent);
        // An agent that cannot start has one row, which says what it lacks.
        if models.is_empty() || view.card_label(info.agent).is_some() {
            rows.push(RunPick {
                agent: info.agent,
                model: String::new(),
            });
            continue;
        }
        for model in models {
            rows.push(RunPick {
                agent: info.agent,
                model: model.value,
            });
        }
    }
    rows
}

/// The chat of run `index` of the group `group`, while it is open.
pub fn group_member(group: &str, index: usize, cx: &App) -> Option<Entity<AgentView>> {
    members_of(cx, group).get(index).cloned().flatten()
}

/// Forgets every group of runs, as quitting the app does: a test of a restart starts
/// from what the chats saved alone.
pub fn forget_run_groups(cx: &mut App) {
    cx.set_global(RunGroups::default());
}

/// Whether the group `group` is known in this app (its runs opened, or came back).
pub fn group_exists(group: &str, cx: &App) -> bool {
    group_of(cx, group).is_some()
}
