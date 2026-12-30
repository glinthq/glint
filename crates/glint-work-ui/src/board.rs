//! The board: the project's tasks as cards in five columns, Inbox, Plan, In Progress, Review and
//! Done, or as a List of the same tasks grouped by stage.
//!
//! [`board`] and [`list_groups`] work out what is drawn from a [`Snapshot`], the chats, the
//! machine's links and the machine's order of the cards ("places"), so the order is tested
//! without a window; [`arrange`] works out the order after a card moves. [`BoardView`] draws
//! them and says what the person asked for as a [`WorkEvent`]: the host writes a new stage
//! through `glint_tasks::Index` (the task's live copy) and the order to the machine's file.

use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use glint_agent::Agent;
use glint_kit::button::{Button, ButtonSize};
use glint_kit::context_menu::ContextMenuExt as _;
use glint_kit::dropdown_menu::DropdownMenu as _;
use glint_kit::input::Input;
use glint_kit::menu::PopupMenuItem;
use glint_kit::tooltip::TooltipTrigger as _;
use glint_l10n::tr;
use glint_tasks::Stage;
use glint_ui::Says as _;
use glint_ui::{Chip, EmptyState, IconButton, IconName, SegmentedControl, icon};
use gpui_kit::base::Selectable as _;
use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, InteractiveElement, IntoElement, KeyBinding, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::FluentBuilder as _, px,
};

use super::turn::{self, Turn, TurnGroup};
use super::{ChatLinks, STAGES, Snapshot, TaskEntry, WorkEvent, stage_glyph, stage_name};
use glint_agent_ui::agent::chats_list::Row;
use glint_tools::list;
use glint_tools::ui::{selected_row, tool_root};

/// Key context of the board's columns and list (the keys `glint.work.move*` are bound in).
/// The header's filter field is outside it, so ⌥← in the field moves the caret, not a card.
pub const KEY_CONTEXT: &str = "workBoardFocus";

/// How many cards the Done column shows before "N more".
pub const DONE_SHOWN: usize = 5;

/// The board's own keys, the shared list ones: arrows move the selection, Enter opens. The
/// keys that move a card (⌥ with arrows) are commands with ids, bound by the keymap
/// (`glint.work.move*`).
pub fn key_bindings(platform: glint_theme::Platform) -> Vec<KeyBinding> {
    glint_tools::list::key_bindings(KEY_CONTEXT, platform)
}

/// The list commands the board answers (`list.focusDown`, `list.expand`, `list.select`…).
pub fn command_actions() -> Vec<(&'static str, Box<dyn gpui_kit::Action>)> {
    glint_tools::list::command_actions()
}

/// One task as the board and the List draw it.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    /// Its number.
    pub number: u32,
    /// Its title.
    pub title: String,
    /// Its stage (a move not read back yet included).
    pub stage: Stage,
    /// Whose turn it is: the chip under its title.
    pub turn: Turn,
    /// The muted line under the chip: changes, pull request and checks, rounds, why it
    /// waits ([`turn::meta`](super::turn::meta)).
    pub meta: Vec<String>,
    /// The part of `meta` that says the task is shown as it was last seen on its machine: it has
    /// lines of its own.
    pub last_seen: Option<String>,
    /// What is wrong with its `task.md`; a warning glyph by the number says it.
    pub problems: Vec<String>,
    /// Why it cannot be moved, when it cannot (a branch with no worktree).
    pub read_only: Option<String>,
    /// Its agent: `agent:` in `task.md`, else its chats' agent.
    pub agent: Option<Agent>,
    /// Its branch's lines added and removed, when it changes anything.
    pub changes: Option<(u32, u32)>,
    /// When its `task.md` last changed.
    pub updated: Option<SystemTime>,
    /// The other machine it runs on, by name ("Home PC").
    pub machine: Option<String>,
    /// That machine's id; `None` on this one (the Machine filter).
    pub machine_id: Option<String>,
    /// A template's ⟳ line: when it runs next, paused, or the error.
    pub schedule: Option<super::schedule::ScheduleLine>,
    /// A run's template, by number: `⟳ from 105`.
    pub from: Option<u32>,
    /// The YouTrack issue it was taken from.
    pub issue: Option<super::IssueMark>,
}

impl Card {
    /// `066 Work tool · You: merge`, for tests: the number, the title and the chip at `now`.
    pub fn describe_at(&self, now: SystemTime) -> String {
        let mut text = format!(
            "{} {} · {}",
            glint_tasks::format_number(self.number),
            self.title,
            self.turn.text(now, glint_l10n::Locale::En)
        );
        if let Some(from) = self.from {
            text.push_str(&format!(" · ⟳ from {}", glint_tasks::format_number(from)));
        }
        text
    }

    /// [`describe_at`](Self::describe_at) now.
    pub fn describe(&self) -> String {
        self.describe_at(SystemTime::now())
    }

    /// Whether it reached Done in the last 7 days ([`WEEK`](super::turn::WEEK)): by `done:` in
    /// `task.md`, or, without one, by when `task.md` last changed.
    pub fn done_this_week(&self, now: SystemTime) -> bool {
        match &self.turn {
            Turn::Done {
                when: Some(day), ..
            } => now
                .duration_since(*day)
                .is_ok_and(|age| age <= super::turn::WEEK),
            _ => false,
        }
    }
}

/// One column of the board.
#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    /// Its stage.
    pub stage: Stage,
    /// The cards it shows, in order.
    pub cards: Vec<Card>,
    /// How many tasks it has (the filter applied).
    pub count: usize,
    /// How many it does not show (Done shows [`DONE_SHOWN`]).
    pub more: usize,
}

impl Column {
    /// Whether its header has "+" (New Task in this stage): Inbox, Plan and In Progress.
    pub fn has_plus(&self) -> bool {
        has_plus(self.stage)
    }

    /// `Inbox 3 +`, for tests.
    pub fn describe(&self) -> String {
        let mut text = format!(
            "{} {}",
            stage_name(self.stage, glint_l10n::Locale::En),
            self.count
        );
        if self.has_plus() {
            text.push_str(" +");
        }
        if self.more > 0 {
            text.push_str(&format!(" ({} more)", self.more));
        }
        text
    }
}

/// Whether a column of `stage` has "+": a task can start in Inbox, Plan or In Progress.
pub fn has_plus(stage: Stage) -> bool {
    matches!(stage, Stage::Inbox | Stage::Plan | Stage::InProgress)
}

/// What the board shows: the filter's text, its agent and its stage.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BoardFilter {
    /// Words the number and title must have (as the fuzzy finder matches).
    pub text: String,
    /// One agent's tasks only, by its id.
    pub agent: Option<String>,
    /// One stage only ("N more" in Done opens the List filtered to Done).
    pub stage: Option<Stage>,
    /// Only the tasks that wait for the person: the header's "Waiting for you".
    pub waiting: bool,
    /// One machine's tasks only: `local` for this one, else its id.
    pub machine: Option<String>,
}

impl BoardFilter {
    /// Whether it shows every task.
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
            && self.agent.is_none()
            && self.stage.is_none()
            && !self.waiting
            && self.machine.is_none()
    }

    /// Whether `card` passes.
    pub fn matches(&self, card: &Card) -> bool {
        let label = format!("{} {}", glint_tasks::format_number(card.number), card.title);
        glint_agent::history::title_matches(&label, self.text.trim())
            && self
                .agent
                .as_deref()
                .is_none_or(|agent| card.agent.is_some_and(|a| a.as_str() == agent))
            && self.stage.is_none_or(|stage| card.stage == stage)
            && self
                .machine
                .as_deref()
                .is_none_or(|machine| card.machine_id.as_deref().unwrap_or(LOCAL) == machine)
            && (!self.waiting || card.turn.is_you())
    }
}

/// Everything a card is made from.
pub struct Inputs<'a> {
    /// The tasks.
    pub snapshot: &'a Snapshot,
    /// The project's chats.
    pub chats: &'a [Row],
    /// Which chat belongs to which task.
    pub links: &'a ChatLinks,
    /// The machine's order of the cards.
    pub places: &'a [u32],
    /// Moves made here that the next read has not shown yet.
    pub pending: &'a HashMap<u32, Stage>,
    /// The language the cards' words are in.
    pub locale: glint_l10n::Locale,
}

