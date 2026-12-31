//! The task panel: the task of the tab in front, on the right.
//!
//! [`Overview::of`] works out what the Overview shows, and [`tabs`] which of the panel's own
//! tabs it has, so both are tested without a window; [`TaskPanel`] draws them. Research and
//! Spec show a Markdown preview the host makes ([`TaskPanel::set_document_view`]), since the
//! preview lives in the app.

mod activity;
mod gates;
mod issue;
mod rounds;
mod worktree_note;

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use glint_agent::Agent;
use glint_kit::button::{Button, ButtonSize};
use glint_kit::input::Input;
use glint_kit::link::Link;
use glint_kit::switch::Switch;
use glint_kit::tooltip::TooltipTrigger as _;
use glint_l10n::tr;
use glint_tasks::{Role, SectionKind, Stage};
use glint_ui::Says as _;
use glint_ui::{EmptyState, IconName, SegmentedControl, icon};
use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle,
    Focusable, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::FluentBuilder as _, px,
    relative,
};

use super::new_task::{role_icon, role_name};
use super::next_step::{NextStep, StepMove};
use super::turn::{Look, Turn};
use super::{
    ChangedFile, Need, RoleChats, RolesConfig, TaskChecks, TaskEntry, WorkEvent, agent_of, need_of,
    stage_name,
};
use glint_agent_ui::agent::chats_list::{Row, State};
use glint_tools::ui::tool_root;

/// Key context of the task panel.
pub const KEY_CONTEXT: &str = "TaskPanel";

/// One of the panel's own tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelTab {
    /// The task's properties and sections.
    Overview,
    /// Its `research.md`.
    Research,
    /// Its spec.
    Spec,
    /// What its branch changes: lines added and removed.
    Changes(u32, u32),
}

impl PanelTab {
    /// The tab's label, in `locale`.
    pub fn label(self, locale: glint_l10n::Locale) -> String {
        match self {
            PanelTab::Overview => tr!(locale, "Overview").to_string(),
            PanelTab::Research => tr!(locale, "Research").to_string(),
            PanelTab::Spec => tr!(locale, "Spec").to_string(),
            PanelTab::Changes(a, r) => format!("{} +{a} −{r}", tr!(locale, "Changes")),
        }
    }

    fn same_kind(self, other: PanelTab) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
    }
}

/// The panel's tabs for `entry`: Overview always; Research when `research.md` exists; Spec
/// when there is a spec; Changes when the task has a branch.
pub fn tabs(entry: &TaskEntry) -> Vec<PanelTab> {
    let mut tabs = vec![PanelTab::Overview];
    if entry.research().is_some() {
        tabs.push(PanelTab::Research);
    }
    if entry.spec().is_some() {
        tabs.push(PanelTab::Spec);
    }
    if let Some(branch) = &entry.branch {
        let (a, r) = branch.totals();
        tabs.push(PanelTab::Changes(a, r));
    }
    tabs
}

/// The Branch property.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BranchState {
    /// The task has no branch yet.
    NoneYet,
    /// The branch has every commit of its base.
    UpToDate,
    /// The base has this many commits the branch has not.
    Behind(u32),
    /// The branch exists, but how it stands is not known (no base).
    Unknown,
}

/// A pain point: its words and its date (`- 2026-12-15: text`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PainPoint {
    /// The words.
    pub text: String,
    /// The date it was written, when the item starts with one.
    pub date: Option<String>,
}

impl PainPoint {
    /// Reads an item of `## Pain points`.
    pub fn parse(item: &str) -> Self {
        let item = item.trim();
        let dated = item.len() > 11
            && item.as_bytes()[..10].iter().enumerate().all(|(i, b)| {
                if i == 4 || i == 7 {
                    *b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            })
            && item.as_bytes()[10] == b':';
        if dated {
            PainPoint {
                text: item[11..].trim().to_owned(),
                date: Some(item[..10].to_owned()),
            }
        } else {
            PainPoint {
                text: item.to_owned(),
                date: None,
            }
        }
    }
}

/// The heading of the builder's notes in `task.md`.
pub const NOTES_HEADING: &str = "Notes";

/// One of the Overview's folded parts, closed until clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fold {
    /// The task's text, from its description, and its files.
    About,
    /// The owner's decisions.
    Decisions,
    /// The builder's notes and pain points.
    Notes,
    /// Autostart, what it owns, where its checks come from.
    Settings,
}

impl Fold {
    /// The four, in the Overview's order.
    pub const ALL: [Fold; 4] = [Fold::About, Fold::Decisions, Fold::Notes, Fold::Settings];

    /// Its heading in `locale`.
    pub fn label(self, locale: glint_l10n::Locale) -> &'static str {
        match self {
            Fold::About => tr!(locale, "About the task"),
            Fold::Decisions => tr!(locale, "Decisions"),
            Fold::Notes => tr!(locale, "Notes", in "task"),
            Fold::Settings => tr!(locale, "Settings", in "task"),
        }
    }

    /// The selector of its heading, which a click opens or closes.
    pub fn id(self) -> &'static str {
        match self {
            Fold::About => "task-fold-about",
            Fold::Decisions => "task-fold-decisions",
            Fold::Notes => "task-fold-notes",
            Fold::Settings => "task-fold-settings",
        }
    }
}

/// A folded part as its closed heading shows it: the count after the name, and the muted
/// words after that.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoldLine {
    /// Which part.
    pub fold: Fold,
    /// How many items it holds, where it counts them (Decisions, Notes).
    pub count: Option<usize>,
    /// What the muted words say: "yours", "the builder's", "autostart on, owns nothing".
    pub hint: String,
}

/// The settings of a task, as the Settings fold lists them: autostart, what it owns and where its
/// checks come from. There is no Agent: Roles say who works on it.
pub fn settings_rows(o: &Overview, locale: glint_l10n::Locale) -> Vec<(String, String)> {
    let checks = if o.pull_request {
        tr!(locale, "the pull request's, on GitHub").to_string()
    } else {
        tr!(locale, "none: no pull request").to_string()
    };
    vec![
        (
            tr!(locale, "Autostart").to_string(),
            if o.autostart {
                tr!(locale, "on", in "switch").to_string()
            } else {
                tr!(locale, "off", in "switch").to_string()
            },
        ),
        (
            tr!(locale, "Owns").to_string(),
            if o.owns.is_empty() {
                tr!(locale, "nothing", in "owns").to_string()
            } else {
                o.owns.join(", ")
            },
        ),
        (tr!(locale, "Checks").to_string(), checks),
    ]
}

/// The Overview's folded parts of `o`, closed.
pub fn folds(o: &Overview, locale: glint_l10n::Locale) -> Vec<FoldLine> {
    let lines = o
        .description
        .lines()
        .filter(|l| !l.trim().is_empty())
        .count();
    let about = glint_l10n::trn!(locale, lines, "{n} line", "{n} lines");
    let settings = settings_rows(o, locale)
        .into_iter()
        .take(2)
        .map(|(name, value)| format!("{} {value}", name.to_lowercase()))
        .collect::<Vec<_>>()
        .join(", ");
    vec![
        FoldLine {
            fold: Fold::About,
            count: None,
            hint: about,
        },
        FoldLine {
            fold: Fold::Decisions,
            count: Some(o.decisions.len()),
            hint: tr!(locale, "yours").to_string(),
        },
        FoldLine {
            fold: Fold::Notes,
            count: Some(o.notes.len() + o.pain_points.len()),
            hint: tr!(locale, "the builder's").to_string(),
        },
        FoldLine {
            fold: Fold::Settings,
            count: None,
            hint: settings,
        },
    ]
}

/// A part's heading: small muted capitals, as the mockup's, with something on the right.
pub(super) fn part_heading(
    text: String,
    right: Option<AnyElement>,
    t: &glint_theme::Theme,
) -> gpui_kit::Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(t.font.ui_size_sm)
        .text_color(t.text.faint)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(text.to_uppercase()),
        )
        .children(right)
}

/// What the Overview shows of a task.
#[derive(Clone, Debug, PartialEq)]
pub struct Overview {
    /// The title.
    pub title: String,
    /// The number, three digits.
    pub number: String,
    /// `main ← glint/066-work-tool`, when the task has a branch.
    pub branch_line: Option<String>,
    /// Stage.
    pub stage: Stage,
    /// Agent: the agent of its chats.
    pub agent: Option<Agent>,
    /// A chat of the task waits for the person.
    pub needs_you: bool,
    /// Branch.
    pub branch: BranchState,
    /// Autostart.
    pub autostart: bool,
    /// Owns: the paths, shortened.
    pub owns: Vec<String>,
    /// The description.
    pub description: String,
    /// The decisions, numbered: the owner's.
    pub decisions: Vec<String>,
    /// The builder's notes: the items of `## Notes`.
    pub notes: Vec<String>,
    /// The branch has a pull request or checks: where the Settings fold says checks come from.
    pub pull_request: bool,
    /// The pain points, oldest first (the newest gets an amber glyph).
    pub pain_points: Vec<PainPoint>,
    /// The open questions.
    pub open_questions: Vec<String>,
    /// The folder's files with when they last changed, by path.
    pub artifacts: Vec<(String, Option<SystemTime>)>,
    /// Why nothing can be written, when nothing can (a branch with no worktree).
    pub read_only: Option<String>,
}

impl Overview {
    /// What the Overview shows of `entry`, whose chats are `chats`.
    pub fn of(entry: &TaskEntry, chats: &[&Row]) -> Self {
        let file = &entry.task.file;
        let branch_line = entry.branch.as_ref().map(|b| match &b.base {
            Some(base) => format!("{base} ← {}", b.name),
            None => b.name.clone(),
        });
        let branch = match &entry.branch {
            None => BranchState::NoneYet,
            Some(b) => match (b.base.as_ref(), b.behind) {
                (Some(_), Some(0)) => BranchState::UpToDate,
                (Some(_), Some(n)) => BranchState::Behind(n),
                _ => BranchState::Unknown,
            },
        };
        Overview {
            title: entry.task.title.clone(),
            number: glint_tasks::format_number(entry.number()),
            branch_line,
            stage: file.fields.stage,
            agent: agent_of(chats)
                .or_else(|| file.fields.agent.as_deref().and_then(Agent::from_name)),
            needs_you: need_of(entry, chats, None) == Some(Need::NeedsYou),
            branch,
            autostart: file.fields.autostart,
            owns: file.fields.owns.iter().map(|p| shorten(p)).collect(),
            description: file.description.clone(),
            decisions: file.decisions.clone(),
            pull_request: entry.branch.as_ref().is_some_and(|b| b.checks.is_some()),
            notes: file
                .sections
                .iter()
                .filter(|s| s.heading.trim().eq_ignore_ascii_case(NOTES_HEADING))
                .flat_map(|s| s.body.lines())
                .filter_map(|line| line.trim().strip_prefix(['-', '*']))
                .map(|item| item.trim().to_owned())
                .filter(|item| !item.is_empty())
                .collect(),
            pain_points: file
                .pain_points
                .iter()
                .map(|p| PainPoint::parse(p))
                .collect(),
            open_questions: file.open_questions.clone(),
            artifacts: entry
                .task
                .artifacts
                .iter()
                .map(|a| (a.path.clone(), a.modified))
                .collect(),
            read_only: entry.read_only_reason(),
        }
    }
}

/// What a role's latest chat is doing, as its row in Roles says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoleState {
    /// No chat of the role yet.
    NotStarted,
    /// Its chat works.
    Working,
    /// Its chat waits for the person.
    NeedsYou,
    /// A turn ended without the role reaching its gate.
    Idle,
    /// Its chat is on a machine that does not answer: it may work or not.
    Unseen,
    /// Its chat ended its turn.
    Done,
    /// The reviewer sent the task back this many times.
    SentBack(u32),
    /// The reviewer stopped without approving, in this round of the rounds allowed: never "working"
    /// for a reviewer that ended its turn.
    Stopped {
        /// Its round.
        round: u32,
        /// `glint.work.reviewRounds`.
        limit: u32,
    },
}

impl RoleState {
    /// The words in `locale`: "not started", "working", "waiting for you", "done",
    /// "sent back 1".
    pub fn text(&self, locale: glint_l10n::Locale) -> String {
        match self {
            RoleState::NotStarted => tr!(locale, "not started").to_string(),
            RoleState::Working => tr!(locale, "working", in "role").to_string(),
            RoleState::NeedsYou => tr!(locale, "waiting for you").to_string(),
            RoleState::Idle => tr!(locale, "agent stopped").to_string(),
            RoleState::Unseen => tr!(locale, "no answer").to_string(),
            RoleState::Done => tr!(locale, "done", in "role").to_string(),
            RoleState::SentBack(n) => tr!(locale, "sent back {n}", n = n),
            RoleState::Stopped { round, limit } => tr!(
                locale,
                "stopped · round {round} of {limit}",
                round = round,
                limit = limit
            ),
        }
    }
}

/// One row of Roles: the role, its agent and its latest chat.
#[derive(Clone)]
pub struct RoleRow {
    /// Plan, build or review.
    pub role: Role,
    /// Its agent's id.
    pub agent: String,
    /// Its agent's name.
    pub agent_name: String,
    /// The name of what it runs with instead, when this machine lacks its agent or profile.
    pub fallback: Option<String>,
    /// The task names this agent itself (else it is the project's choice).
    pub named: bool,
    /// What its latest chat does.
    pub state: RoleState,
    /// Its latest chat, which a click on the state opens.
    pub chat: Option<Row>,
    /// The times the reviewer sent the task back, which the builder's row tells.
    pub sent_back: u32,
    /// The role comes after the task's stage: the role before it has to finish first.
    pub next: bool,
}

impl RoleRow {
    /// What the row says the role did, at `now`: "done 11:02", "done, sent back 3×", "working 14m",
    /// "stopped · round 3 of 3", "next · after build".
    pub fn label(&self, now: SystemTime, locale: glint_l10n::Locale) -> String {
        match self.state {
            RoleState::NotStarted if self.next => match self.role {
                Role::Plan => self.state.text(locale),
                Role::Build => tr!(locale, "next · after plan").to_string(),
                Role::Review => tr!(locale, "next · after build").to_string(),
            },
            RoleState::Working => {
                match self
                    .chat
                    .as_ref()
                    .and_then(|c| c.working_since)
                    .and_then(|since| now.duration_since(since).ok())
                {
                    Some(time) => tr!(
                        locale,
                        "working {time}",
                        time = super::age::duration(time, locale)
                    ),
                    None => self.state.text(locale),
                }
            }
            RoleState::Done if self.role == Role::Build && self.sent_back > 0 => {
                tr!(locale, "done, sent back {n}×", n = self.sent_back)
            }
            RoleState::Done => match self.chat.as_ref().and_then(|c| c.modified) {
                Some(at) => tr!(
                    locale,
                    "done {when}",
                    when = super::age::when(at, now, locale)
                ),
                None => self.state.text(locale),
            },
            _ => self.state.text(locale),
        }
    }
}

/// The Overview's Roles of `entry`: one row per role, with the agent the rules give it and the
/// state of its latest chat. `chats` are the task's chats; `known` says which is which role's, as
/// the runner knows it. A task whose roles' chats are not known (made before this window opened
/// them) shows its latest chat on the role of its stage. `review` is what the host knows of the
/// task's review: a reviewer that ran out of rounds, or ended its turn without approving, is
/// "stopped · round N of M" whatever its chat last said.
pub fn roles_part(
    entry: &TaskEntry,
    chats: &[&Row],
    known: Option<&RoleChats>,
    config: &RolesConfig,
    review: Option<&super::ReviewData>,
) -> Vec<RoleRow> {
    let rounds = review.and_then(|r| r.reviewer.as_ref());
    let fields = &entry.task.file.fields;
    let stage_role = match fields.stage {
        Stage::Inbox | Stage::Plan => Some(Role::Plan),
        Stage::InProgress => Some(Role::Build),
        Stage::Review => Some(Role::Review),
        Stage::Done => None,
    };
    let any_known = known.is_some_and(|k| k.chats.iter().any(Option::is_some));
    let stage_at = match fields.stage {
        Stage::Inbox | Stage::Plan => 0,
        Stage::InProgress => 1,
        Stage::Review => 2,
        Stage::Done => 3,
    };
    Role::ALL
        .into_iter()
        .map(|role| {
            let agent = glint_tasks::roles::agent_for(fields, role, &config.defaults);
            let chat = match known.and_then(|k| k.chat(role)) {
                Some(key) => chats
                    .iter()
                    .find(|row| super::chat_key(row).as_ref() == Some(key))
                    .map(|row| (*row).clone()),
                None if !any_known && stage_role == Some(role) => {
                    super::latest_chat(chats).cloned()
                }
                None => None,
            };
            let sent_back = known.map_or(0, |k| k.sent_back);
            // The reviewer's rounds say more than its chat: out of rounds, or idle without
            // approving, it stopped.
            let stopped = rounds
                .filter(|_| {
                    role == Role::Review && fields.stage == Stage::Review && !fields.reviewed
                })
                .and_then(|r| {
                    let limit = r.limit.max(1);
                    let working = r.working
                        || chat.as_ref().and_then(|row| row.state) == Some(State::Working);
                    if r.sent_back >= limit {
                        Some(RoleState::Stopped {
                            round: r.sent_back,
                            limit,
                        })
                    } else if !working
                        && chat
                            .as_ref()
                            .is_some_and(|c| c.state != Some(State::NeedsYou))
                    {
                        Some(RoleState::Stopped {
                            round: r.round.max(1),
                            limit,
                        })
                    } else {
                        None
                    }
                });
            let state = stopped.unwrap_or(match chat.as_ref().and_then(|row| row.state) {
                Some(State::Working) => RoleState::Working,
                Some(State::NeedsYou) => RoleState::NeedsYou,
                _ if role == Role::Review && sent_back > 0 && fields.stage != Stage::Review => {
                    RoleState::SentBack(sent_back)
                }
                _ if chat.is_some()
                    && match role {
                        Role::Plan => fields.stage == Stage::Plan && !fields.ready,
                        Role::Build => fields.stage == Stage::InProgress,
                        Role::Review => fields.stage == Stage::Review && !fields.reviewed,
                    } =>
                {
                    RoleState::Idle
                }
                _ if chat.is_some() => RoleState::Done,
                _ => RoleState::NotStarted,
            });
            RoleRow {
                role,
                fallback: (!config.knows(&agent)).then(|| config.name(config.fallback())),
                agent_name: config.name(&agent),
                agent,
                named: role.named(fields).is_some(),
                state,
                chat,
                sent_back,
                next: state == RoleState::NotStarted
                    && match role {
                        Role::Plan => false,
                        Role::Build => stage_at < 1,
                        Role::Review => stage_at < 2,
                    },
            }
        })
        .collect()
}

/// The longest path the Owns property shows whole, in characters.
const OWNS_WIDTH: usize = 28;

/// A path as the Owns property shows it: whole when it is short, else its leading folders
/// give way to `…/` until it fits, keeping at least its last part
/// (`crates/glint-app/src/workspace/work/` → `…/src/workspace/work/`).
pub fn shorten(path: &str) -> String {
    if path.chars().count() <= OWNS_WIDTH {
        return path.to_owned();
    }
    let trailing = path.ends_with('/');
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let mut from = 1;
    while from + 1 < parts.len() {
        let rest = parts[from..].join("/").chars().count() + usize::from(trailing);
        if rest + 2 <= OWNS_WIDTH {
            break;
        }
        from += 1;
    }
    let mut short = format!(
        "…/{}",
        parts[from.min(parts.len().saturating_sub(1))..].join("/")
    );
    if trailing {
        short.push('/');
    }
    short
}