impl Inputs<'_> {
    /// The stage of `entry`, with a move made here and not read back yet.
    fn stage_of(&self, entry: &TaskEntry) -> Stage {
        self.pending
            .get(&entry.number())
            .copied()
            .unwrap_or_else(|| entry.stage())
    }

    /// The agent of `entry`: its `agent:`, else the agent of its chats.
    fn agent_of(&self, entry: &TaskEntry, chats: &[&Row]) -> Option<Agent> {
        if let Some(id) = entry.task.file.fields.agent.as_deref() {
            if let Some(agent) = Agent::from_name(id) {
                return Some(agent);
            }
            if let Some(row) = chats.iter().find(|row| row.agent.as_str() == id) {
                return Some(row.agent);
            }
            return Some(Agent::added(id, id));
        }
        super::agent_of(chats)
    }

    fn card(&self, entry: &TaskEntry) -> Card {
        let chats = super::list::chats_of(entry.number(), self.chats, self.links);
        if entry.is_template() {
            return self.template_card(entry);
        }
        let mut shown = entry.clone();
        shown.task.file.fields.stage = self.stage_of(entry);
        Card {
            number: entry.number(),
            title: entry.task.title.clone(),
            stage: shown.stage(),
            turn: Turn::of(&shown, &chats, self.snapshot),
            meta: super::turn::meta(&shown, &chats, self.snapshot, self.locale),
            last_seen: self
                .snapshot
                .runs
                .get(&entry.number())
                .and_then(|note| super::gates::no_answer(note, self.locale)),
            problems: entry.task.problems.clone(),
            read_only: entry.read_only_reason(),
            agent: self.agent_of(entry, &chats),
            changes: entry
                .branch
                .as_ref()
                .filter(|b| b.has_changes())
                .map(|b| b.totals()),
            updated: entry.updated,
            machine: entry
                .machine()
                .map(|id| self.snapshot.roles_config.machine_name(id)),
            machine_id: entry.machine().map(str::to_owned),
            schedule: None,
            from: entry.task.file.fields.from,
            issue: super::IssueMark::of(entry),
        }
    }

    /// A template's card: in Inbox, its ⟳ line and nothing of an agent, a slot or a gate; it does
    /// not move.
    fn template_card(&self, entry: &TaskEntry) -> Card {
        let locale = self.locale;
        Card {
            number: entry.number(),
            title: entry.task.title.clone(),
            stage: Stage::Inbox,
            turn: Turn::of(entry, &[], self.snapshot),
            meta: Vec::new(),
            last_seen: None,
            problems: entry.task.problems.clone(),
            read_only: entry
                .read_only_reason_in(locale)
                .or_else(|| Some(super::schedule::template_stays(locale))),
            agent: None,
            changes: None,
            updated: entry.updated,
            machine: None,
            machine_id: None,
            schedule: super::schedule::card_line(
                entry,
                self.snapshot.schedules.get(&entry.number()),
                locale,
            ),
            from: None,
            issue: super::IssueMark::of(entry),
        }
    }

    /// Every task's card, each stage in the board's order: the placed ones in the machine's
    /// order, then the rest by number.
    pub fn cards(&self) -> Vec<Card> {
        let cards: Vec<Card> = self
            .snapshot
            .tasks
            .iter()
            // A number used twice shows once, as the index's first copy.
            .filter({
                let mut seen = HashSet::new();
                move |entry| seen.insert(entry.number())
            })
            .map(|entry| self.card(entry))
            .collect();
        let mut out = Vec::with_capacity(cards.len());
        for stage in STAGES {
            let numbers: Vec<u32> = cards
                .iter()
                .filter(|c| c.stage == stage)
                .map(|c| c.number)
                .collect();
            for number in order_in(stage, &numbers, self.places) {
                if let Some(card) = cards.iter().find(|c| c.number == number) {
                    out.push(card.clone());
                }
            }
        }
        out
    }
}

/// `numbers` (one column's tasks) in the board's order: those in `places` as they are there,
/// then the others by number.
pub fn order(numbers: &[u32], places: &[u32]) -> Vec<u32> {
    let wanted: HashSet<u32> = numbers.iter().copied().collect();
    let mut out: Vec<u32> = Vec::with_capacity(numbers.len());
    let mut seen = HashSet::new();
    for n in places {
        if wanted.contains(n) && seen.insert(*n) {
            out.push(*n);
        }
    }
    let mut rest: Vec<u32> = numbers
        .iter()
        .copied()
        .filter(|n| !seen.contains(n))
        .collect();
    rest.sort_unstable();
    rest.dedup();
    out.extend(rest);
    out
}

/// `numbers` in `stage`'s order: [`order`], except in Done, where the cards with no place
/// (they reached Done off this board: an agent, an edit, another machine) come first, newest
/// first, so the five Done shows are the latest.
pub fn order_in(stage: Stage, numbers: &[u32], places: &[u32]) -> Vec<u32> {
    if stage != Stage::Done {
        return order(numbers, places);
    }
    let placed: HashSet<u32> = places.iter().copied().collect();
    let mut fresh: Vec<u32> = numbers
        .iter()
        .copied()
        .filter(|n| !placed.contains(n))
        .collect();
    fresh.sort_unstable_by(|a, b| b.cmp(a));
    fresh.dedup();
    let mut out = fresh;
    out.extend(
        order(numbers, places)
            .into_iter()
            .filter(|n| placed.contains(n)),
    );
    out
}

/// The five columns: every card that passes `filter`, Done cut to [`DONE_SHOWN`].
pub fn board(cards: &[Card], filter: &BoardFilter) -> Vec<Column> {
    STAGES
        .iter()
        .map(|&stage| {
            let all: Vec<Card> = cards
                .iter()
                .filter(|c| c.stage == stage && filter.matches(c))
                .cloned()
                .collect();
            let count = all.len();
            let shown = if stage == Stage::Done {
                all.into_iter().take(DONE_SHOWN).collect()
            } else {
                all
            };
            let more = count - shown.len();
            Column {
                stage,
                cards: shown,
                count,
                more,
            }
        })
        .collect()
}

/// The List: every card that passes `filter`, grouped by stage in the board's order; a stage
/// with no card has no group.
pub fn list_groups(cards: &[Card], filter: &BoardFilter) -> Vec<(Stage, Vec<Card>)> {
    STAGES
        .iter()
        .filter_map(|&stage| {
            let group: Vec<Card> = cards
                .iter()
                .filter(|c| c.stage == stage && filter.matches(c))
                .cloned()
                .collect();
            (!group.is_empty()).then_some((stage, group))
        })
        .collect()
}

/// How the List groups its rows: by whose turn or by stage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GroupBy {
    /// Waiting for you, Agents working, Queued, Not started, Done this week.
    #[default]
    Turn,
    /// The five stages.
    Stage,
}

impl GroupBy {
    /// `turn` or `stage`, as the layout keeps it.
    pub fn as_str(self) -> &'static str {
        match self {
            GroupBy::Turn => "turn",
            GroupBy::Stage => "stage",
        }
    }

    /// The grouping of a saved id; by whose turn for anything else.
    pub fn from_id(id: &str) -> Self {
        if id == "stage" {
            GroupBy::Stage
        } else {
            GroupBy::Turn
        }
    }
}

/// The List grouped by whose turn: every card that passes `filter`, in the groups' order
/// ([`TurnGroup::ALL`]), each by number, as the Work tool lists them; Done only this week's. A group with no
/// card has no heading.
pub fn turn_groups(
    cards: &[Card],
    filter: &BoardFilter,
    now: SystemTime,
) -> Vec<(TurnGroup, Vec<Card>)> {
    TurnGroup::ALL
        .iter()
        .filter_map(|&group| {
            let mut cards: Vec<Card> = cards
                .iter()
                .filter(|c| c.turn.group() == group && filter.matches(c))
                .filter(|c| group != TurnGroup::Done || c.done_this_week(now))
                .cloned()
                .collect();
            // By number, as the Work tool lists them: a group spans columns, so no one
            // column's order fits it, and both views show the same order.
            cards.sort_by_key(|c| c.number);
            (!cards.is_empty()).then_some((group, cards))
        })
        .collect()
}

/// How many cards reached Done this week: the Done strip's number.
pub fn done_this_week(cards: &[Card], filter: &BoardFilter, now: SystemTime) -> usize {
    cards
        .iter()
        .filter(|c| filter.matches(c) && c.done_this_week(now))
        .count()
}

/// The id of this machine in the Machine filter, as `task.md` writes it.
const LOCAL: &str = "local";

/// The header's two chips: how many tasks wait for the person, and how many agents work on tasks
/// now against the limit (`None` while the runner has not said).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeaderChips {
    /// "Waiting for you N".
    pub waiting: usize,
    /// "Agents N / M": the agents working on tasks.
    pub agents: usize,
    /// The limit, `glint.work.maxAgents`.
    pub limit: Option<usize>,
    /// With another machine set up, one count per machine instead: "This Mac 2/3 · Home PC 3/4 · in
    /// use".
    pub machines: Vec<super::MachineCount>,
}

impl HeaderChips {
    /// What they say, in `locale`: `["Waiting for you 2", "Agents 1 / 3"]`; a chip with
    /// nothing to say is left out ("Waiting for you 0" is not drawn).
    pub fn texts(&self, locale: glint_l10n::Locale) -> Vec<String> {
        let mut out = Vec::new();
        if self.waiting > 0 {
            out.push(tr!(locale, "Waiting for you {n}", n = self.waiting));
        }
        if !self.machines.is_empty() {
            out.push(super::machine_counts(&self.machines, locale));
            return out;
        }
        out.push(match self.limit {
            Some(limit) => tr!(
                locale,
                "Agents {n} / {limit}",
                n = self.agents,
                limit = limit
            ),
            None => tr!(locale, "Agents {n}", n = self.agents),
        });
        out
    }
}

/// Where a moved card lands in its column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// Before this card.
    Before(u32),
    /// After this card.
    After(u32),
    /// Where a card entering the column goes: the end (the back of the queue), except in Done,
    /// where it goes first, so the five Done shows are the latest.
    Default,
}

/// The machine's new order after card `number` moves to `stage` at `slot`: every card of
/// every column, column by column. `cards` is every task (no filter), as [`Inputs::cards`]
/// orders them.
pub fn arrange(cards: &[Card], number: u32, stage: Stage, slot: Slot) -> Vec<u32> {
    let mut out = Vec::with_capacity(cards.len());
    for column in STAGES {
        let mut numbers: Vec<u32> = cards
            .iter()
            .filter(|c| c.stage == column && c.number != number)
            .map(|c| c.number)
            .collect();
        if column == stage {
            let at = match slot {
                Slot::Before(other) => numbers.iter().position(|n| *n == other),
                Slot::After(other) => numbers.iter().position(|n| *n == other).map(|i| i + 1),
                Slot::Default => None,
            };
            let at = at.unwrap_or(if stage == Stage::Done {
                0
            } else {
                numbers.len()
            });
            numbers.insert(at, number);
        }
        out.extend(numbers);
    }
    out
}