/// The Schedule part's two fields.
struct ScheduleFields {
    /// The task they belong to.
    number: u32,
    /// The `every:` and `gate:` they were filled from, so a change on disk fills them again.
    from: (Option<String>, Option<String>),
    repeat: Entity<InputState>,
    gate: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

/// The task panel's view. See the [module docs](self).
pub struct TaskPanel {
    focus_handle: FocusHandle,
    pub(super) entry: Option<TaskEntry>,
    chats: Vec<Row>,
    tab: PanelTab,
    /// The section whose "+" is open, with its field.
    adding: Option<(SectionKind, Entity<InputState>)>,
    /// The Research or Spec tab's preview, from the host.
    document: Option<(PathBuf, AnyView)>,
    /// The field under a gate card (Back to Research, Send Back), with its subscription.
    gate_field: Option<(super::GateField, Entity<InputState>)>,
    /// What the host knows of the task's review.
    review: Option<super::ReviewData>,
    /// Which chat is each role's, and the project's agents.
    roles: (Option<RoleChats>, RolesConfig),
    /// Where the shown template's schedule stands.
    schedule: Option<super::ScheduleNote>,
    /// The Schedule part's Repeat and Gate fields, for the task with this number.
    schedule_fields: Option<ScheduleFields>,
    /// Make Recurring… was picked for this task: its Schedule part shows an empty Repeat.
    recurring: Option<u32>,
    /// What the runner says of the shown task, for its turn.
    run: Option<super::RunNote>,
    /// Where the shown task's failed step's fixer stands, for its turn.
    fix: Option<super::FixNote>,
    /// Lessons kept in this window, by task: they show "kept" instead of Keep and Skip.
    kept: Vec<(u32, String)>,
    /// The folded parts that are open.
    open_folds: Vec<Fold>,
    /// Findings moved to a task of their own from this window, by task: their move is not
    /// offered again while the write runs.
    moved: Vec<(u32, String)>,
    /// Where tasks can run and where this one stands.
    place: Place081,
    /// What happened to the shown task, oldest first.
    pub(super) activity: Vec<glint_tasks::activity::Event>,
    /// "Show all" was clicked under Activity.
    pub(super) activity_all: bool,
    /// What the host knows of the shown task's issue.
    pub(super) issue_note: super::IssueNote,
    /// Where the shown task's worktree stands once it is done.
    pub(super) worktree: Option<super::WorktreeNote>,
    /// The shown task's loop.
    rounds: rounds::LoopView,
    _gate_subscription: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<WorkEvent> for TaskPanel {}

impl Focusable for TaskPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TaskPanel {
    /// An empty panel.
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            entry: None,
            chats: Vec::new(),
            tab: PanelTab::Overview,
            adding: None,
            document: None,
            gate_field: None,
            review: None,
            roles: (None, RolesConfig::default()),
            schedule: None,
            schedule_fields: None,
            recurring: None,
            run: None,
            fix: None,
            kept: Vec::new(),
            open_folds: Vec::new(),
            moved: Vec::new(),
            place: Place081::default(),
            activity: Vec::new(),
            activity_all: false,
            issue_note: super::IssueNote::default(),
            worktree: None,
            rounds: rounds::LoopView::default(),
            _gate_subscription: None,
            _subscriptions: Vec::new(),
        }
    }

    /// Where tasks can run, and the shown task's turn that ended away and failed move.
    pub fn set_place(
        &mut self,
        machines: Vec<super::MachineCount>,
        away: Option<super::Away>,
        failed_move: Option<super::MoveFailed>,
        stay: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let place = Place081 {
            machines,
            away,
            failed_move,
            stay,
        };
        if self.place != place {
            self.place = place;
            cx.notify();
        }
    }

    /// The Where row's choices and what it shows; `None` with no other machine.
    pub fn where_row(&self, locale: glint_l10n::Locale) -> Option<WhereRow> {
        let entry = self.entry.as_ref()?;
        where_row(
            entry,
            &self.place.machines,
            &self.roles.1,
            self.place.stay.as_deref(),
            locale,
        )
    }

    /// What the runner says of the shown task: queued, stopped, failed, out of rounds.
    pub fn set_run(&mut self, run: Option<super::RunNote>, cx: &mut Context<Self>) {
        if self.run != run {
            self.run = run;
            cx.notify();
        }
    }

    /// Where the shown task's fixer stands.
    pub fn set_fix(&mut self, fix: Option<super::FixNote>, cx: &mut Context<Self>) {
        if self.fix != fix {
            self.fix = fix;
            cx.notify();
        }
    }

    /// Whose turn the shown task is, from what the panel was given.
    pub fn turn(&self) -> Option<Turn> {
        let entry = self.entry.as_ref()?;
        let number = entry.number();
        let mut snapshot = super::Snapshot {
            roles_config: self.roles.1.clone(),
            ..Default::default()
        };
        if let Some(run) = &self.run {
            snapshot.runs.insert(number, run.clone());
        }
        if let Some(fix) = &self.fix {
            snapshot.fixes.insert(number, fix.clone());
        }
        if let Some(note) = self.rounds.note() {
            snapshot.loops.insert(number, note.clone());
        }
        if let Some(review) = &self.review {
            snapshot.reviews.insert(number, review.clone());
        }
        if let Some(known) = &self.roles.0 {
            snapshot.roles.insert(number, known.clone());
        }
        if let Some(note) = &self.schedule {
            snapshot.schedules.insert(number, note.clone());
        }
        let chats: Vec<&Row> = self.chats.iter().collect();
        Some(Turn::of(entry, &chats, &snapshot))
    }

    /// The shown task's Review part, while it is in review.
    pub fn review_part(&self, locale: glint_l10n::Locale) -> Option<super::gates::ReviewPart> {
        super::gates::review_part(self.entry.as_ref()?, self.review.as_ref(), locale)
    }

    /// The shown task's Next step card at `now`.
    pub fn next_step(&self, now: SystemTime, locale: glint_l10n::Locale) -> Option<NextStep> {
        let entry = self.entry.as_ref()?;
        let turn = self.turn()?;
        let chats: Vec<&Row> = self.chats.iter().collect();
        let agent = agent_of(&chats).or_else(|| {
            entry
                .task
                .file
                .fields
                .agent
                .as_deref()
                .and_then(Agent::from_name)
        });
        let place = super::next_step::StepPlace {
            machine: entry.machine().map(|id| self.roles.1.machine_name(id)),
            away: self.place.away.as_ref().map(|away| {
                let at: chrono::DateTime<chrono::Local> = away.since.into();
                (at.format("%H:%M").to_string(), away.machine.clone())
            }),
            failed_move: self.place.failed_move.clone(),
        };
        Some(super::next_step::next_step_on(
            entry,
            &turn,
            self.review_part(locale).as_ref(),
            agent,
            now,
            locale,
            &place,
        ))
    }

    /// Takes a move of the Next step card.
    pub fn take_move(&mut self, step: StepMove, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.entry.clone() else {
            return;
        };
        let number = entry.number();
        let chats: Vec<&Row> = self.chats.iter().collect();
        let event = match step {
            StepMove::OpenChat => chats
                .iter()
                .find(|row| row.state == Some(State::NeedsYou))
                .copied()
                .or_else(|| super::running_chat(&entry, &chats))
                .or_else(|| super::latest_chat(&chats))
                .map(|row| WorkEvent::OpenChat(row.clone())),
            StepMove::ApprovePlan => Some(WorkEvent::ApprovePlan(number)),
            StepMove::OpenSpec => entry.spec().map(WorkEvent::OpenFile),
            StepMove::BackToResearch => {
                self.open_gate_field(super::GateField::BackToResearch, window, cx);
                None
            }
            StepMove::SendBack => {
                self.open_gate_field(super::GateField::SendBack, window, cx);
                None
            }
            StepMove::Merge => Some(WorkEvent::MergeTask(number)),
            StepMove::Merging(_) => None,
            StepMove::MoveFinding(_) => {
                self.move_owner_finding(cx);
                None
            }
            StepMove::Stop => Some(WorkEvent::StopTask(number)),
            StepMove::Diff => entry
                .branch
                .as_ref()
                .and_then(|b| b.worktree.clone())
                .map(WorkEvent::OpenAllChanges),
            StepMove::StartNow | StepMove::Continue | StepMove::Retry => {
                Some(WorkEvent::StartTask(number))
            }
            StepMove::RetryMove => Some(WorkEvent::RetryMove(number)),
            StepMove::KeepHere => Some(WorkEvent::KeepHere(number)),
            StepMove::Fix => Some(WorkEvent::FixTask(number)),
            StepMove::OpenFixer => Some(WorkEvent::OpenFixer(number)),
            StepMove::RetryStep => Some(WorkEvent::RetryStep(number)),
        };
        if let Some(event) = event {
            cx.emit(event);
        }
    }

    /// Keep a lesson the branch adds: it is written on the branch, and shows "kept".
    pub fn keep_lesson(&mut self, lesson: String, cx: &mut Context<Self>) {
        let Some(number) = self
            .entry
            .as_ref()
            .filter(|e| e.writable())
            .map(|e| e.number())
        else {
            return;
        };
        if !self.lesson_kept(number, &lesson) {
            self.kept.push((number, lesson.clone()));
            cx.emit(WorkEvent::KeepLesson(number, lesson));
            cx.notify();
        }
    }

    /// Skip a lesson the branch adds: it is taken out of the lessons file on the branch.
    pub fn skip_lesson(&mut self, lesson: String, cx: &mut Context<Self>) {
        if let Some(number) = self
            .entry
            .as_ref()
            .filter(|e| e.writable())
            .map(|e| e.number())
        {
            self.kept.retain(|(n, l)| !(*n == number && *l == lesson));
            cx.emit(WorkEvent::SkipLesson(number, lesson));
            cx.notify();
        }
    }

    /// A Keep that could not be written: the lesson waits again.
    pub fn lesson_failed(&mut self, number: u32, lesson: &str, cx: &mut Context<Self>) {
        let before = self.kept.len();
        self.kept.retain(|(n, l)| !(*n == number && l == lesson));
        if self.kept.len() != before {
            cx.notify();
        }
    }

    /// Keep All (`glint.work.keepAllLessons`): every lesson of the shown task that waits.
    /// `false`: none waits.
    pub fn keep_all_lessons(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(entry) = self.entry.as_ref().filter(|e| e.writable()) else {
            return false;
        };
        let number = entry.number();
        let waiting: Vec<String> = entry
            .branch
            .as_ref()
            .map(|b| b.lessons.clone())
            .unwrap_or_default()
            .into_iter()
            .filter(|l| !self.lesson_kept(number, l))
            .collect();
        let any = !waiting.is_empty();
        for lesson in waiting {
            self.keep_lesson(lesson, cx);
        }
        any
    }

    /// Move to a QA Task (`glint.work.moveFindingToTask`): the first open finding of the
    /// shown task only the owner can close. Once per finding: the move is gone until the
    /// task is read again. `false`: there is none.
    pub fn move_owner_finding(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(number) = self
            .entry
            .as_ref()
            .filter(|e| e.writable())
            .map(|e| e.number())
        else {
            return false;
        };
        let locale = glint_l10n::Locale::En;
        let review = self.review_part(locale);
        let Some(finding) = super::next_step::owner_findings(review.as_ref())
            .into_iter()
            .find(|f| !self.moved.iter().any(|(n, m)| *n == number && m == f))
        else {
            return false;
        };
        self.moved.push((number, finding.clone()));
        cx.emit(WorkEvent::FindingToTask(number, finding));
        cx.notify();
        true
    }

    /// Whether `lesson` of task `number` was kept in this window.
    pub fn lesson_kept(&self, number: u32, lesson: &str) -> bool {
        self.kept.iter().any(|(n, l)| *n == number && l == lesson)
    }

    /// Opens or closes a folded part.
    pub fn toggle_fold(&mut self, fold: Fold, cx: &mut Context<Self>) {
        if let Some(at) = self.open_folds.iter().position(|f| *f == fold) {
            self.open_folds.remove(at);
        } else {
            self.open_folds.push(fold);
        }
        cx.notify();
    }

    /// Whether a folded part is open.
    pub fn fold_open(&self, fold: Fold) -> bool {
        self.open_folds.contains(&fold)
    }

    /// Shows `entry` with its chats; `None` shows the empty state. Another task starts on
    /// the Overview; the same task keeps its tab while it has it.
    pub fn set_task(&mut self, entry: Option<TaskEntry>, chats: Vec<Row>, cx: &mut Context<Self>) {
        let same = match (&self.entry, &entry) {
            (Some(a), Some(b)) => a.task.name == b.task.name,
            _ => false,
        };
        if !same {
            self.recurring = None;
            self.tab = PanelTab::Overview;
            self.adding = None;
            self.document = None;
            self.gate_field = None;
            self._gate_subscription = None;
            self.activity_all = false;
            self.rounds.another_task();
        }
        self.entry = entry;
        self.chats = chats;
        if let Some(entry) = &self.entry {
            let tabs = tabs(entry);
            match tabs.iter().find(|t| t.same_kind(self.tab)) {
                Some(tab) => self.tab = *tab,
                None => self.tab = PanelTab::Overview,
            }
        }
        cx.notify();
    }

    /// What the host knows of the shown task's review: its pull request, findings, merge.
    pub fn set_review(&mut self, review: Option<super::ReviewData>, cx: &mut Context<Self>) {
        if self.review != review {
            self.review = review;
            cx.notify();
        }
    }

    /// What the runner knows of the shown task's roles, and the project's agents.
    pub fn set_roles(
        &mut self,
        known: Option<RoleChats>,
        config: RolesConfig,
        cx: &mut Context<Self>,
    ) {
        let roles = (known, config);
        if self.roles != roles {
            self.roles = roles;
            cx.notify();
        }
    }

    /// The project's agents and roles the panel was given.
    pub fn roles_config(&self) -> RolesConfig {
        self.roles.1.clone()
    }

    /// The Roles of the task shown.
    pub fn roles(&self) -> Vec<RoleRow> {
        let Some(entry) = &self.entry else {
            return Vec::new();
        };
        let chats: Vec<&Row> = self.chats.iter().collect();
        roles_part(
            entry,
            &chats,
            self.roles.0.as_ref(),
            &self.roles.1,
            self.review.as_ref(),
        )
        .into_iter()
        .map(|mut row| {
            // Nothing here says that its agent stopped.
            if row.state == RoleState::Idle
                && matches!(
                    self.run,
                    Some(super::RunNote::NoAnswer { .. } | super::RunNote::NotRead { .. })
                )
            {
                row.state = RoleState::Unseen;
            }
            row
        })
        .collect()
    }

    /// Opens `role`'s latest chat (a click on its state).
    pub fn open_role_chat(&mut self, role: Role, cx: &mut Context<Self>) {
        if let Some(chat) = self
            .roles()
            .into_iter()
            .find(|row| row.role == role)
            .and_then(|row| row.chat)
        {
            cx.emit(WorkEvent::OpenChat(chat));
        }
    }

    /// Picks `role`'s agent; `None` is the project's choice, which takes the key out.
    pub fn pick_role(&mut self, role: Role, agent: Option<String>, cx: &mut Context<Self>) {
        if let Some(entry) = self.entry.as_ref().filter(|e| e.writable()) {
            cx.emit(WorkEvent::SetRole(entry.number(), role, agent));
        }
    }

    /// Hands the panel what happened to the shown task, oldest first.
    pub fn set_activity(
        &mut self,
        events: Vec<glint_tasks::activity::Event>,
        cx: &mut Context<Self>,
    ) {
        if self.activity != events {
            self.activity = events;
            cx.notify();
        }
    }

    /// What happened to the shown task, oldest first, as the panel was given it.
    pub fn activity(&self) -> &[glint_tasks::activity::Event] {
        &self.activity
    }

    /// Where the shown template's schedule stands.
    pub fn set_schedule(&mut self, note: Option<super::ScheduleNote>, cx: &mut Context<Self>) {
        if self.schedule != note {
            self.schedule = note;
            cx.notify();
        }
    }

    /// Whether the shown task has a Schedule part: it is a template, or Make Recurring… was
    /// picked for it.
    fn has_schedule_part(&self) -> bool {
        self.entry
            .as_ref()
            .is_some_and(|entry| entry.is_template() || self.recurring == Some(entry.number()))
    }

    /// The Schedule part of the shown task, as it would be drawn at `now`.
    pub fn schedule_part(
        &self,
        now: i64,
        zone: &dyn glint_tasks::schedule::Zone,
        cx: &App,
    ) -> Option<super::schedule::SchedulePart> {
        let entry = self.entry.as_ref().filter(|_| self.has_schedule_part())?;
        let repeat = match &self.schedule_fields {
            Some(fields) if fields.number == entry.number() => {
                fields.repeat.read(cx).value().to_string()
            }
            _ => entry.task.file.fields.every.clone().unwrap_or_default(),
        };
        Some(super::schedule::schedule_part(
            entry,
            self.schedule.as_ref(),
            &repeat,
            now,
            zone,
            glint_ui::locale(cx),
        ))
    }

    /// Make Recurring…: the Schedule part shows an empty Repeat field for the shown task,
    /// which saving a valid value makes a template.
    pub fn make_recurring(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.entry.as_ref().filter(|e| e.writable()) else {
            return;
        };
        self.recurring = Some(entry.number());
        self.ensure_schedule_fields(window, cx);
        if let Some(fields) = &self.schedule_fields {
            fields.repeat.update(cx, |f, cx| f.focus(window, cx));
        }
        cx.notify();
    }

    /// Saves the Repeat field: a valid value writes `every:`, an empty one on a template
    /// takes it out; one that can't be read writes nothing (it is shown in red).
    fn save_repeat(&mut self, cx: &mut Context<Self>) {
        let Some((number, text)) = self.field_value(|f| &f.repeat, cx) else {
            return;
        };
        let template = self.entry.as_ref().is_some_and(TaskEntry::is_template);
        if text.is_empty() {
            if template {
                cx.emit(WorkEvent::SetEvery(number, None));
            }
        } else if glint_tasks::schedule::Every::parse(&text).is_ok() {
            cx.emit(WorkEvent::SetEvery(number, Some(text)));
        }
    }

    /// Saves the Gate field: its command, or none when empty.
    fn save_gate(&mut self, cx: &mut Context<Self>) {
        let Some((number, text)) = self.field_value(|f| &f.gate, cx) else {
            return;
        };
        let current = self
            .entry
            .as_ref()
            .and_then(|e| e.task.file.fields.gate.clone())
            .unwrap_or_default();
        if text != current {
            cx.emit(WorkEvent::SetGate(
                number,
                (!text.is_empty()).then_some(text),
            ));
        }
    }

    /// Run Now on the shown template.
    fn run_now(&mut self, cx: &mut Context<Self>) {
        if let Some(entry) = self.entry.as_ref().filter(|e| e.is_template()) {
            cx.emit(WorkEvent::RunNow(entry.number()));
        }
    }