/// The stage after `stage`, or before it when `back`; none past either end.
pub fn next_stage(stage: Stage, back: bool) -> Option<Stage> {
    let ix = STAGES.iter().position(|s| *s == stage)?;
    if back {
        ix.checked_sub(1).map(|i| STAGES[i])
    } else {
        STAGES.get(ix + 1).copied()
    }
}

/// List or Board: remembered per project.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BoardViewMode {
    /// The rows grouped by stage.
    List,
    /// Five columns.
    #[default]
    Board,
}

impl BoardViewMode {
    /// `list` or `board`, as the layout keeps it.
    pub fn as_str(self) -> &'static str {
        match self {
            BoardViewMode::List => "list",
            BoardViewMode::Board => "board",
        }
    }

    /// The mode of a saved id; Board for anything else.
    pub fn from_id(id: &str) -> Self {
        if id == "list" {
            BoardViewMode::List
        } else {
            BoardViewMode::Board
        }
    }
}

/// How wide a board card was last drawn, by task number. A drag reads it to draw the card it
/// lifts at the width it had on the board.
type CardWidths = std::rc::Rc<std::cell::RefCell<HashMap<u32, gpui_kit::Pixels>>>;

/// A card being dragged.
#[derive(Clone, Debug)]
pub struct DraggedCard {
    /// The task.
    pub number: u32,
    /// The card as the board drew it when the drag began: the pointer carries the same card.
    card: Card,
    /// The board's card widths.
    widths: CardWidths,
}

/// The width a lifted card takes when the board has not drawn it yet (a drag from the List
/// before the board was ever shown): about a column on a laptop screen.
const DRAG_FALLBACK_WIDTH: f32 = 240.;

/// The card under the pointer while it is dragged: the board's card, drawn by the same code
/// at the width it had in its column, so what moves is what was picked up. Only the clicks
/// are missing; a drag ends before anything in it could be clicked.
struct DraggedCardView(DraggedCard);

impl Render for DraggedCardView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let card = &self.0.card;
        let number = card.number;
        let width = self
            .0
            .widths
            .borrow()
            .get(&number)
            .copied()
            .unwrap_or(px(DRAG_FALLBACK_WIDTH));
        card_face(card, CardIds::DRAG, SystemTime::now(), locale, &t, cx)
            .w(width)
            .opacity(0.9)
            .when_some(card.from, |surface, from| {
                surface.child(from_line(CardIds::DRAG, number, from, locale, &t))
            })
    }
}

/// The names a card's parts go by: the board's card and the lifted one are drawn by the
/// same code and told apart in tests and scenes by these.
#[derive(Clone, Copy)]
struct CardIds {
    card: &'static str,
    problems: &'static str,
    turn: &'static str,
    meta: &'static str,
    from: &'static str,
    issue: &'static str,
}

impl CardIds {
    const BOARD: CardIds = CardIds {
        card: "work-card",
        problems: "work-card-problems",
        turn: "work-card-turn",
        meta: "work-card-meta",
        from: "work-card-from",
        issue: "work-card-issue",
    };
    const DRAG: CardIds = CardIds {
        card: "work-card-drag",
        problems: "work-card-drag-problems",
        turn: "work-card-drag-turn",
        meta: "work-card-drag-meta",
        from: "work-card-drag-from",
        issue: "work-card-drag-issue",
    };
}

/// A board card without its clicks: the number (and a warning by it), the title, whose turn
/// it is and the muted line. The board and a drag both draw a card with it.
fn card_face(
    card: &Card,
    ids: CardIds,
    now: SystemTime,
    locale: glint_l10n::Locale,
    t: &glint_theme::Theme,
    cx: &App,
) -> glint_ui::Card {
    let number = card.number;
    card_surface((ids.card, number as usize).into(), t, cx)
        .debug_selector(move || format!("{}-{number}", ids.card))
        .gap(px(6.))
        .font_family(t.font.ui_family.clone())
        .text_size(t.font.ui_size)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.faint)
                .child(glint_tasks::format_number(number))
                .when(!card.problems.is_empty(), |row| {
                    let tip: SharedString = card.problems.join("\n").into();
                    row.child(
                        div()
                            .id((ids.problems, number as usize))
                            .debug_selector(move || format!("{}-{number}", ids.problems))
                            .child(icon(IconName::TriangleAlert, px(12.), t.status.warning))
                            .tip(move |_, _| glint_ui::tooltip(tip.clone())),
                    )
                }),
        )
        .child(
            div()
                .text_color(t.text.primary)
                .line_clamp(2)
                .text_ellipsis()
                .child(card.title.clone()),
        )
        .when_some(
            card.problems
                .iter()
                .find(|p| p.contains("task.json"))
                .cloned(),
            |d, error| d.child(div().text_color(t.status.error).child(error)),
        )
        .child(
            div()
                .debug_selector(move || format!("{}-{number}", ids.turn))
                .flex()
                .min_w_0()
                .child(turn::chip(&card.turn, now, locale, cx)),
        )
        .when(!card.meta.is_empty() || card.issue.is_some(), |surface| {
            // "went on while you were away" is a line of its own: on the line with the rest it was
            // cut, and the parts after it, down to "…". How old what the card shows is takes two.
            let away = tr!(locale, "went on while you were away");
            let (own, rest): (Vec<_>, Vec<_>) = card
                .meta
                .iter()
                .partition(|part| **part == away || card.last_seen.as_ref() == Some(*part));
            let surface = surface.children(own.into_iter().map(|part| {
                div()
                    .min_w_0()
                    .line_clamp(3)
                    .text_ellipsis()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child(part.clone())
            }));
            if rest.is_empty() && card.issue.is_none() {
                return surface;
            }
            // The branch's `+N −M` in the git colours, as everywhere; the rest muted.
            let changes = card.changes.map(|(a, r)| format!("+{a} −{r}"));
            let mut line = div()
                .debug_selector(move || format!("{}-{number}", ids.meta))
                .flex()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.faint);
            // The issue first: its id is short, and the rest is cut before it.
            if let Some(issue) = &card.issue {
                line = line.child(super::issue::mark(
                    issue,
                    (ids.issue, number as usize),
                    locale,
                    t,
                ));
            }
            for (i, part) in rest.iter().enumerate() {
                if i > 0 || card.issue.is_some() {
                    line = line.child(div().flex_none().child(" · "));
                }
                line = match (&changes, card.changes) {
                    (Some(text), Some((a, r))) if text == *part => line.child(
                        div()
                            .flex()
                            .flex_none()
                            .gap(px(4.))
                            .child(div().text_color(t.git.added).child(format!("+{a}")))
                            .child(div().text_color(t.git.deleted).child(format!("−{r}"))),
                    ),
                    _ => line.child(div().min_w_0().truncate().child((*part).clone())),
                };
            }
            surface.child(line)
        })
}

/// A run's `⟳ from 105` line, without its click.
fn from_line(
    ids: CardIds,
    number: u32,
    from: u32,
    locale: glint_l10n::Locale,
    t: &glint_theme::Theme,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id((ids.from, number as usize))
        .debug_selector(move || format!("{}-{number}", ids.from))
        .flex()
        .items_center()
        .gap(px(4.))
        .text_size(t.font.ui_size_sm)
        .text_color(t.text.faint)
        .child(icon(IconName::RefreshCw, px(12.), t.text.faint))
        .child(super::schedule::from_text(from, locale))
}

/// A card's surface: Glint's card in the page's color, which stands off the column's.
fn card_surface(id: gpui_kit::ElementId, t: &glint_theme::Theme, cx: &App) -> glint_ui::Card {
    glint_ui::Card::new(id)
        .bg(glint_kit::tokens::colors(cx).background)
        .text_color(t.text.secondary)
}

/// The board's view. See the [module docs](self).
pub struct BoardView {
    focus_handle: FocusHandle,
    snapshot: Snapshot,
    chats: Vec<Row>,
    links: ChatLinks,
    places: Vec<u32>,
    pending: HashMap<u32, Stage>,
    mode: BoardViewMode,
    /// How the List groups its rows.
    group_by: GroupBy,
    /// Done is open as a column although none of its cards is selected (a click on its strip);
    /// otherwise it is the narrow strip.
    done_open: bool,
    /// The List's "Done this week" group is open.
    done_group_open: bool,
    /// Redraws the cards once a minute while an agent's time moves.
    tick: Option<gpui_kit::Task<()>>,
    filter: BoardFilter,
    filter_shown: bool,
    filter_input: Entity<InputState>,
    /// The selected card (the task panel shows it).
    selected: Option<u32>,
    /// Whether the tasks have been read once.
    ready: bool,
    cards: Vec<Card>,
    /// How wide each card was last drawn; a drag draws the card it lifts at that width.
    card_widths: CardWidths,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<WorkEvent> for BoardView {}

impl Focusable for BoardView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BoardView {
    /// An empty board; the host gives it the project's tasks.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let locale = glint_ui::locale(cx);
        let filter_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!(locale, "Filter by number or title"))
        });
        let subscription = cx.subscribe_in(
            &filter_input,
            window,
            |this, input, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    let text = input.read(cx).value().to_string();
                    if this.filter.text != text {
                        this.filter.text = text;
                        this.filter_changed(cx);
                    }
                }
            },
        );
        Self {
            focus_handle: cx.focus_handle(),
            snapshot: Snapshot::default(),
            chats: Vec::new(),
            links: ChatLinks::default(),
            places: Vec::new(),
            pending: HashMap::new(),
            mode: BoardViewMode::default(),
            group_by: GroupBy::default(),
            done_open: false,
            done_group_open: false,
            tick: None,
            filter: BoardFilter::default(),
            filter_shown: false,
            filter_input,
            selected: None,
            ready: false,
            cards: Vec::new(),
            card_widths: CardWidths::default(),
            _subscriptions: vec![subscription],
        }
    }

    /// Shows a newly read snapshot; a move made here that it shows is no longer pending.
    pub fn set_snapshot(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        self.pending.retain(|number, stage| {
            snapshot
                .task(*number)
                .is_some_and(|entry| entry.stage() != *stage)
        });
        self.snapshot = snapshot;
        self.ready = true;
        self.rebuild(cx);
    }

    /// Forgets a move that could not be written: the card goes back.
    pub fn drop_pending(&mut self, number: u32, cx: &mut Context<Self>) {
        if self.pending.remove(&number).is_some() {
            self.rebuild(cx);
        }
    }

    /// The project's chats and the machine's links.
    pub fn set_chats(&mut self, chats: Vec<Row>, links: ChatLinks, cx: &mut Context<Self>) {
        if self.chats != chats || self.links != links {
            self.chats = chats;
            self.links = links;
            self.rebuild(cx);
        }
    }

    /// The machine's order of the cards.
    pub fn set_places(&mut self, places: Vec<u32>, cx: &mut Context<Self>) {
        if self.places != places {
            self.places = places;
            self.rebuild(cx);
        }
    }

    /// The tasks it shows, as the host last gave them.
    pub fn snapshot_shown(&self) -> Snapshot {
        self.snapshot.clone()
    }

    /// The machine's order as the board last had it.
    pub fn places(&self) -> &[u32] {
        &self.places
    }

    /// List or Board.
    pub fn mode(&self) -> BoardViewMode {
        self.mode
    }

    /// Shows the List or the Board.
    pub fn set_mode(&mut self, mode: BoardViewMode, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.mode = mode;
            self.keep_selection_visible();
            cx.emit(WorkEvent::BoardChanged);
            cx.notify();
        }
    }

    /// The filter.
    pub fn filter(&self) -> &BoardFilter {
        &self.filter
    }

    /// Sets the filter (a saved one, or a test's).
    pub fn set_filter(&mut self, filter: BoardFilter, window: &mut Window, cx: &mut Context<Self>) {
        let text = filter.text.clone();
        self.filter = filter;
        self.filter_input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        self.filter_changed(cx);
    }

    /// Clears the filter: the chip's "×".
    pub fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_filter(BoardFilter::default(), window, cx);
        self.filter_shown = false;
        cx.notify();
    }

    fn filter_changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(WorkEvent::BoardChanged);
        self.keep_selection_visible();
        cx.notify();
    }

    /// Done's "N more": the List, filtered to Done.
    pub fn show_all_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut filter = self.filter.clone();
        filter.stage = Some(Stage::Done);
        self.set_filter(filter, window, cx);
        // Every done task, not only this week's: the List by stage.
        self.set_group_by(GroupBy::Stage, cx);
        self.set_mode(BoardViewMode::List, cx);
    }

    /// The selected card.
    pub fn selected(&self) -> Option<u32> {
        self.selected
    }

    /// Selects `number` (the panel follows it, by the event).
    pub fn select(&mut self, number: u32, cx: &mut Context<Self>) {
        self.selected = Some(number);
        cx.emit(WorkEvent::Selected(number));
        cx.notify();
    }

    /// Selects `number` without saying so (the host shows a task it made).
    pub fn show(&mut self, number: u32, cx: &mut Context<Self>) {
        self.selected = Some(number);
        cx.notify();
    }

    /// Every card, in the board's order (no filter).
    pub fn cards(&self) -> &[Card] {
        &self.cards
    }

    /// The columns as drawn.
    pub fn columns(&self) -> Vec<Column> {
        board(&self.cards, &self.filter)
    }

    /// The List's groups as drawn.
    pub fn groups(&self) -> Vec<(Stage, Vec<Card>)> {
        list_groups(&self.cards, &self.filter)
    }

    /// How many of this project's chats belong to no task (the empty state's action).
    pub fn loose_chats(&self) -> usize {
        // Only chats with a session, as the picker lists them: one not started yet cannot
        // be made a task.
        self.chats
            .iter()
            .filter(|row| {
                super::chat_key(row).is_some_and(|key| {
                    self.links
                        .task_of(&key)
                        .is_none_or(|t| self.snapshot.task(t).is_none())
                })
            })
            .count()
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        self.cards = Inputs {
            snapshot: &self.snapshot,
            chats: &self.chats,
            links: &self.links,
            places: &self.places,
            pending: &self.pending,
            locale: glint_ui::locale(cx),
        }
        .cards();
        self.keep_selection_visible();
        self.keep_ticking(cx);
        cx.notify();
    }

    /// Starts the minute's redraw while a card's agent time moves, and stops it after: the time is
    /// worked out when drawn, so no rebuild is needed.
    fn keep_ticking(&mut self, cx: &mut Context<Self>) {
        let moves = self.cards.iter().any(|c| c.turn.moves());
        if !moves {
            self.tick = None;
        } else if self.tick.is_none() {
            self.tick = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(turn::TICK).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }));
        }
    }

    /// The header's chips: tasks waiting for the person, and the slots tasks hold against
    /// the limit, as the runner counts them.
    pub fn header_chips(&self) -> HeaderChips {
        let mut filter = self.filter.clone();
        filter.waiting = false;
        HeaderChips {
            waiting: self
                .cards
                .iter()
                .filter(|c| c.turn.is_you() && filter.matches(c))
                .count(),
            // The runner's own count, the one the status bar and "Queued · slots" use.
            agents: self.snapshot.agents_working,
            limit: (self.snapshot.agent_limit > 0).then_some(self.snapshot.agent_limit),
            machines: self.snapshot.machines.clone(),
        }
    }

    /// The header's "Waiting for you": shows only the tasks that wait for the person, or
    /// every task again (`glint.work.filterWaiting`).
    pub fn toggle_waiting(&mut self, cx: &mut Context<Self>) {
        self.filter.waiting = !self.filter.waiting;
        self.filter_changed(cx);
    }

    /// How the List groups its rows.
    pub fn group_by(&self) -> GroupBy {
        self.group_by
    }

    /// Groups the List by whose turn or by stage (`glint.work.groupBy`).
    pub fn set_group_by(&mut self, group_by: GroupBy, cx: &mut Context<Self>) {
        if self.group_by != group_by {
            self.group_by = group_by;
            self.keep_selection_visible();
            cx.emit(WorkEvent::BoardChanged);
            cx.notify();
        }
    }

    /// Whether Done is drawn as a column: it was opened, or one of its cards is selected.
    /// Otherwise it is the strip "Done · N this week".
    pub fn done_open(&self) -> bool {
        self.done_open
            || self
                .selected
                .and_then(|n| self.card(n))
                .is_some_and(|c| c.stage == Stage::Done)
    }

    /// Opens Done as a column (a click on its strip), or folds it back (`false`).
    pub fn set_done_open(&mut self, open: bool, cx: &mut Context<Self>) {
        // Done can be open only because one of its cards is selected: folding it then lets
        // go of that card too.
        if self.done_open() != open {
            self.done_open = open;
            if !open && self.done_open() {
                self.selected = None;
            }
            self.keep_selection_visible();
            cx.notify();
        }
    }

    /// The List's "Done this week" group opens or closes.
    pub fn toggle_done_group(&mut self, cx: &mut Context<Self>) {
        self.done_group_open = !self.done_group_open;
        self.keep_selection_visible();
        cx.notify();
    }

    /// The List's groups by whose turn, as drawn (Done this week's cards only when open).
    pub fn turn_groups(&self, now: SystemTime) -> Vec<(TurnGroup, Vec<Card>)> {
        turn_groups(&self.cards, &self.filter, now)
    }

    /// The Done strip's text, `Done · 3 this week`, while Done is a strip.
    pub fn done_strip(&self, locale: glint_l10n::Locale) -> Option<String> {
        (!self.done_open()).then(|| {
            tr!(
                locale,
                "Done · {n} this week",
                n = done_this_week(&self.cards, &self.filter, SystemTime::now())
            )
        })
    }

    /// The agent a column's header shows, by id: the project's planner, builder or
    /// reviewer; none for Inbox and Done.
    pub fn column_agent(&self, stage: Stage) -> Option<String> {
        let role = super::column_role(stage)?;
        // No agent known yet (settings not read): no mark, rather than a "?" one.
        let agent = self.snapshot.roles_config.defaults.of(role);
        (!agent.is_empty()).then(|| agent.to_owned())
    }

    /// Picks `agent` for the column of `stage`: the project's setting for its role is
    /// written (`glint.work.buildAgent` for In Progress).
    pub fn pick_column_agent(&mut self, stage: Stage, agent: String, cx: &mut Context<Self>) {
        if let Some(role) = super::column_role(stage) {
            cx.emit(WorkEvent::SetRoleSetting(
                super::role_setting_key(role),
                agent,
            ));
        }
    }

    /// Drops the selection when its card is not drawn (gone, hidden by the filter or behind
    /// Done's "N more"), so the keys never act on a card the person cannot see.
    fn keep_selection_visible(&mut self) {
        if let Some(selected) = self.selected
            && !self.walk().iter().flatten().any(|n| *n == selected)
        {
            self.selected = None;
        }
    }

    /// The cards in the order the keyboard walks them, per column (the List: one column).
    fn walk(&self) -> Vec<Vec<u32>> {
        match self.mode {
            BoardViewMode::Board => self
                .columns()
                .into_iter()
                .map(|c| c.cards.into_iter().map(|c| c.number).collect())
                .collect(),
            BoardViewMode::List => vec![self.list_numbers()],
        }
    }

    /// The List's rows, top to bottom, as drawn.
    fn list_numbers(&self) -> Vec<u32> {
        match self.group_by {
            GroupBy::Stage => self
                .groups()
                .into_iter()
                .flat_map(|(_, cards)| cards.into_iter().map(|c| c.number))
                .collect(),
            GroupBy::Turn => self
                .turn_groups(SystemTime::now())
                .into_iter()
                .filter(|(group, _)| *group != TurnGroup::Done || self.done_group_open)
                .flat_map(|(_, cards)| cards.into_iter().map(|c| c.number))
                .collect(),
        }
    }

    /// Moves the selection by `dy` within its column, or `dx` columns across (to the card at
    /// the same height, or the column's last). The first move selects the first card.
    pub fn move_selection(&mut self, dx: isize, dy: isize, cx: &mut Context<Self>) {
        let walk = self.walk();
        let at = self.selected.and_then(|n| {
            walk.iter()
                .enumerate()
                .find_map(|(c, cards)| cards.iter().position(|x| *x == n).map(|r| (c, r)))
        });
        let target = match at {
            None => walk.iter().find_map(|cards| cards.first().copied()),
            Some((c, r)) if dx == 0 => {
                let cards = &walk[c];
                let r = r
                    .saturating_add_signed(dy)
                    .min(cards.len().saturating_sub(1));
                cards.get(r).copied()
            }
            Some((c, r)) => {
                // The next column that has a card, in the direction asked.
                let mut col = c;
                loop {
                    let next = col.checked_add_signed(dx.signum());
                    let Some((next, cards)) = next.and_then(|n| Some((n, walk.get(n)?))) else {
                        break None;
                    };
                    col = next;
                    if !cards.is_empty() {
                        break cards.get(r.min(cards.len() - 1)).copied();
                    }
                }
            }
        };
        if let Some(number) = target
            && Some(number) != self.selected
        {
            self.select(number, cx);
        }
    }

    /// Enter on the selected card: its task in the panel, which takes the keyboard.
    pub fn open_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(number) = self.selected {
            cx.emit(WorkEvent::ShowTask(number, true));
        }
    }

    /// A click on card `number` (`clicks` in a row): it is selected and its task shows in the
    /// panel, the keyboard left on the board; a double click gives the panel the keyboard.
    pub fn click_card(&mut self, number: u32, clicks: usize, cx: &mut Context<Self>) {
        self.select(number, cx);
        cx.emit(WorkEvent::ShowTask(number, clicks >= 2));
    }

    fn card(&self, number: u32) -> Option<&Card> {
        self.cards.iter().find(|c| c.number == number)
    }

    /// Moves card `number` to `stage` at `slot`: the stage is written when it changed, the
    /// machine's order always. A card that cannot be written does not move; the host says why.
    pub fn move_card(&mut self, number: u32, stage: Stage, slot: Slot, cx: &mut Context<Self>) {
        let Some(card) = self.card(number).cloned() else {
            return;
        };
        // A card let go over itself stays where it is.
        if let Slot::Before(other) | Slot::After(other) = slot
            && other == number
        {
            return;
        }
        if let Some(why) = card.read_only {
            cx.emit(WorkEvent::CannotMove(why));
            return;
        }
        let places = arrange(&self.cards, number, stage, slot);
        let stands_there = |c: &Card| c.number == number || c.stage == stage;
        let mut column = places.clone();
        column.retain(|n| self.card(*n).is_some_and(stands_there));
        let changed = card.stage != stage;
        if changed {
            self.pending.insert(number, stage);
        }
        self.places = places.clone();
        self.selected = Some(number);
        self.rebuild(cx);
        cx.emit(WorkEvent::Arrange {
            task: number,
            stage: changed.then_some(stage),
            column,
            places,
        });
    }

    /// ⌥→ and ⌥←: the selected card to the next or previous stage.
    pub fn move_selected_stage(&mut self, back: bool, cx: &mut Context<Self>) {
        let Some(card) = self.selected.and_then(|n| self.card(n)).cloned() else {
            return;
        };
        if let Some(stage) = next_stage(card.stage, back) {
            self.move_card(card.number, stage, Slot::Default, cx);
        }
    }

    /// ⌥↑ and ⌥↓: the selected card one place up or down in its column, past the cards
    /// the filter shows.
    pub fn move_selected_place(&mut self, up: bool, cx: &mut Context<Self>) {
        let Some(card) = self.selected.and_then(|n| self.card(n)).cloned() else {
            return;
        };
        // The cards drawn in its column: past the filter, and in Done only the five shown.
        let shown: Vec<u32> = match self.mode {
            BoardViewMode::Board => self
                .columns()
                .into_iter()
                .find(|c| c.stage == card.stage)
                .map(|c| c.cards.into_iter().map(|c| c.number).collect())
                .unwrap_or_default(),
            BoardViewMode::List => self
                .groups()
                .into_iter()
                .find(|(stage, _)| *stage == card.stage)
                .map(|(_, cards)| cards.into_iter().map(|c| c.number).collect())
                .unwrap_or_default(),
        };
        let Some(at) = shown.iter().position(|n| *n == card.number) else {
            return;
        };
        let slot = if up {
            match at.checked_sub(1) {
                Some(i) => Slot::Before(shown[i]),
                None => return,
            }
        } else {
            match shown.get(at + 1) {
                Some(n) => Slot::After(*n),
                None => return,
            }
        };
        self.move_card(card.number, card.stage, slot, cx);
    }

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let mode = self.mode;
        let this = cx.entity().downgrade();
        let view_switch = SegmentedControl::new(
            "work-board-mode",
            [
                tr!(locale, "List").to_string(),
                tr!(locale, "Board").to_string(),
            ],
        )
        .selected(match mode {
            BoardViewMode::List => 0,
            BoardViewMode::Board => 1,
        })
        .on_select({
            let this = this;
            move |ix, _, cx| {
                let mode = if ix == 0 {
                    BoardViewMode::List
                } else {
                    BoardViewMode::Board
                };
                this.update(cx, |this, cx| this.set_mode(mode, cx)).ok();
            }
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(40.))
            .px(px(12.))
            .child(
                div()
                    .flex_shrink(1.)
                    .min_w(px(48.))
                    .max_w(px(240.))
                    .truncate()
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .text_color(t.text.primary)
                    .child(self.snapshot.project_name()),
            )
            .child(div().flex_none().child(view_switch))
            // Group by and the chips give way when the tab is narrow: Filter and "+ Task"
            // at the right always show whole.
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .items_center()
                    .gap(px(8.))
                    .children(self.render_group_by(cx))
                    .children(self.render_header_chips(cx)),
            )
            .child(
                Button::new("work-board-filter")
                    .ghost()
                    .size(ButtonSize::IconSm)
                    .icon(IconName::ListFilter)
                    .says(tr!(locale, "Filter").to_string())
                    .selected(self.filter_shown)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.filter_shown = !this.filter_shown;
                        if this.filter_shown {
                            this.filter_input.update(cx, |f, cx| f.focus(window, cx));
                        }
                        cx.notify();
                    })),
            )
            .child(
                Button::new("work-board-new-task")
                    .outline()
                    .small()
                    .icon(IconName::Plus)
                    .label(tr!(locale, "Task").to_string())
                    .says(tr!(locale, "New Task").to_string())
                    .on_click(
                        cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(WorkEvent::NewTaskIn(None))),
                    ),
            )
            .into_any_element()
    }

    /// The List's "Group by" menu: whose turn or stage.
    fn render_group_by(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.mode != BoardViewMode::List {
            return None;
        }
        let locale = glint_ui::locale(cx);
        let current = self.group_by;
        let name = |g: GroupBy, locale| match g {
            GroupBy::Turn => tr!(locale, "whose turn").to_string(),
            GroupBy::Stage => tr!(locale, "stage", in "group by").to_string(),
        };
        let this = cx.entity().downgrade();
        Some(
            Button::new("work-board-group-by")
                .ghost()
                .small()
                // The value only, to leave the header room; the whole phrase on hover.
                .label(name(current, locale))
                .says(tr!(
                    locale,
                    "Group by: {what}",
                    what = name(current, locale)
                ))
                .dropdown_caret(true)
                .dropdown_menu_with_anchor(gpui_kit::Anchor::TopLeft, move |mut menu, _, cx| {
                    let locale = glint_ui::locale(cx);
                    for group in [GroupBy::Turn, GroupBy::Stage] {
                        let this = this.clone();
                        menu = menu.item(
                            PopupMenuItem::new(name(group, locale))
                                .checked(current == group)
                                .on_click(move |_, _, cx| {
                                    this.update(cx, |this, cx| this.set_group_by(group, cx))
                                        .ok();
                                }),
                        );
                    }
                    menu
                })
                .into_any_element(),
        )
    }

    /// "Waiting for you N" (amber; a click filters to those tasks, again clears) and
    /// "Agents N / M".
    ///
    /// shadcn: the kit's `Button` (a toggle, pressed while it filters) and `Badge`.
    fn render_header_chips(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let chips = self.header_chips();
        let mut out = Vec::new();
        // Kept while it filters, even at 0, so the filter can be seen and turned off here.
        if chips.waiting > 0 || self.filter.waiting {
            let text = tr!(locale, "Waiting for you {n}", n = chips.waiting);
            let button = Button::new("work-board-waiting")
                .outline()
                .small()
                .icon(IconName::CircleAlert)
                .label(text)
                .selected(self.filter.waiting)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_waiting(cx)));
            let button = if self.filter.waiting {
                // As shadcn tints what went wrong, in the color of what waits.
                let amber = t.status.warning;
                button.colors(amber.opacity(0.2), amber.opacity(0.3), amber)
            } else {
                button
            };
            out.push(
                div()
                    .debug_selector(|| "work-board-waiting".into())
                    .child(button)
                    .into_any_element(),
            );
        }
        if let Some(text) = chips.texts(locale).pop() {
            out.push(
                div()
                    .debug_selector(|| "work-board-agents".into())
                    .child(
                        glint_kit::badge::Badge::new()
                            .outline()
                            .gap(px(4.))
                            .whitespace_nowrap()
                            .child(icon(IconName::Bot, px(12.), t.text.faint))
                            .child(text),
                    )
                    .into_any_element(),
            );
        }
        out
    }

    /// The filter's field and agent menu, while shown.
    fn render_filter_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.filter_shown {
            return None;
        }
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let agents: Vec<Agent> = {
            let mut seen = Vec::new();
            for agent in self.cards.iter().filter_map(|c| c.agent) {
                if !seen.iter().any(|a: &Agent| a.as_str() == agent.as_str()) {
                    seen.push(agent);
                }
            }
            seen
        };
        let current = self.filter.agent.clone();
        let label = match &current {
            Some(id) => agents
                .iter()
                .find(|a| a.as_str() == id)
                .map_or_else(|| id.clone(), |a| a.label().to_string()),
            None => tr!(locale, "Any agent").to_string(),
        };
        let this = cx.entity().downgrade();
        let menu = Button::new("work-board-agent")
            .outline()
            .small()
            .label(label)
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(gpui_kit::Anchor::TopRight, move |mut menu, _, cx| {
                let locale = glint_ui::locale(cx);
                let pick = |agent: Option<String>| {
                    let this = this.clone();
                    move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        this.update(cx, |this, cx| {
                            this.filter.agent = agent.clone();
                            this.filter_changed(cx);
                        })
                        .ok();
                    }
                };
                menu = menu.item(
                    PopupMenuItem::new(tr!(locale, "Any agent").to_string())
                        .checked(current.is_none())
                        .on_click(pick(None)),
                );
                for agent in &agents {
                    let id = agent.as_str().to_string();
                    menu = menu.item(
                        PopupMenuItem::new(agent.label().to_string())
                            .checked(current.as_deref() == Some(id.as_str()))
                            .on_click(pick(Some(id))),
                    );
                }
                menu
            });
        Some(
            glint_ui::filter_row()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&self.filter_input).prefix(icon(
                            IconName::Search,
                            px(14.),
                            t.text.faint,
                        ))),
                )
                .child(menu)
                .children(self.render_machine_filter(cx))
                .into_any_element(),
        )
    }

    /// The filter's Machine menu: All, this machine, each machine; only with another machine set
    /// up.
    fn render_machine_filter(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let machines = self.snapshot.machines.clone();
        let local = machines.first()?.id.clone();
        let locale = glint_ui::locale(cx);
        let current = self.filter.machine.clone();
        let label = match &current {
            Some(id) => self.machine_label(id),
            None => tr!(locale, "Any machine").to_string(),
        };
        let this = cx.entity().downgrade();
        Some(
            Button::new("work-board-machine")
                .outline()
                .small()
                .label(label)
                .dropdown_caret(true)
                .dropdown_menu_with_anchor(gpui_kit::Anchor::TopRight, move |mut menu, _, cx| {
                    let locale = glint_ui::locale(cx);
                    let pick = |machine: Option<String>| {
                        let this = this.clone();
                        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                            this.update(cx, |this, cx| {
                                this.filter.machine = machine.clone();
                                this.filter_changed(cx);
                            })
                            .ok();
                        }
                    };
                    menu = menu.item(
                        PopupMenuItem::new(tr!(locale, "Any machine").to_string())
                            .checked(current.is_none())
                            .on_click(pick(None)),
                    );
                    for count in &machines {
                        let id = if count.id == local {
                            LOCAL.to_string()
                        } else {
                            count.id.clone()
                        };
                        menu = menu.item(
                            PopupMenuItem::new(count.name.clone())
                                .checked(current.as_deref() == Some(id.as_str()))
                                .on_click(pick(Some(id))),
                        );
                    }
                    menu
                })
                .into_any_element(),
        )
    }

    /// A machine's name in the filter: this one's ("This Mac"), or another's.
    fn machine_label(&self, id: &str) -> String {
        let machines = &self.snapshot.machines;
        if id == LOCAL {
            return machines
                .first()
                .map_or_else(|| id.to_owned(), |count| count.name.clone());
        }
        machines
            .iter()
            .find(|count| count.id == id)
            .map_or_else(|| id.to_owned(), |count| count.name.clone())
    }

    /// The chip under the header while the filter narrows the cards.
    fn render_chip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.filter.is_empty() {
            return None;
        }
        let locale = glint_ui::locale(cx);
        let mut parts = Vec::new();
        if self.filter.waiting {
            parts.push(TurnGroup::Waiting.label(locale).to_string());
        }
        if let Some(stage) = self.filter.stage {
            parts.push(stage_name(stage, locale).to_string());
        }
        if !self.filter.text.trim().is_empty() {
            parts.push(format!("“{}”", self.filter.text.trim()));
        }
        if let Some(agent) = &self.filter.agent {
            let label = self
                .cards
                .iter()
                .filter_map(|c| c.agent)
                .find(|a| a.as_str() == agent)
                .map_or_else(|| agent.clone(), |a| a.label().to_string());
            parts.push(label);
        }
        if let Some(machine) = &self.filter.machine {
            parts.push(self.machine_label(machine));
        }
        let label = tr!(locale, "Filter: {what}", what = parts.join(" · "));
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .px(px(12.))
                .pb(px(6.))
                .child(Chip::new(label))
                .child(
                    IconButton::new("work-board-clear-filter", IconName::X)
                        .size(glint_ui::IconButtonSize::Small)
                        .tooltip(tr!(locale, "Clear Filter").to_string())
                        .on_click(cx.listener(|this, _, window, cx| this.clear_filter(window, cx))),
                )
                .into_any_element(),
        )
    }

    fn render_card(&self, card: &Card, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let number = card.number;
        let selected = self.selected == Some(number);
        let now = SystemTime::now();
        let widths = self.card_widths.clone();
        let mut surface = card_face(card, CardIds::BOARD, now, locale, &t, cx)
            .relative()
            // How wide the card is drawn: a drag draws it at the same width.
            .child(
                gpui_kit::canvas(
                    move |bounds, _, _| {
                        // The card's line is around it, not in its width.
                        widths.borrow_mut().insert(number, bounds.size.width);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .when_some(card.from, |surface, from| {
                // A run's template: a click shows it in the panel.
                surface.child(
                    from_line(CardIds::BOARD, number, from, locale, &t)
                        .hover(|s| s.text_color(t.text.secondary))
                        .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            cx.emit(WorkEvent::ShowTask(from, false));
                        })),
                )
            });
        surface = if selected {
            selected_row(surface, &t)
        } else {
            surface.hover(|s| s.bg(t.surface.hover))
        };
        let surface = surface
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.click_card(number, event.click_count(), cx);
            }))
            .on_drop(cx.listener(move |this, dragged: &DraggedCard, _, cx| {
                // Dropped on a card: it goes before it.
                if let Some(stage) = this.card(number).map(|c| c.stage) {
                    this.move_card(dragged.number, stage, Slot::Before(number), cx);
                }
            }))
            .drag_over::<DraggedCard>({
                // In place of the card's own ring.
                let ring = gpui_kit::BoxShadow::new(px(0.), px(0.), t.accent.primary)
                    .spread_radius(px(1.));
                move |style, _, _, _| style.shadow(vec![ring.clone()])
            });
        let surface = match &card.read_only {
            // A card that cannot be written does not lift: the pointer says so, the tooltip
            // says why.
            Some(why) => {
                let why: SharedString = why.clone().into();
                surface
                    .cursor_not_allowed()
                    .tip(move |_, _| glint_ui::tooltip(why.clone()))
            }
            None => surface.on_drag(
                DraggedCard {
                    number,
                    card: card.clone(),
                    widths: self.card_widths.clone(),
                },
                |dragged, _, _, cx| cx.new(|_| DraggedCardView(dragged.clone())),
            ),
        };
        // Run On… and Move to…, with another machine set up.
        let place = self
            .snapshot
            .task(number)
            .filter(|_| card.read_only.is_none())
            .and_then(|entry| {
                super::panel::where_row(
                    entry,
                    &self.snapshot.machines,
                    &self.snapshot.roles_config,
                    self.snapshot.stay.get(&number).map(String::as_str),
                    locale,
                )
            })
            .filter(|row| !row.choices.is_empty());
        let current = card.stage;
        if card.read_only.is_some() || card.schedule.is_some() {
            return surface.into_any_element();
        };
        let this = cx.entity().downgrade();
        surface
            .context_menu(move |mut menu, _, cx| {
                let locale = glint_ui::locale(cx);
                for stage in glint_tasks::Stage::ALL {
                    let this = this.clone();
                    menu = menu.item(
                        PopupMenuItem::new(super::stage_name(stage, locale).to_string())
                            .checked(stage == current)
                            .on_click(move |_, _, cx| {
                                this.update(cx, |_, cx| cx.emit(WorkEvent::Move(number, stage)))
                                    .ok();
                            }),
                    );
                }
                let Some(row) = &place else { return menu };
                let started = row.started;
                for (value, text, checked) in &row.choices {
                    let value = value.clone();
                    let this = this.clone();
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
                menu
            })
            .into_any_element()
    }

    fn render_column(&self, column: &Column, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let stage = column.stage;
        let (glyph, color) = stage_glyph(stage, &t);
        let ix = STAGES.iter().position(|s| *s == stage).unwrap_or(0);
        let plus = column.has_plus().then(|| {
            IconButton::new(("work-column-plus", ix), IconName::Plus)
                .size(glint_ui::IconButtonSize::Small)
                .tooltip(tr!(
                    locale,
                    "New Task in {stage}",
                    stage = stage_name(stage, locale)
                ))
                .on_click(
                    cx.listener(move |_, _, _, cx| cx.emit(WorkEvent::NewTaskIn(Some(stage)))),
                )
        });
        let more = (column.more > 0).then(|| {
            Button::new("work-done-more")
                .ghost()
                .small()
                .label(tr!(locale, "{n} more", n = column.more))
                .on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.show_all_done(window, cx)),
                )
        });
        let cards: Vec<AnyElement> = column
            .cards
            .iter()
            .map(|card| self.render_card(card, cx))
            .collect();
        let agent = self.render_column_agent(stage, cx);
        // An open Done folds back into its strip.
        let fold = (stage == Stage::Done).then(|| {
            IconButton::new("work-done-fold", IconName::ChevronRight)
                .size(glint_ui::IconButtonSize::Small)
                .tooltip(tr!(locale, "Fold Done").to_string())
                .on_click(cx.listener(|this, _, _, cx| this.set_done_open(false, cx)))
        });
        div()
            .id(("work-column", ix))
            .debug_selector(move || format!("work-column-{}", stage.as_str()))
            // Narrower and the titles and chips stop being readable: past this the row
            // scrolls sideways instead.
            .flex_1()
            .min_w(px(168.))
            .h_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(6.))
            .overflow_hidden()
            .rounded(t.radius.md)
            .bg(t.surface.canvas)
            // Dropped on the column, past its cards: where a card entering it goes.
            .on_drop(cx.listener(move |this, dragged: &DraggedCard, _, cx| {
                this.move_card(dragged.number, stage, Slot::Default, cx)
            }))
            .drag_over::<DraggedCard>({
                let hover = t.surface.hover;
                move |style, _, _, _| style.bg(hover)
            })
            .child(
                // The name gives way (with an ellipsis) before the agent's mark and "+" do:
                // they always stay inside the column.
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .h(px(28.))
                    .px(px(4.))
                    .min_w_0()
                    .overflow_hidden()
                    .child(div().flex_none().child(icon(glyph, px(14.), color)))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .text_color(t.text.primary)
                            .child(stage_name(stage, locale).to_string()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(t.text.faint)
                            .child(column.count.to_string()),
                    )
                    .child(div().flex_1())
                    .children(agent.map(|a| div().flex_none().child(a)))
                    .children(plus.map(|p| div().flex_none().child(p)))
                    .children(fold.map(|f| div().flex_none().child(f))),
            )
            .child(
                div()
                    .id(("work-column-cards", ix))
                    .flex_1()
                    .min_h_0()
                    // The line around a card is outside of it, and this list cuts what is.
                    .p(px(1.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .children(cards)
                    .children(more),
            )
            .into_any_element()
    }

    /// A column's agent: the mark of the project's agent for its role; a click opens the
    /// agents, as Roles lists them, and picking one writes the setting.
    fn render_column_agent(&self, stage: Stage, cx: &mut Context<Self>) -> Option<AnyElement> {
        use glint_kit::dropdown_menu::DropdownMenu as _;
        let current = self.column_agent(stage)?;
        let locale = glint_ui::locale(cx);
        let config = self.snapshot.roles_config.clone();
        let role = super::column_role(stage)?;
        let mark_agent = Agent::from_name(&current).unwrap_or_else(|| {
            let name = config.name(&current);
            Agent::added(&current, &name)
        });
        let tip = tr!(
            locale,
            "{role}: {agent}",
            role = super::new_task::role_name(role, locale),
            agent = config.name(&current)
        );
        let this = cx.entity().downgrade();
        let ix = STAGES.iter().position(|s| *s == stage).unwrap_or(0);
        Some(
            Button::new(("work-column-agent", ix))
                .ghost()
                .xsmall()
                .debug_selector(move || format!("work-column-agent-{}", stage.as_str()))
                .child(glint_tools::agents::mark(mark_agent, px(14.), cx))
                .says(tip)
                .dropdown_menu_with_anchor(gpui_kit::Anchor::TopRight, move |mut menu, _, _| {
                    for (id, name) in &config.agents {
                        let this = this.clone();
                        let id = id.clone();
                        menu = menu.item(
                            PopupMenuItem::new(name.clone())
                                .checked(id == current)
                                .on_click(move |_, _, cx| {
                                    this.update(cx, |this, cx| {
                                        this.pick_column_agent(stage, id.clone(), cx)
                                    })
                                    .ok();
                                }),
                        );
                    }
                    menu
                })
                .into_any_element(),
        )
    }

    /// Done folded: a narrow strip, "Done · N this week"; a click opens the column.
    fn render_done_strip(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let (glyph, color) = stage_glyph(Stage::Done, &t);
        let count = done_this_week(&self.cards, &self.filter, SystemTime::now());
        let tip: SharedString = tr!(locale, "Open Done").into();
        // Narrow, so four columns keep their room at 1280 px: "Done · N" over "this week",
        // the header line of the column it opens into.
        div()
            .id("work-done-strip")
            .debug_selector(|| "work-done-strip".into())
            .flex_none()
            .w(px(96.))
            .h_full()
            .flex()
            .flex_col()
            .p(px(6.))
            .rounded(t.radius.md)
            .bg(t.surface.canvas)
            .hover(|s| s.bg(t.surface.hover))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(28.))
                    .px(px(4.))
                    .whitespace_nowrap()
                    .text_color(t.text.primary)
                    .child(icon(glyph, px(14.), color))
                    .child(tr!(locale, "Done · {n}", n = count)),
            )
            .child(
                div()
                    .px(px(4.))
                    .whitespace_nowrap()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child(tr!(locale, "this week").to_string()),
            )
            .tip(move |_, _| glint_ui::tooltip(tip.clone()))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_done_open(true, cx)))
            // A card dropped on the strip goes to Done.
            .on_drop(cx.listener(|this, dragged: &DraggedCard, _, cx| {
                this.move_card(dragged.number, Stage::Done, Slot::Default, cx)
            }))
            .drag_over::<DraggedCard>({
                let hover = t.surface.hover;
                move |style, _, _, _| style.bg(hover)
            })
            .into_any_element()
    }

    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.group_by == GroupBy::Turn {
            return self.render_turn_list(cx);
        }
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let now = SystemTime::now();
        let mut rows: Vec<AnyElement> = Vec::new();
        for (stage, cards) in self.groups() {
            let (glyph, color) = stage_glyph(stage, &t);
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(30.))
                    .px(px(8.))
                    .child(icon(glyph, px(14.), color))
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .text_color(t.text.primary)
                            .child(stage_name(stage, locale).to_string()),
                    )
                    .child(
                        div()
                            .text_color(t.text.faint)
                            .child(cards.len().to_string()),
                    )
                    // A row dropped on its group's heading goes where a card entering goes.
                    .id(("work-list-group", stage as usize))
                    .on_drop(cx.listener(move |this, dragged: &DraggedCard, _, cx| {
                        this.move_card(dragged.number, stage, Slot::Default, cx)
                    }))
                    .into_any_element(),
            );
            for card in cards {
                rows.push(self.render_list_row(&card, now, false, cx));
            }
        }
        div()
            .id("work-list")
            .size_full()
            .overflow_y_scroll()
            .px(px(8.))
            .pb(px(8.))
            .children(rows)
            .into_any_element()
    }

    /// The List grouped by whose turn: a heading row of the columns, then each group with
    /// its heading; "Done this week" is folded until opened.
    fn render_turn_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let now = SystemTime::now();
        let heading = |text: &'static str| {
            div()
                .flex_none()
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.faint)
                .child(text)
        };
        let mut rows: Vec<AnyElement> = vec![
            list_cells(
                div()
                    .h(px(26.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .border_b_1()
                    .border_color(t.border.subtle),
                [
                    heading(tr!(locale, "Task", in "column")).into_any_element(),
                    heading(tr!(locale, "Issue")).into_any_element(),
                    heading(tr!(locale, "Title")).into_any_element(),
                    heading(tr!(locale, "Stage")).into_any_element(),
                    heading(tr!(locale, "Whose turn")).into_any_element(),
                    heading(tr!(locale, "Where")).into_any_element(),
                    heading(tr!(locale, "Changes", in "column")).into_any_element(),
                    heading(tr!(locale, "Changed", in "task")).into_any_element(),
                ],
                !self.snapshot.machines.is_empty(),
            )
            .into_any_element(),
        ];
        for (group, cards) in self.turn_groups(now) {
            let color = if group == TurnGroup::Waiting {
                t.status.warning
            } else {
                t.text.primary
            };
            let folds = group == TurnGroup::Done;
            let open = !folds || self.done_group_open;
            let mut head = div()
                .id(("work-list-turn-group", group as usize))
                .debug_selector(move || format!("work-list-turn-group-{}", group as usize))
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(30.))
                .px(px(8.))
                .mt(px(6.))
                .when(folds, |d| {
                    d.child(icon(
                        if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        },
                        px(12.),
                        t.text.faint,
                    ))
                })
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(color)
                        .child(group.label(locale).to_string()),
                )
                .child(
                    div()
                        .text_color(t.text.faint)
                        .child(cards.len().to_string()),
                );
            if folds {
                head = head
                    .hover(|s| s.bg(t.surface.hover))
                    .rounded(t.radius.sm)
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_done_group(cx)),
                    );
            }
            rows.push(head.into_any_element());
            if open {
                for card in cards {
                    rows.push(self.render_list_row(&card, now, true, cx));
                }
            }
        }
        div()
            .id("work-list")
            .size_full()
            .overflow_y_scroll()
            .px(px(8.))
            .pb(px(8.))
            .children(rows)
            .into_any_element()
    }

    fn render_list_row(
        &self,
        card: &Card,
        now: SystemTime,
        by_turn: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let number = card.number;
        let selected = self.selected == Some(number);
        let changes = || {
            div()
                .flex()
                .gap(px(4.))
                .text_size(t.font.ui_size_sm)
                .when_some(card.changes, |d, (a, r)| {
                    d.child(div().text_color(t.git.added).child(format!("+{a}")))
                        .child(div().text_color(t.git.deleted).child(format!("−{r}")))
                })
        };
        let age = || {
            div()
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.faint)
                .children(card.updated.map(|u| super::list_age(u, now, locale)))
        };
        let base = div()
            .id(("work-list-row", number as usize))
            .debug_selector(move || format!("work-list-row-{number}"))
            .h(px(30.))
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(8.))
            .rounded(t.radius.sm)
            .whitespace_nowrap();
        let mut row = if by_turn {
            let (glyph, color) = stage_glyph(card.stage, &t);
            list_cells(
                base,
                [
                    div()
                        .text_color(t.text.faint)
                        .child(glint_tasks::format_number(number))
                        .into_any_element(),
                    div()
                        .flex()
                        .min_w_0()
                        .children(card.issue.as_ref().map(|issue| {
                            super::issue::mark(
                                issue,
                                ("work-list-issue", number as usize),
                                locale,
                                &t,
                            )
                        }))
                        .into_any_element(),
                    div()
                        .truncate()
                        .text_color(t.text.primary)
                        .child(card.title.clone())
                        .into_any_element(),
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_color(t.text.muted)
                        .child(icon(glyph, px(12.), color))
                        .child(
                            div()
                                .truncate()
                                .child(stage_name(card.stage, locale).to_string()),
                        )
                        .into_any_element(),
                    div()
                        .flex()
                        .min_w_0()
                        .debug_selector(move || format!("work-list-turn-{number}"))
                        .child(turn::chip(&card.turn, now, locale, cx))
                        .into_any_element(),
                    // Where: the other machine, empty on this one.
                    div()
                        .truncate()
                        .debug_selector(move || format!("work-list-where-{number}"))
                        .text_color(t.text.muted)
                        .children(card.machine.clone())
                        .into_any_element(),
                    changes().into_any_element(),
                    age().into_any_element(),
                ],
                !self.snapshot.machines.is_empty(),
            )
        } else {
            base.child(
                div()
                    .w(px(36.))
                    .flex_none()
                    .text_color(t.text.faint)
                    .child(glint_tasks::format_number(number)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(t.text.primary)
                    .child(card.title.clone()),
            )
            .child(
                div()
                    .w(px(220.))
                    .flex_none()
                    .flex()
                    .min_w_0()
                    .child(turn::chip(&card.turn, now, locale, cx)),
            )
            .child(changes().w(px(90.)).flex_none())
            .child(age().w(px(40.)).flex_none())
        };
        row = if selected {
            selected_row(row, &t)
        } else {
            row.hover(|s| s.bg(t.surface.hover))
        };
        let row = row
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.click_card(number, event.click_count(), cx);
            }))
            .on_drop(cx.listener(move |this, dragged: &DraggedCard, _, cx| {
                if let Some(stage) = this.card(number).map(|c| c.stage) {
                    this.move_card(dragged.number, stage, Slot::Before(number), cx);
                }
            }))
            .drag_over::<DraggedCard>({
                let hover = t.surface.hover;
                move |style, _, _, _| style.bg(hover)
            });
        match &card.read_only {
            Some(why) => {
                let why: SharedString = why.clone().into();
                row.cursor_not_allowed()
                    .tip(move |_, _| glint_ui::tooltip(why.clone()))
                    .into_any_element()
            }
            None => row
                .on_drag(
                    DraggedCard {
                        number,
                        card: card.clone(),
                        widths: self.card_widths.clone(),
                    },
                    |dragged, _, _, cx| cx.new(|_| DraggedCardView(dragged.clone())),
                )
                .into_any_element(),
        }
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let loose = self.loose_chats();
        let from_chat = Button::new("work-board-from-chat")
            .outline()
            .label(tr!(locale, "Make Task from Chat ({n})", n = loose))
            .disabled(loose == 0)
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(WorkEvent::PickLooseChat)));
        let actions = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        Button::new("work-board-empty-new")
                            .primary()
                            .icon(IconName::Plus)
                            .label(tr!(locale, "New Task").to_string())
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(WorkEvent::NewTaskIn(None))
                            })),
                    )
                    .child(from_chat)
                    .child(
                        Button::new("work-board-from-youtrack")
                            .outline()
                            .label(tr!(locale, "Take from YouTrack…").to_string())
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(WorkEvent::TakeFromYouTrack)
                            })),
                    ),
            )
            .when(loose == 0, |d| {
                d.child(
                    div()
                        .debug_selector(|| "work-board-no-chats".into())
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.faint)
                        .child(tr!(locale, "No chats to make a task from.").to_string()),
                )
            });
        div()
            .debug_selector(|| "work-board-empty".into())
            .size_full()
            .child(
                EmptyState::new(tr!(locale, "No tasks in this project yet").to_string())
                    .icon(IconName::SquareKanban)
                    .description(
                        tr!(
                            locale,
                            "A task is a folder in tasks/ next to the code: its description, decisions, research, spec and pain points. You and the agents both see it."
                        )
                        .to_string(),
                    )
                    .content(actions),
            )
            .into_any_element()
    }
}