    /// Pause or Resume on the shown template.
    fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        if let Some(entry) = self.entry.as_ref().filter(|e| e.is_template()) {
            let paused = entry.task.file.fields.paused;
            cx.emit(WorkEvent::PauseSchedule(entry.number(), !paused));
        }
    }

    fn field_value(
        &self,
        field: impl Fn(&ScheduleFields) -> &Entity<InputState>,
        cx: &App,
    ) -> Option<(u32, String)> {
        let entry = self.entry.as_ref().filter(|e| e.writable())?;
        let fields = self
            .schedule_fields
            .as_ref()
            .filter(|f| f.number == entry.number())?;
        Some((
            entry.number(),
            field(fields).read(cx).value().trim().to_string(),
        ))
    }

    /// Makes the Repeat and Gate fields for the shown task, or fills them again when its
    /// `every:` or `gate:` changed on disk.
    fn ensure_schedule_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.entry.as_ref().filter(|_| self.has_schedule_part()) else {
            self.schedule_fields = None;
            return;
        };
        let number = entry.number();
        let from = (
            entry.task.file.fields.every.clone(),
            entry.task.file.fields.gate.clone(),
        );
        if let Some(fields) = &mut self.schedule_fields
            && fields.number == number
        {
            if fields.from != from {
                let (every, gate) = from.clone();
                fields.from = from;
                fields.repeat.update(cx, |f, cx| {
                    f.set_value(every.unwrap_or_default(), window, cx)
                });
                fields.gate.update(cx, |f, cx| {
                    f.set_value(gate.unwrap_or_default(), window, cx)
                });
            }
            return;
        }
        let (every, gate) = from.clone();
        let repeat = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("day 09:00")
                .default_value(every.unwrap_or_default())
        });
        let gate = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("scripts/outdated.sh")
                .default_value(gate.unwrap_or_default())
        });
        let subscriptions = vec![
            cx.subscribe_in(&repeat, window, |this, _, event, _, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.save_repeat(cx),
                _ => {}
            }),
            cx.subscribe_in(&gate, window, |this, _, event, _, cx| {
                if let InputEvent::PressEnter { .. } | InputEvent::Blur = event {
                    this.save_gate(cx);
                }
            }),
        ];
        self.schedule_fields = Some(ScheduleFields {
            number,
            from,
            repeat,
            gate,
            _subscriptions: subscriptions,
        });
    }

    /// The task shown.
    pub fn task(&self) -> Option<&TaskEntry> {
        self.entry.as_ref()
    }

    /// The tab in front.
    pub fn tab(&self) -> PanelTab {
        self.tab
    }

    /// The Overview of the task shown.
    pub fn overview(&self) -> Option<Overview> {
        let entry = self.entry.as_ref()?;
        let chats: Vec<&Row> = self.chats.iter().collect();
        Some(Overview::of(entry, &chats))
    }

    /// Brings one of the panel's tabs to the front; Research and Spec ask the host for their
    /// file's preview.
    pub fn show_tab(&mut self, tab: PanelTab, cx: &mut Context<Self>) {
        self.tab = tab;
        let file = match (tab, &self.entry) {
            (PanelTab::Research, Some(entry)) => entry.research(),
            (PanelTab::Spec, Some(entry)) => entry.spec(),
            _ => None,
        };
        if let Some(file) = file
            && self.document.as_ref().is_none_or(|(path, _)| *path != file)
        {
            self.document = None;
            cx.emit(WorkEvent::ShowDocument(file));
        }
        cx.notify();
    }

    /// The preview of the file the Research or Spec tab shows.
    pub fn set_document_view(&mut self, path: PathBuf, view: AnyView, cx: &mut Context<Self>) {
        self.document = Some((path, view));
        cx.notify();
    }

    /// Opens the one-line field under a section; Enter adds what it holds.
    pub fn start_adding(&mut self, kind: SectionKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.entry.as_ref().is_none_or(|e| !e.writable()) {
            return;
        }
        let field = cx.new(|cx| InputState::new(window, cx));
        field.update(cx, |f, cx| f.focus(window, cx));
        let subscription =
            cx.subscribe_in(&field, window, move |this, field, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    let text = field.read(cx).value().trim().to_string();
                    this.finish_adding(kind, text, window, cx);
                }
            });
        self._subscriptions = vec![subscription];
        self.adding = Some((kind, field));
        cx.notify();
    }

    /// Adds `text` to the section (nothing for empty text) and closes the field.
    pub fn finish_adding(
        &mut self,
        kind: SectionKind,
        text: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(entry) = &self.entry
            && !text.is_empty()
        {
            cx.emit(WorkEvent::Add(entry.number(), kind, text));
        }
        self.adding = None;
        cx.notify();
    }

    /// Closes the field without adding (Esc).
    pub fn cancel_adding(&mut self, cx: &mut Context<Self>) {
        self.adding = None;
        cx.notify();
    }

    pub(super) fn set_gate_field(
        &mut self,
        field: Option<(super::GateField, Entity<InputState>)>,
        subscription: Subscription,
        cx: &mut Context<Self>,
    ) {
        self.gate_field = field;
        self._gate_subscription = Some(subscription);
        cx.notify();
    }

    /// Closes the field under a gate card without sending (Esc).
    pub fn close_gate_field(&mut self, cx: &mut Context<Self>) {
        self.gate_field = None;
        self._gate_subscription = None;
        cx.notify();
    }

    /// The section whose field is open.
    pub fn adding(&self) -> Option<SectionKind> {
        self.adding.as_ref().map(|(kind, _)| *kind)
    }

    fn render_roles(
        &self,
        entry: &TaskEntry,
        read_only: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use glint_kit::dropdown_menu::DropdownMenu as _;
        use glint_kit::menu::PopupMenuItem;
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let this = cx.entity().downgrade();
        let config = self.roles.1.clone();
        let fields = entry.task.file.fields.clone();
        let now = SystemTime::now();
        let rows: Vec<AnyElement> = self
            .roles()
            .into_iter()
            .map(|row| {
                let role = row.role;
                let (id, state_id) = match role {
                    Role::Plan => ("task-role-plan", "task-role-plan-state"),
                    Role::Build => ("task-role-build", "task-role-build-state"),
                    Role::Review => ("task-role-review", "task-role-review-state"),
                };
                let named = role.named(&fields).map(str::to_owned);
                let project = config.defaults.of(role).to_owned();
                let project_name = config.name(&project);
                let agents = config.agents.clone();
                let this = this.clone();
                // A profile this machine lacks says what runs instead. What runs comes first, so a
                // narrow column still shows it; the whole sentence is the tooltip.
                let (label, why) = match &row.fallback {
                    Some(instead) => (
                        tr!(
                            locale,
                            "{agent} · {name} not on this machine",
                            name = &row.agent_name,
                            agent = instead
                        ),
                        Some(tr!(
                            locale,
                            "{name} is not on this machine: this role runs with {agent}",
                            name = &row.agent_name,
                            agent = instead
                        )),
                    ),
                    None => (row.agent_name.clone(), None),
                };
                let picker = Button::new(id)
                    .ghost()
                    .xsmall()
                    .label(label)
                    .when_some(why, |button, why| button.says(why))
                    .dropdown_caret(true)
                    .disabled(read_only.is_some())
                    .dropdown_menu_with_anchor(
                        gpui_kit::Anchor::TopLeft,
                        move |mut menu, _, cx| {
                            let locale = glint_ui::locale(cx);
                            let this_project = this.clone();
                            menu = menu.item(
                                PopupMenuItem::new(tr!(
                                    locale,
                                    "Project's choice ({agent})",
                                    agent = project_name.clone()
                                ))
                                .checked(named.is_none())
                                .on_click(move |_, _, cx| {
                                    this_project
                                        .update(cx, |this, cx| this.pick_role(role, None, cx))
                                        .ok();
                                }),
                            );
                            menu = menu.separator();
                            for (agent, name) in &agents {
                                let this = this.clone();
                                let agent = agent.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(name.clone())
                                        .checked(named.as_deref() == Some(agent.as_str()))
                                        .on_click(move |_, _, cx| {
                                            this.update(cx, |this, cx| {
                                                this.pick_role(role, Some(agent.clone()), cx)
                                            })
                                            .ok();
                                        }),
                                );
                            }
                            menu
                        },
                    );
                let label = row.label(now, locale);
                let state_color = match row.state {
                    RoleState::NeedsYou | RoleState::SentBack(_) | RoleState::Stopped { .. } => {
                        t.status.warning
                    }
                    RoleState::Working => t.text.secondary,
                    _ => t.text.faint,
                };
                let has_chat = row.chat.is_some();
                // A ghost button opens the role's chat; with no chat the state is plain text.
                let state = if has_chat {
                    Button::new(state_id)
                        .ghost()
                        .xsmall()
                        .debug_selector(move || state_id.into())
                        .text_color(state_color)
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| this.open_role_chat(role, cx)))
                        .into_any_element()
                } else {
                    div()
                        .id(state_id)
                        .debug_selector(move || state_id.into())
                        .px(px(4.))
                        .truncate()
                        .text_color(state_color)
                        .child(label.clone())
                        .tip(move |_, _| glint_ui::tooltip(label.clone()))
                        .into_any_element()
                };
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(24.))
                    .child(icon(role_icon(role), px(13.), t.text.faint))
                    .child(
                        div()
                            .w(px(56.))
                            .text_color(t.text.secondary)
                            .child(role_name(role, locale).to_string()),
                    )
                    // The name of who runs gives way last: the state beside it is cut first,
                    // unless the name alone would take the row.
                    .child(
                        div()
                            .debug_selector(move || format!("{id}-agent"))
                            .min_w_0()
                            .max_w(relative(0.6))
                            .child(picker),
                    )
                    .child(div().flex_1().min_w_0())
                    .child(div().min_w_0().flex_shrink(1000.).child(state))
                    .into_any_element()
            })
            .collect();
        div()
            .debug_selector(|| "task-roles".into())
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(part_heading(tr!(locale, "Roles").to_string(), None, &t))
            // Every role of a task on another machine runs there, in its worktree; with any machine
            // set up, Where says so as the fourth row.
            .when_some(
                entry
                    .machine()
                    .filter(|_| self.place.machines.is_empty())
                    .map(|id| config.machine_name(id)),
                |part, machine| {
                    part.child(
                        div()
                            .debug_selector(|| "task-roles-machine".into())
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .h(px(24.))
                            .text_color(t.text.secondary)
                            .child(icon(IconName::Server, px(13.), t.text.faint))
                            .child(tr!(locale, "All roles run on {machine}", machine = machine)),
                    )
                },
            )
            .children(rows)
            .children(self.render_where(entry, read_only.is_some(), cx))
            .into_any_element()
    }

    /// Where, the fourth row of Roles: Auto, this machine or another before the first chat starts;
    /// the machine it is on after, with Move to….
    fn render_where(
        &self,
        entry: &TaskEntry,
        read_only: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        use glint_kit::dropdown_menu::DropdownMenu as _;
        use glint_kit::menu::PopupMenuItem;
        let locale = glint_ui::locale(cx);
        let row = self.where_row(locale)?;
        let t = glint_theme::theme(cx).clone();
        let number = entry.number();
        let started = row.started;
        let this = cx.entity().downgrade();
        let choices = row.choices.clone();
        let cannot = row.cannot;
        let picker = Button::new("task-where")
            .ghost()
            .xsmall()
            .label(row.label)
            .dropdown_caret(true)
            .disabled(read_only || choices.is_empty() || row.stay.is_some())
            .when_some(row.stay, |button, why| button.says(why))
            .dropdown_menu_with_anchor(gpui_kit::Anchor::TopLeft, move |mut menu, _, _| {
                for (value, text, checked) in &choices {
                    let this = this.clone();
                    let value = value.clone();
                    menu = menu.item(
                        PopupMenuItem::new(text.clone())
                            .checked(*checked)
                            .disabled(cannot.contains(&value))
                            .on_click(move |_, _, cx| {
                                let event = if started {
                                    WorkEvent::MoveTask(number, value.clone())
                                } else {
                                    WorkEvent::SetMachine(number, value.clone())
                                };
                                this.update(cx, |_, cx| cx.emit(event)).ok();
                            }),
                    );
                }
                menu
            });
        Some(
            div()
                .debug_selector(|| "task-where-row".into())
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(24.))
                .child(icon(IconName::Server, px(13.), t.text.faint))
                .child(
                    div()
                        .w(px(56.))
                        .text_color(t.text.secondary)
                        .child(tr!(locale, "Where").to_string()),
                )
                .child(div().flex_1().min_w_0().child(picker))
                .into_any_element(),
        )
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let locale = glint_ui::locale(cx);
        div()
            .size_full()
            .debug_selector(|| "task-not-a-task".into())
            .child(
                EmptyState::new(tr!(locale, "This tab is not part of a task.").to_string())
                    .icon(IconName::SquareKanban)
                    .below(
                        div().flex().justify_center().child(
                            Button::new("task-open-work")
                                .small()
                                .outline()
                                .label(tr!(locale, "Open Work").to_string())
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(WorkEvent::OpenWork))),
                        ),
                    ),
            )
            .into_any_element()
    }

    /// The header above the tabs: the title with the task's menu, one line with the number, the
    /// stage coloured by whose turn it is, the pull request and its checks, and one with
    /// `base ← branch`, how the branch stands and what it changes.
    fn render_header(&self, entry: &TaskEntry, cx: &mut Context<Self>) -> AnyElement {
        use glint_kit::badge::Badge;
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let chats: Vec<&Row> = self.chats.iter().collect();
        let o = Overview::of(entry, &chats);
        let turn = self.turn();
        let you = turn.as_ref().is_some_and(Turn::is_you);
        let stage_text = if you {
            tr!(
                locale,
                "{stage} · your turn",
                stage = stage_name(o.stage, locale)
            )
        } else {
            stage_name(o.stage, locale).to_string()
        };
        let stage = match turn.as_ref().map(Turn::look) {
            Some(Look::You) => Badge::new().tint(t.status.warning),
            Some(Look::Failed) => Badge::new().danger(),
            Some(Look::Agent) => Badge::new().secondary(),
            _ => Badge::new().outline(),
        }
        .child(stage_text);
        let pull = self
            .review
            .as_ref()
            .and_then(|r| r.pull_request.clone())
            .map(|pr| {
                let url = pr.url.clone();
                Link::new("task-pull-request")
                    .inline(true)
                    .child(format!("PR #{} · {} ↗", pr.number, pr.state.label(locale)))
                    .on_click(move |_, _, cx| cx.open_url(&url))
                    .into_any_element()
            });
        let checks = entry
            .branch
            .as_ref()
            .and_then(|b| b.checks)
            .and_then(|checks| match checks {
                TaskChecks::None => None,
                TaskChecks::Running => {
                    Some((tr!(locale, "checks running").to_string(), t.status.warning))
                }
                TaskChecks::Failing(n) => {
                    Some((tr!(locale, "{n} checks failed", n = n), t.status.error))
                }
                TaskChecks::Done { passed, total } => Some((
                    tr!(
                        locale,
                        "checks {passed}/{total}",
                        passed = passed,
                        total = total
                    ),
                    t.status.success,
                )),
            })
            .map(|(text, color)| div().text_color(color).child(text));
        let branch = entry.branch.as_ref().map(|b| {
            let (state, color) = match &o.branch {
                BranchState::UpToDate => (
                    Some(tr!(locale, "up to date").to_string()),
                    t.status.success,
                ),
                BranchState::Behind(n) => {
                    (Some(tr!(locale, "behind {n}", n = n)), t.status.warning)
                }
                _ => (None, t.text.faint),
            };
            let (a, r) = b.totals();
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(8.))
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.faint)
                .children(o.branch_line.clone())
                .when(entry.task.merged, |d| {
                    d.child(
                        div()
                            .debug_selector(|| "task-merged".into())
                            .child(tr!(locale, "Branch merged")),
                    )
                })
                .children(state.map(|s| div().text_color(color).child(s)))
                .when(b.has_changes(), |d| d.child(format!("+{a} −{r}")))
        });
        div()
            .debug_selector(|| "task-header".into())
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(6.))
            .px(px(12.))
            .pt(px(12.))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .line_clamp(2)
                            .text_size(t.font.ui_size_lg)
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(t.text.primary)
                            .child(o.title.clone()),
                    )
                    .children(self.render_task_menu(entry, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(8.))
                    .gap_y(px(4.))
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child(o.number)
                    .child(stage)
                    .children(pull)
                    .children(checks),
            )
            .children(branch)
            .children(self.render_place_note(locale, &t))
            .into_any_element()
    }

    /// That the task's machine does not answer and as of when it is shown, or why the task waits
    /// for no machine it could go to.
    fn render_place_note(
        &self,
        locale: glint_l10n::Locale,
        t: &glint_theme::Theme,
    ) -> Option<AnyElement> {
        let words = match self.run.as_ref()? {
            super::RunNote::HereOnly(why) => why.clone(),
            note => super::gates::no_answer(note, locale)?,
        };
        Some(
            div()
                .debug_selector(|| "task-place-note".into())
                .text_size(t.font.ui_size_sm)
                .text_color(t.status.warning)
                .child(words)
                .into_any_element(),
        )
    }

    /// The Next step card, first under the tabs: whose turn, why, the moves.
    fn render_next_step(
        &self,
        step: &NextStep,
        entry: &TaskEntry,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let base = entry
            .branch
            .as_ref()
            .and_then(|b| b.base.clone())
            .unwrap_or_else(|| "main".to_owned());
        let card = glint_ui::Card::new("task-next-step");
        let (card, title_color) = match step.look {
            Look::You => (card.tinted(t.status.warning), t.status.warning),
            Look::Failed => (card.tinted(t.status.error), t.status.error),
            Look::Agent => (card.tinted(t.status.info), t.text.primary),
            Look::Queued | Look::Quiet => (card, t.text.primary),
        };
        let mut buttons = div().flex().flex_wrap().gap(px(6.));
        for (i, step_move) in step.moves.iter().enumerate() {
            let label = step_move.label(&base, locale);
            let taken = step_move.clone();
            let button = Button::new(step_move.id())
                .outline()
                .small()
                .label(label)
                .disabled(matches!(step_move, StepMove::Merging(_)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.take_move(taken.clone(), window, cx)
                }));
            let button = if i == 0 && step_move.primary() {
                button.primary()
            } else {
                button.outline()
            };
            let button = match step_move {
                StepMove::MoveFinding(finding) => button.says(finding.clone()),
                _ => button,
            };
            buttons = buttons.child(gates::tagged(step_move.id(), button));
        }
        let field = self
            .gate_field
            .clone()
            .map(|(_, input)| self.render_gate_input(&input, cx));
        // The selectors the earlier cards had, so a test or a scene still finds the card it
        // means: the plan's gate, the finished builder's card, the review's card.
        let earlier: Option<&'static str> = match self.turn() {
            Some(Turn::You(super::turn::You::ApprovePlan)) => Some("task-plan-gate"),
            Some(Turn::You(super::turn::You::Stopped(_))) => Some("task-finished"),
            _ if entry.stage() == Stage::Review => Some("task-ready-to-merge"),
            _ => None,
        };
        let card = card
            .debug_selector(|| "task-next-step".into())
            .px(px(14.))
            .py(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(title_color)
                    .children(
                        step.agent
                            .map(|agent| glint_tools::agents::mark(agent, px(14.), cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .child(step.title.clone()),
                    ),
            )
            .when(!step.sentence.is_empty(), |card| {
                card.child(
                    div()
                        .whitespace_normal()
                        .text_color(t.text.secondary)
                        .child(step.sentence.clone()),
                )
            })
            .children(step.also.clone().map(|also| {
                div()
                    .debug_selector(|| "task-step-also".into())
                    .whitespace_normal()
                    .text_color(t.text.secondary)
                    .child(also)
            }))
            .children(step.read_only.clone().map(|why| {
                div()
                    .whitespace_normal()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child(why)
            }))
            .when(!step.moves.is_empty(), |card| card.child(buttons))
            .children(field);
        match earlier {
            Some(selector) => div()
                .debug_selector(move || selector.into())
                .child(card)
                .into_any_element(),
            None => card.into_any_element(),
        }
    }

    /// A list part a person adds to (Decisions, Pain points, Open questions): its items and
    /// the "+" that opens a field under them.
    fn render_items(
        &self,
        kind: SectionKind,
        items: Vec<AnyElement>,
        read_only: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let locale = glint_ui::locale(cx);
        let field = self
            .adding
            .as_ref()
            .filter(|(k, _)| *k == kind)
            .map(|(_, field)| {
                div()
                    .on_key_down(cx.listener(|this, e: &gpui_kit::KeyDownEvent, _, cx| {
                        if e.keystroke.key == "escape" {
                            this.cancel_adding(cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(Input::new(field))
            });
        let (id, add_label) = match kind {
            SectionKind::Decisions => ("task-add-decision", tr!(locale, "Add a decision")),
            SectionKind::PainPoints => ("task-add-pain", tr!(locale, "Add a pain point")),
            SectionKind::OpenQuestions => ("task-add-question", tr!(locale, "Add a question")),
        };
        let add = Button::new(id)
            .ghost()
            .xsmall()
            .icon(IconName::Plus)
            .label(add_label.to_string())
            .disabled(read_only.is_some())
            .when_some(read_only, |b, reason| b.says(reason))
            .on_click(cx.listener(move |this, _, window, cx| this.start_adding(kind, window, cx)));
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .children(items)
            .children(field)
            .child(div().flex().child(add))
            .into_any_element()
    }

    /// The folded parts: About the task, Decisions, Notes and Settings, each a line with its count
    /// and a hint, open on a click.
    fn render_folds(&self, entry: &TaskEntry, o: &Overview, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let read_only: Option<SharedString> = entry.read_only_reason_in(locale).map(Into::into);
        let number = entry.number();
        let text_item = |text: String| {
            div()
                .whitespace_normal()
                .text_color(t.text.secondary)
                .child(text)
                .into_any_element()
        };
        let mut out = div().flex().flex_col();
        for line in folds(o, locale) {
            let fold = line.fold;
            let open = self.fold_open(fold);
            let name = match line.count {
                Some(n) => format!("{} · {n}", fold.label(locale)),
                None => fold.label(locale).to_string(),
            };
            let heading = glint_tools::ui::section_heading(
                fold.id().into(),
                None,
                Some(!open),
                Some(std::rc::Rc::new(
                    cx.listener(move |this, _, _, cx| this.toggle_fold(fold, cx)),
                )),
                &t,
            )
            .debug_selector(move || fold.id().into())
            .gap(px(8.))
            .py(px(6.))
            .border_t_1()
            .border_color(t.border.subtle)
            .text_color(t.text.secondary)
            .child(div().flex_none().child(name))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child(format!("· {}", line.hint)),
            );
            out = out.child(heading);
            if !open {
                continue;
            }
            let body: AnyElement = match fold {
                Fold::About => {
                    let now = SystemTime::now();
                    let folder = entry.folder.clone();
                    let files: Vec<AnyElement> = o
                        .artifacts
                        .iter()
                        .enumerate()
                        .map(|(i, (path, modified))| {
                            let file = folder.as_ref().map(|f| f.join(path));
                            div()
                                .id(("task-artifact", i))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .px(px(4.))
                                .h(px(24.))
                                .rounded(t.radius.sm)
                                .hover(|s| s.bg(t.surface.hover))
                                .child(icon(IconName::FileText, px(13.), t.text.faint))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(t.text.secondary)
                                        .child(path.clone()),
                                )
                                .children(modified.map(|m| {
                                    div()
                                        .text_color(t.text.faint)
                                        .child(super::list_age(m, now, locale))
                                }))
                                .when_some(file, |row, file| {
                                    row.on_click(cx.listener(move |_, _, _, cx| {
                                        cx.emit(WorkEvent::OpenFile(file.clone()))
                                    }))
                                })
                                .into_any_element()
                        })
                        .collect();
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .when(!o.description.trim().is_empty(), |d| {
                            d.child(text_item(o.description.trim().to_owned()))
                        })
                        .children(files)
                        .into_any_element()
                }
                Fold::Decisions => {
                    let items = o
                        .decisions
                        .iter()
                        .enumerate()
                        .map(|(i, d)| text_item(format!("{}. {d}", i + 1)))
                        .collect();
                    self.render_items(SectionKind::Decisions, items, read_only.clone(), cx)
                }
                Fold::Notes => {
                    let newest = o.pain_points.len().checked_sub(1);
                    let mut items: Vec<AnyElement> =
                        o.notes.iter().map(|n| text_item(n.clone())).collect();
                    items.extend(o.pain_points.iter().enumerate().map(|(i, p)| {
                        let glyph_color = if Some(i) == newest {
                            t.status.warning
                        } else {
                            t.text.faint
                        };
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(icon(IconName::TriangleAlert, px(12.), glyph_color))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_color(t.text.secondary)
                                    .child(p.text.clone()),
                            )
                            .children(
                                p.date
                                    .clone()
                                    .map(|d| div().text_color(t.text.faint).child(d)),
                            )
                            .into_any_element()
                    }));
                    self.render_items(SectionKind::PainPoints, items, read_only.clone(), cx)
                }
                Fold::Settings => {
                    let on = o.autostart;
                    let tip: SharedString = match read_only.clone() {
                        Some(reason) => reason,
                        None => tr!(
                            locale,
                            "Kept in task.md. When on, the task's agent starts by itself when there is room."
                        )
                        .into(),
                    };
                    let mut switch = Some(
                        div()
                            .id("task-autostart-switch")
                            .tip(move |_, _| glint_ui::tooltip(tip.clone()))
                            .child(
                                Switch::new("task-autostart")
                                    .checked(on)
                                    .small()
                                    .disabled(read_only.is_some())
                                    .on_change(cx.listener(move |_, checked: &bool, _, cx| {
                                        cx.emit(WorkEvent::SetAutostart(number, *checked))
                                    })),
                            ),
                    );
                    let rows: Vec<AnyElement> = settings_rows(o, locale)
                        .into_iter()
                        .enumerate()
                        .map(|(i, (name, value))| {
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .min_h(px(24.))
                                .child(
                                    div()
                                        .flex_none()
                                        .w(px(84.))
                                        .text_color(t.text.faint)
                                        .child(name),
                                )
                                .child(match switch.take().filter(|_| i == 0) {
                                    Some(switch) => switch.into_any_element(),
                                    None => div()
                                        .flex_1()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .text_color(t.text.secondary)
                                        .child(value)
                                        .into_any_element(),
                                })
                                .into_any_element()
                        })
                        .collect();
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .children(rows)
                        .into_any_element()
                }
            };
            out = out.child(div().pl(px(20.)).pb(px(8.)).child(body));
        }
        out.into_any_element()
    }

    fn render_overview(&self, entry: &TaskEntry, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let chats: Vec<&Row> = self.chats.iter().collect();
        let o = Overview::of(entry, &chats);
        let read_only: Option<SharedString> = entry.read_only_reason_in(locale).map(Into::into);
        let number = entry.number();
        let step = self
            .next_step(SystemTime::now(), locale)
            .map(|step| self.render_next_step(&step, entry, cx));
        let review = self
            .review_part(locale)
            .map(|review| self.render_review(&review, number, entry.writable(), cx));
        // Questions stay in sight while any is open: an agent waits on them.
        let questions = (!o.open_questions.is_empty()).then(|| {
            let items = o
                .open_questions
                .iter()
                .map(|q| {
                    div()
                        .whitespace_normal()
                        .text_color(t.text.secondary)
                        .child(q.clone())
                        .into_any_element()
                })
                .collect();
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(part_heading(
                    glint_l10n::trn!(
                        locale,
                        o.open_questions.len(),
                        "Questions · {n} open",
                        "Questions · {n} open"
                    ),
                    None,
                    &t,
                ))
                .child(self.render_items(SectionKind::OpenQuestions, items, read_only.clone(), cx))
        });
        let history = entry
            .task
            .file
            .document
            .as_ref()
            .map(glint_tasks::json::chains)
            .unwrap_or_default();
        let history = (!history.is_empty()).then(|| {
            let mut list = div().flex().flex_col().gap(px(4.)).child(part_heading(
                tr!(locale, "Task chats").to_string(),
                None,
                &t,
            ));
            for (index, (c, count)) in history.into_iter().enumerate() {
                let row = self
                    .chats
                    .iter()
                    .find(|row| {
                        row.session.is_some()
                            && row.session.as_deref() == c["session"].as_str()
                            && Some(row.agent.as_str()) == c["agent"].as_str()
                    })
                    .cloned();
                let role = match c["role"].as_str() {
                    Some("planner") => super::stage_name(Stage::Plan, locale),
                    Some("builder") => tr!(locale,"Build",in "role"),
                    Some("reviewer") => super::stage_name(Stage::Review, locale),
                    Some("fixer") => tr!(locale,"Fixer",in "role"),
                    _ => c["agent"].as_str().unwrap_or_default(),
                };
                let title = c["title"]
                    .as_str()
                    .or_else(|| c["agent"].as_str())
                    .unwrap_or_default();
                let sessions = if count > 1 {
                    format!(
                        " · {}",
                        glint_l10n::trn!(locale, count, "{n} session", "{n} sessions")
                    )
                } else {
                    String::new()
                };
                let button = Button::new(("task-chat", index))
                    .ghost()
                    .xsmall()
                    .label(format!("{role}{sessions} · {title}"));
                list = list.child(if let Some(row) = row {
                    button.on_click(
                        cx.listener(move |_, _, _, cx| cx.emit(WorkEvent::OpenChat(row.clone()))),
                    )
                } else {
                    button.disabled(true).label(format!(
                        "{role}{sessions} · {title} · {}",
                        tr!(locale, "No session")
                    ))
                });
            }
            list
        });
        div()
            .id("task-overview")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(16.))
            .p(px(12.))
            .children(self.render_worktree_note(cx))
            .children(step)
            .children(self.render_issue(entry, cx))
            .child(self.render_roles(entry, read_only.clone(), cx))
            .children(self.render_loop(entry, cx))
            .children(history)
            .children(self.render_steps(entry, cx))
            .children(review)
            .children(questions)
            .children(self.render_schedule(entry, read_only, cx))
            .children(self.render_activity(cx))
            .child(self.render_folds(entry, &o, cx))
            .into_any_element()
    }

    /// The task's menu: Make Recurring… on a task that is not a template.
    fn render_task_menu(&self, entry: &TaskEntry, cx: &mut Context<Self>) -> Option<AnyElement> {
        use glint_kit::dropdown_menu::DropdownMenu as _;
        use glint_kit::menu::PopupMenuItem;
        if entry.is_template() || !entry.writable() {
            return None;
        }
        let locale = glint_ui::locale(cx);
        let current = entry.stage();
        let recurring = self.recurring != Some(entry.number());
        // Run On… or Move to…, with another machine set up.
        let place = self.where_row(locale).filter(|row| !row.choices.is_empty());
        if !recurring && place.is_none() {
            return None;
        }
        let number = entry.number();
        let this = cx.entity().downgrade();
        Some(
            Button::new("task-menu")
                .ghost()
                .size(ButtonSize::IconXs)
                .icon(IconName::Ellipsis)
                .says(tr!(locale, "More", in "task").to_string())
                .dropdown_menu_with_anchor(gpui_kit::Anchor::TopRight, move |mut menu, _, cx| {
                    let locale = glint_ui::locale(cx);
                    for stage in glint_tasks::Stage::ALL {
                        let this = this.clone();
                        menu = menu.item(
                            PopupMenuItem::new(super::stage_name(stage, locale).to_string())
                                .checked(stage == current)
                                .on_click(move |_, _, cx| {
                                    this.update(cx, |_, cx| {
                                        cx.emit(WorkEvent::Move(number, stage))
                                    })
                                    .ok();
                                }),
                        );
                    }
                    if recurring {
                        let this = this.clone();
                        menu = menu.item(
                            PopupMenuItem::new(tr!(locale, "Make Recurring…").to_string())
                                .on_click(move |_, window, cx| {
                                    this.update(cx, |this, cx| this.make_recurring(window, cx))
                                        .ok();
                                }),
                        );
                    }
                    if let Some(row) = &place {
                        if recurring {
                            menu = menu.separator();
                        }
                        let started = row.started;
                        for (value, text, checked) in &row.choices {
                            let this = this.clone();
                            let value = value.clone();
                            let text = if started || value == "auto" {
                                text.clone()
                            } else {
                                tr!(locale, "Run on {machine}", machine = text.clone())
                            };
                            menu = menu.item(
                                PopupMenuItem::new(text)
                                    .checked(*checked)
                                    .disabled(row.stay.is_some() || row.cannot.contains(&value))
                                    .on_click(move |_, _, cx| {
                                        let event = if started {
                                            WorkEvent::MoveTask(number, value.clone())
                                        } else {
                                            WorkEvent::SetMachine(number, value.clone())
                                        };
                                        this.update(cx, |_, cx| cx.emit(event)).ok();
                                    }),
                            );
                        }
                    }
                    menu
                })
                .into_any_element(),
        )
    }

    /// The Schedule part of a template, or of a task Make Recurring… was picked for: Repeat with
    /// the next three times, Gate, the last check, Run Now, Pause/Resume and the last runs.
    fn render_schedule(
        &self,
        entry: &TaskEntry,
        read_only: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let fields = self
            .schedule_fields
            .as_ref()
            .filter(|f| f.number == entry.number())?;
        let part = self.schedule_part(
            glint_tasks::schedule::now(),
            &glint_tasks::schedule::LocalZone,
            cx,
        )?;
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let template = entry.is_template();
        let label = |text: String| {
            div()
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.faint)
                .child(text)
        };
        let small = |color| div().text_size(t.font.ui_size_sm).text_color(color);
        let under_repeat: Vec<AnyElement> = match &part.repeat_check {
            super::schedule::RepeatCheck::Empty => Vec::new(),
            super::schedule::RepeatCheck::Invalid(why) => {
                vec![small(t.status.error).child(why.clone()).into_any_element()]
            }
            super::schedule::RepeatCheck::Next(times) => times
                .iter()
                .map(|time| small(t.text.faint).child(time.clone()).into_any_element())
                .collect(),
        };
        let line = part.line.clone().filter(|_| template).map(|line| {
            let color = if line.error {
                t.status.error
            } else {
                t.text.secondary
            };
            let text = match line.setting {
                // "schedules are off" says where to turn them on: a click opens the setting.
                Some(key) => Link::new("task-schedule-setting")
                    .inline(true)
                    .child(line.text)
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(WorkEvent::OpenSetting(key))))
                    .into_any_element(),
                None => div()
                    .min_w_0()
                    .truncate()
                    .child(line.text)
                    .into_any_element(),
            };
            div()
                .debug_selector(|| "task-schedule-line".into())
                .flex()
                .items_center()
                .gap(px(4.))
                .text_color(color)
                .child(icon(IconName::RefreshCw, px(12.), color))
                .child(text)
        });
        let buttons = template.then(|| {
            div()
                .flex()
                .gap(px(6.))
                .child(
                    Button::new("task-run-now")
                        .outline()
                        .small()
                        .label(tr!(locale, "Run Now").to_string())
                        .disabled(read_only.is_some())
                        .on_click(cx.listener(|this, _, _, cx| this.run_now(cx))),
                )
                .child(
                    Button::new("task-pause")
                        .small()
                        .ghost()
                        .label(if part.paused {
                            tr!(locale, "Resume").to_string()
                        } else {
                            tr!(locale, "Pause").to_string()
                        })
                        .disabled(read_only.is_some())
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx))),
                )
        });
        let runs: Vec<AnyElement> = part
            .runs
            .iter()
            .enumerate()
            .map(|(i, run)| {
                let row = div()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.secondary);
                match run.run.filter(|_| !run.nothing_changed) {
                    // A run still on the board opens its task.
                    Some(number) => row
                        .child(
                            Link::new(("task-schedule-run", i))
                                .inline(true)
                                .child(run.text.clone())
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(WorkEvent::ShowTask(number, false))
                                })),
                        )
                        .into_any_element(),
                    None => row.child(run.text.clone()).into_any_element(),
                }
            })
            .collect();
        Some(
            div()
                .debug_selector(|| "task-schedule".into())
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(t.text.primary)
                        .child(tr!(locale, "Schedule").to_string()),
                )
                .children(line)
                .child(label(tr!(locale, "Repeat").to_string()))
                .child(
                    div()
                        .debug_selector(|| "task-schedule-repeat".into())
                        .child(Input::new(&fields.repeat)),
                )
                .children(under_repeat)
                .when(template, |d| {
                    d.child(label(tr!(locale, "Gate").to_string())).child(
                        div()
                            .debug_selector(|| "task-schedule-gate".into())
                            .child(Input::new(&fields.gate)),
                    )
                })
                .children(
                    part.last_check
                        .map(|check| small(t.text.faint).child(check)),
                )
                .children(buttons)
                .when(!runs.is_empty(), |d| {
                    d.child(label(tr!(locale, "Runs").to_string()))
                        .children(runs)
                })
                .into_any_element(),
        )
    }

    fn render_document(&self, path: Option<PathBuf>, cx: &mut Context<Self>) -> AnyElement {
        let locale = glint_ui::locale(cx);
        let view = self
            .document
            .as_ref()
            .filter(|(p, _)| Some(p) == path.as_ref())
            .map(|(_, view)| view.clone());
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .px(px(8.))
                    .py(px(4.))
                    .children(path.map(|path| {
                        Button::new("task-document-open")
                            .ghost()
                            .xsmall()
                            .label(tr!(locale, "Open").to_string())
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(WorkEvent::OpenFile(path.clone()))
                            }))
                    })),
            )
            .child(div().flex_1().min_h_0().children(view))
            .into_any_element()
    }

    fn render_changes(&self, entry: &TaskEntry, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let Some(branch) = &entry.branch else {
            return div().into_any_element();
        };
        let number = entry.number();
        let worktree = branch.worktree.clone();
        let no_worktree: SharedString = tr!(locale, "Open the task's worktree first.").into();
        let files: Vec<AnyElement> = branch
            .files
            .iter()
            .enumerate()
            .map(|(i, file)| changed_row(i, number, file, &t, cx))
            .collect();
        let button = |id: &'static str, label: String, event: Option<WorkEvent>| {
            let button = Button::new(id)
                .small()
                .outline()
                .label(label)
                .disabled(event.is_none());
            match event {
                Some(event) => button
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(event.clone())))
                    .into_any_element(),
                None => button.says(no_worktree.clone()).into_any_element(),
            }
        };
        div()
            .id("task-changes")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .p(px(8.))
            .gap(px(2.))
            .children(files)
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .pt(px(8.))
                    .child(button(
                        "task-open-all-changes",
                        tr!(locale, "Open All Changes").to_string(),
                        worktree.clone().map(WorkEvent::OpenAllChanges),
                    ))
                    .child(button(
                        "task-find-issues",
                        tr!(locale, "Find Issues").to_string(),
                        worktree.map(WorkEvent::FindIssues),
                    )),
            )
            .into_any_element()
    }
}

fn changed_row(
    i: usize,
    task: u32,
    file: &ChangedFile,
    t: &glint_theme::Theme,
    cx: &mut Context<TaskPanel>,
) -> AnyElement {
    let path = file.path.clone();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dir = path
        .parent()
        .filter(|p| *p != Path::new(""))
        .map(|p| p.display().to_string());
    div()
        .id(("task-change", i))
        .flex()
        .items_center()
        .gap(px(6.))
        .h(px(24.))
        .px(px(4.))
        .rounded(t.radius.sm)
        .hover(|s| s.bg(t.surface.hover))
        .child(glint_ui::FileIcon::for_path(&name))
        .child(div().flex_none().text_color(t.text.secondary).child(name))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(t.text.faint)
                .children(dir),
        )
        .children(file.lines.map(|(a, r)| {
            div()
                .flex()
                .gap(px(4.))
                .text_size(t.font.ui_size_sm)
                .child(div().text_color(t.git.added).child(format!("+{a}")))
                .child(div().text_color(t.git.deleted).child(format!("−{r}")))
        }))
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.emit(WorkEvent::OpenDiff {
                task,
                path: path.clone(),
            })
        }))
        .into_any_element()
}

impl Render for TaskPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_schedule_fields(window, cx);
        self.ensure_loop_fields(window, cx);
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let root = tool_root(&t)
            .id("task-panel")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle);
        let Some(entry) = self.entry.clone() else {
            return root.child(self.render_empty(cx)).into_any_element();
        };
        let tabs = tabs(&entry);
        let selected = tabs.iter().position(|t| *t == self.tab).unwrap_or(0);
        let bar = (tabs.len() > 1).then(|| {
            let picks = tabs.clone();
            let this = cx.entity().downgrade();
            div().flex_none().px(px(8.)).pt(px(8.)).child(
                SegmentedControl::new("task-tabs", tabs.iter().map(|t| t.label(locale)))
                    .selected(selected)
                    .on_select(move |ix, _, cx| {
                        if let (Some(this), Some(tab)) = (this.upgrade(), picks.get(ix).copied()) {
                            this.update(cx, |this, cx| this.show_tab(tab, cx));
                        }
                    }),
            )
        });
        let body = match self.tab {
            PanelTab::Overview => self.render_overview(&entry, cx),
            PanelTab::Research => self.render_document(entry.research(), cx),
            PanelTab::Spec => self.render_document(entry.spec(), cx),
            PanelTab::Changes(..) => self.render_changes(&entry, cx),
        };
        let header = self.render_header(&entry, cx);
        root.child(header)
            .children(bar)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }
}