/// The List's cells by whose turn: Task, Issue, Title, Stage, Whose turn, Where (only with another
/// machine set up, `where_shown`), Changes, Changed (when `task.md` last changed); the title takes
/// what the others leave.
fn list_cells<E: ParentElement>(row: E, cells: [AnyElement; 8], where_shown: bool) -> E {
    // Task, Issue (`ADM-1234` and its dot), Title (the rest, never under 120 px), Stage, Whose
    // turn, Where, Changes, Changed.
    const WIDTHS: [Option<f32>; 8] = [
        Some(40.),
        Some(76.),
        None,
        Some(104.),
        Some(180.),
        Some(88.),
        Some(64.),
        Some(64.),
    ];
    const WHERE: usize = 5;
    let mut row = row;
    for (ix, (cell, width)) in cells.into_iter().zip(WIDTHS).enumerate() {
        if ix == WHERE && !where_shown {
            continue;
        }
        let wrap = match width {
            // A cell never spills into the next one.
            Some(w) => div()
                .w(px(w))
                .flex_none()
                .min_w_0()
                .overflow_hidden()
                .child(cell),
            None => div().flex_1().min_w(px(120.)).overflow_hidden().child(cell),
        };
        row = row.child(wrap);
    }
    row
}

impl Render for BoardView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let body: AnyElement = if !self.ready {
            div().into_any_element()
        } else if let Some(why) = self.snapshot.problem.clone() {
            let locale = glint_ui::locale(cx);
            div()
                .debug_selector(|| "work-board-problem".into())
                .p(px(12.))
                .flex()
                .gap(px(6.))
                .text_color(t.text.muted)
                .child(icon(IconName::TriangleAlert, px(13.), t.status.warning))
                .child(tr!(locale, "Could not read the tasks: {why}", why = why))
                .into_any_element()
        } else if self.snapshot.tasks.is_empty() {
            self.render_empty(cx)
        } else {
            match self.mode {
                BoardViewMode::Board => {
                    let done_open = self.done_open();
                    let columns: Vec<AnyElement> = self
                        .columns()
                        .iter()
                        .map(|column| {
                            if column.stage == Stage::Done && !done_open {
                                self.render_done_strip(cx)
                            } else {
                                self.render_column(column, cx)
                            }
                        })
                        .collect();
                    div()
                        .id("work-board-columns")
                        .size_full()
                        .flex()
                        .gap(px(8.))
                        .px(px(12.))
                        .pb(px(12.))
                        .overflow_x_scroll()
                        // A vertical scroll that ran past a column's end stays vertical:
                        // only a sideways gesture (or Shift) moves the columns (owner,
                        // 2026-12-17).
                        .restrict_scroll_to_axis()
                        .children(columns)
                        .into_any_element()
                }
                BoardViewMode::List => self.render_list(cx),
            }
        };
        tool_root(&t)
            .id("work-board")
            .bg(t.surface.panel)
            .child(self.render_header(cx))
            .children(self.render_filter_row(cx))
            .children(self.render_chip(cx))
            .child(
                div()
                    .key_context(KEY_CONTEXT)
                    .track_focus(&self.focus_handle)
                    .flex_1()
                    .min_h_0()
                    .on_action(cx.listener(|this, _: &list::SelectPrevious, _, cx| {
                        this.move_selection(0, -1, cx)
                    }))
                    .on_action(cx.listener(|this, _: &list::SelectNext, _, cx| {
                        this.move_selection(0, 1, cx)
                    }))
                    .on_action(cx.listener(|this, _: &list::CollapseSelected, _, cx| {
                        if this.mode == BoardViewMode::Board {
                            this.move_selection(-1, 0, cx)
                        }
                    }))
                    .on_action(cx.listener(|this, _: &list::ExpandSelected, _, cx| {
                        if this.mode == BoardViewMode::Board {
                            this.move_selection(1, 0, cx)
                        }
                    }))
                    .on_action(
                        cx.listener(|this, _: &list::OpenSelected, _, cx| this.open_selected(cx)),
                    )
                    .child(body),
            )
    }
}