/// Where tasks can run and where the shown one stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Place081 {
    machines: Vec<super::MachineCount>,
    away: Option<super::Away>,
    failed_move: Option<super::MoveFailed>,
    /// Why the task cannot move now; Move to… is disabled with it as the tooltip.
    stay: Option<String>,
}

/// The Overview's Where row: what it shows and what its select offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhereRow {
    /// What the row shows: "Auto", "This Mac", "Home PC", or that an id is not set up here.
    pub label: String,
    /// The task's first chat started: it is on a machine, and the choices move it.
    pub started: bool,
    /// The choices: (what the event gets, the item's text, checked).
    pub choices: Vec<(String, String, bool)>,
    /// The values of the choices that cannot take the task: they are dimmed, and their text says
    /// why.
    pub cannot: Vec<String>,
    /// Why a started task cannot move now (its agent is in a turn, its pull request is open):
    /// Move to… is disabled and says so.
    pub stay: Option<String>,
}

/// The Where row of `entry` with `machines` set up (the first is this one); `None` with none.
pub fn where_row(
    entry: &TaskEntry,
    machines: &[super::MachineCount],
    config: &RolesConfig,
    stay: Option<&str>,
    locale: glint_l10n::Locale,
) -> Option<WhereRow> {
    let local = machines.first()?;
    let fields = &entry.task.file.fields;
    let started = fields.branch.is_some() || entry.task.live != glint_tasks::Place::Main;
    let state = |count: &super::MachineCount| {
        let mut text = format!("{} · {}/{}", count.name, count.running, count.limit);
        if count.in_use {
            text.push_str(" · ");
            text.push_str(tr!(locale, "in use"));
        }
        text
    };
    let value_of = |count: &super::MachineCount| {
        if count.id == local.id {
            "local".to_string()
        } else {
            count.id.clone()
        }
    };
    // Why a machine can never take the task, beside its name in place of its state.
    let reason = |count: &super::MachineCount| {
        (count.id != local.id)
            .then(|| super::places::cannot_take(entry, count.has_glint, config))
            .flatten()
    };
    let words = |count: &super::MachineCount| match reason(count) {
        Some(why) => format!("{} · {}", count.name, why.text(locale)),
        None => state(count),
    };
    let cannot = machines
        .iter()
        .filter(|count| reason(count).is_some())
        .map(value_of)
        .collect();
    if started {
        let on = entry.machine().unwrap_or(local.id.as_str());
        let label = if on == local.id {
            local.name.clone()
        } else {
            config.machine_name(on)
        };
        let choices = machines
            .iter()
            .filter(|count| count.id != on)
            .map(|count| {
                (
                    value_of(count),
                    tr!(locale, "Move to {machine}", machine = words(count)),
                    false,
                )
            })
            .collect();
        return Some(WhereRow {
            label,
            started,
            choices,
            cannot,
            stay: stay.map(str::to_string),
        });
    }
    let written = fields.machine.as_deref().map(str::trim).unwrap_or("auto");
    let choice = glint_tasks::MachineChoice::parse(written);
    let picked = match &choice {
        glint_tasks::MachineChoice::Auto => "auto".to_string(),
        glint_tasks::MachineChoice::Local => "local".to_string(),
        glint_tasks::MachineChoice::Id(id) => id.clone(),
    };
    let label = match &choice {
        glint_tasks::MachineChoice::Auto => tr!(locale, "Auto").to_string(),
        glint_tasks::MachineChoice::Local => local.name.clone(),
        glint_tasks::MachineChoice::Id(id) if machines.iter().any(|m| m.id == *id) => {
            config.machine_name(id)
        }
        glint_tasks::MachineChoice::Id(id) => {
            tr!(locale, "Machine '{id}' is not set up here", id = id.clone())
        }
    };
    let mut choices = vec![(
        "auto".to_string(),
        tr!(locale, "Auto").to_string(),
        picked == "auto",
    )];
    for count in machines {
        let value = value_of(count);
        let checked = value == picked;
        choices.push((value, words(count), checked));
    }
    Some(WhereRow {
        label,
        started,
        choices,
        cannot,
        stay: None,
    })
}
