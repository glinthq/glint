//! The Work tool: the project's tasks, each with its documents and chats, then the chats that
//! belong to no task.
//!
//! [`lines`] works out the rows from a [`Snapshot`], the chats and the machine's links, so the
//! order is tested without a window; [`WorkList`] draws them and says what the person asked
//! for as a [`WorkEvent`].

use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::time::SystemTime;

use glint_kit::context_menu::ContextMenuExt as _;
use glint_kit::menu::{PopupMenu, PopupMenuItem};
use glint_kit::tooltip::TooltipTrigger as _;
use glint_l10n::{tr, translate};
use glint_tasks::Stage;
use glint_ui::{IconButton, IconName, ToolRow, icon};
use gpui_kit::base::input::{Escape, InputEvent, InputState};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, InteractiveElement, IntoElement, KeyBinding, MouseButton, MouseDownEvent,
    ParentElement, Render, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled,
    Subscription, UniformListScrollHandle, WeakEntity, Window, div, prelude::FluentBuilder as _,
    px, uniform_list,
};

use super::turn::{Turn, TurnGroup};
use super::{
    ChatLinks, Loading, Snapshot, TaskEntry, WorkEvent, chat_key, stage_glyph, stage_name,
};
use glint_agent_ui::agent::chats_list::{Row, State};
use glint_tools::list;
use glint_tools::ui::{SectionHeader, selected_row, tool_root};

/// Key context of the Work tool.
pub const KEY_CONTEXT: &str = "Work";
/// Where its keys act: not while its filter field has the keyboard.
pub const BINDING_CONTEXT: &str = "Work && !Input";

/// The tool's own keys, the shared list ones: the arrows go from row to row and open or close a
/// task, Enter and Space open a row.
pub fn key_bindings(platform: glint_theme::Platform) -> Vec<KeyBinding> {
    list::key_bindings(BINDING_CONTEXT, platform)
}

/// The list commands of the tool (`list.focusDown`, `list.select`…).
pub fn command_actions() -> Vec<(&'static str, Box<dyn gpui_kit::Action>)> {
    list::command_actions()
}

/// A collapsed group of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    /// The chats that belong to no task.
    Chats,
}

impl Group {
    /// The group's id in the remembered state (`chats`).
    pub fn as_str(self) -> &'static str {
        match self {
            Group::Chats => "chats",
        }
    }

    /// The group of an id, as [`as_str`](Self::as_str) writes it.
    pub fn from_id(id: &str) -> Option<Group> {
        match id {
            "chats" => Some(Group::Chats),
            _ => None,
        }
    }

    fn label(self, locale: glint_l10n::Locale) -> &'static str {
        match self {
            Group::Chats => tr!(locale, "Chats without a task"),
        }
    }
}

/// One row of the list.
// A chat's row is the largest; the list holds a few hundred rows at most, so boxing it
// would buy nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, PartialEq)]
pub enum Line {
    /// A task.
    Task {
        /// Its number.
        number: u32,
        /// Its folder's name (two tasks may share a number).
        name: String,
        /// Its stage.
        stage: Stage,
        /// Its title.
        title: String,
        /// Whose turn it is: the chip at its end.
        turn: Turn,
        /// Its documents and chats are listed under it.
        expanded: bool,
        /// What is wrong with it; a warning glyph lists them in its tooltip.
        problems: Vec<String>,
        /// While its agent works on another machine, that machine's short name ("PC"), before the
        /// turn's time.
        machine: Option<String>,
    },
    /// A document of a task: `research.md`, the spec, another file.
    Document {
        /// The task.
        task: u32,
        /// The file on disk.
        path: PathBuf,
        /// What the row says: the path in the task's folder, or the spec's name.
        name: String,
    },
    /// A chat: one of a task's (`task` is it), or one that belongs to no task.
    Chat {
        /// The chat.
        row: Row,
        /// The task it is listed under.
        task: Option<u32>,
    },
    /// A collapsed group's heading.
    Group {
        /// Which.
        group: Group,
        /// How many tasks it has.
        count: usize,
        /// It is open: its tasks follow.
        open: bool,
    },
    /// The project has tasks, and none waits for the person, works or waits its turn.
    Calm,
    /// "Open the board": the rest of the tasks live there.
    OpenBoard,
    /// The project has no task.
    NoTasks,
    /// The tasks could not be read: why.
    Problem(String),
}

impl Line {
    /// A short text of the row at `now`, for tests and debugging:
    /// `task 066 Work tool [You: merge]`, `doc research.md`, `chat Fix the caret`,
    /// `group Chats without a task 2`, `board`, `empty`.
    pub fn describe_at(&self, now: SystemTime) -> String {
        match self {
            Line::Task {
                number,
                title,
                turn,
                ..
            } => format!(
                "task {} {title} [{}]",
                glint_tasks::format_number(*number),
                turn.text(now, glint_l10n::Locale::En)
            ),
            Line::Document { name, .. } => format!("doc {name}"),
            Line::Chat { row, .. } => format!("chat {}", row.title),
            Line::Group { group, count, .. } => {
                format!("group {} {count}", group.label(glint_l10n::Locale::En))
            }
            Line::Calm => "calm".into(),
            Line::OpenBoard => "board".into(),
            Line::NoTasks => "empty".into(),
            Line::Problem(why) => format!("problem {why}"),
        }
    }

    /// [`describe_at`](Self::describe_at) now.
    pub fn describe(&self) -> String {
        self.describe_at(SystemTime::now())
    }

    /// Whether its rows are listed under it; `None` for one that has none of its own.
    fn is_open(&self) -> Option<bool> {
        match self {
            Line::Task { expanded, .. } => Some(*expanded),
            Line::Group { open, .. } => Some(*open),
            _ => None,
        }
    }

    /// Whether it is listed under a task or a group.
    fn is_under(&self) -> bool {
        matches!(self, Line::Document { .. } | Line::Chat { .. })
    }
}

/// What the list keeps of the person's choices.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListState {
    /// The tasks opened to their documents and chats, by folder name.
    pub expanded: HashSet<String>,
    /// The groups opened (per project, remembered by the host).
    pub open_groups: HashSet<Group>,
    /// `glint.work.looseChats`.
    pub loose_chats: bool,
    /// The filter's words: a task or chat whose title has every one is listed.
    pub filter: String,
}

/// The chats of `task` among `chats`, in the order they were linked, each followed by the open ones
/// it started: they do a part of its work, linked or not.
pub fn chats_of<'a>(task: u32, chats: &'a [Row], links: &ChatLinks) -> Vec<&'a Row> {
    let linked: Vec<&Row> = links
        .chats(task)
        .into_iter()
        .filter_map(|key| chats.iter().find(|row| chat_key(row).as_ref() == Some(key)))
        .collect();
    let mut of_task = Vec::new();
    for row in &linked {
        // A linked one that another of them started comes under that one.
        if !super::started_by_one_of(row, &linked) {
            with_those_it_started(row, task, chats, links, &mut of_task);
        }
    }
    of_task
}

/// Adds `row`, then the chats it started that are not another task's, and theirs.
fn with_those_it_started<'a>(
    row: &'a Row,
    task: u32,
    chats: &'a [Row],
    links: &ChatLinks,
    out: &mut Vec<&'a Row>,
) {
    if out.iter().any(|listed| std::ptr::eq(*listed, row)) {
        return;
    }
    out.push(row);
    let started = chats.iter().filter(|child| {
        super::started_by_one_of(child, &[row])
            && links.task_of_row(child).is_none_or(|of| of == task)
    });
    for child in started {
        with_those_it_started(child, task, chats, links, out);
    }
}

/// `rows` as they are drawn one after another: a chat stands in under the one that started
/// it, or a run under its group's first, only where that one is among them.
fn standing_in(rows: &[&Row], task: Option<u32>) -> Vec<Line> {
    let under = |row: &Row| {
        super::started_by_one_of(row, rows)
            || row.under_first
                && row.run.as_ref().is_some_and(|(group, _)| {
                    rows.iter()
                        .any(|first| first.run.as_ref() == Some(&(group.clone(), 0)))
                })
    };
    rows.iter()
        .map(|row| Line::Chat {
            row: Row {
                under_first: under(row),
                ..(*row).clone()
            },
            task,
        })
        .collect()
}

fn matches_filter(title: &str, filter: &str) -> bool {
    glint_agent::history::title_matches(title, filter)
}

/// The rows of the Work tool, from the top: every task that is not done, newest first, in the order
/// they were made (by number: a task never moves when its turn changes, its chip says whose turn it
/// is). Done lives on the board. Then, with `loose_chats`, the folded group of the chats of no
/// task, and "Open the board". An opened task is followed by its documents and its chats, in the
/// order they were linked.
pub fn lines(
    snapshot: &Snapshot,
    chats: &[Row],
    links: &ChatLinks,
    state: &ListState,
) -> Vec<Line> {
    // Every task that is not done, always (the owner, 2026-12-17: the list showed a task and
    // its chats only while an agent worked on it). Done lives on the board. The owner, the
    // same day: tasks jumped between whose-turn groups as their state changed; they stay in
    // one order now, by when they were made, and only the chip on the row changes.
    let mut tasks: Vec<(&TaskEntry, Turn, Vec<&Row>)> = Vec::new();
    let mut seen = HashSet::new();
    for entry in &snapshot.tasks {
        // A number used twice shows once, as the index's first copy, as on the board.
        if !seen.insert(entry.number()) || !matches_filter(&entry.task.title, &state.filter) {
            continue;
        }
        let of_task = chats_of(entry.number(), chats, links);
        let turn = Turn::of(entry, &of_task, snapshot);
        if turn.group() == TurnGroup::Done {
            continue;
        }
        tasks.push((entry, turn, of_task));
    }
    // Numbers are handed out in order, so the newest task has the highest.
    tasks.sort_by_key(|(entry, _, _)| std::cmp::Reverse(entry.number()));
    let mut out = Vec::new();
    if let Some(why) = &snapshot.problem {
        // A read that failed is said, never shown as an empty project.
        out.push(Line::Problem(why.clone()));
    } else if snapshot.tasks.is_empty() {
        out.push(Line::NoTasks);
    } else if tasks
        .iter()
        .all(|(_, turn, _)| turn.group() == TurnGroup::NotStarted)
    {
        out.push(Line::Calm);
    }
    for (entry, turn, of_task) in tasks {
        let expanded = state.expanded.contains(&entry.task.name);
        let machine = entry
            .machine()
            .filter(|_| matches!(turn, Turn::Agent { .. }))
            .map(|id| short_machine_name(&snapshot.roles_config.machine_name(id)));
        out.push(Line::Task {
            number: entry.number(),
            name: entry.task.name.clone(),
            stage: entry.stage(),
            title: entry.task.title.clone(),
            turn,
            expanded,
            problems: entry.task.problems.clone(),
            machine,
        });
        if expanded {
            out.extend(documents(entry));
            out.extend(standing_in(&of_task, Some(entry.number())));
        }
    }
    if state.loose_chats {
        // One a task's chat started is under that task, though it is not linked itself.
        let of_tasks: Vec<&Row> = snapshot
            .tasks
            .iter()
            .flat_map(|entry| chats_of(entry.number(), chats, links))
            .collect();
        let loose: Vec<&Row> = chats
            .iter()
            .filter(|row| {
                links
                    .task_of_row(row)
                    .is_none_or(|t| snapshot.task(t).is_none())
            })
            .filter(|row| !of_tasks.iter().any(|listed| std::ptr::eq(*listed, *row)))
            .filter(|row| matches_filter(&row.title, &state.filter))
            .collect();
        if !loose.is_empty() {
            let open = state.open_groups.contains(&Group::Chats);
            out.push(Line::Group {
                group: Group::Chats,
                count: loose.len(),
                open,
            });
            if open {
                out.extend(standing_in(&loose, None));
            }
        }
    }
    if snapshot.problem.is_none() {
        out.push(Line::OpenBoard);
    }
    out
}

/// A task's documents: `research.md`, then the spec, then its other files; never `task.md`.
pub fn documents(entry: &TaskEntry) -> Vec<Line> {
    let Some(folder) = &entry.folder else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let research = entry.research();
    if let Some(path) = &research {
        out.push(Line::Document {
            task: entry.number(),
            path: path.clone(),
            name: "research.md".into(),
        });
    }
    let spec = entry.spec();
    if let Some(path) = &spec {
        let name = if path.starts_with(folder) {
            "spec.md".to_string()
        } else {
            path.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        out.push(Line::Document {
            task: entry.number(),
            path: path.clone(),
            name,
        });
    }
    for artifact in &entry.task.artifacts {
        let path = folder.join(&artifact.path);
        if Some(&path) == research.as_ref() || Some(&path) == spec.as_ref() {
            continue;
        }
        out.push(Line::Document {
            task: entry.number(),
            path,
            name: artifact.path.clone(),
        });
    }
    out
}

/// The Work tool's view. See the [module docs](self).
pub struct WorkList {
    focus_handle: FocusHandle,
    snapshot: Snapshot,
    chats: Vec<Row>,
    links: ChatLinks,
    state: ListState,
    loading: Loading,
    lines: Vec<Line>,
    /// Redraws the rows once a minute while an agent's time moves.
    tick: Option<gpui_kit::Task<()>>,
    /// The task shown by the panel (the tab in front): its row is selected.
    current: Option<u32>,
    /// The row the keyboard or the last click is on.
    selected: Option<usize>,
    /// The row whose menu is open (a right click).
    menu_line: Option<usize>,
    filter: Entity<InputState>,
    scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<WorkEvent> for WorkList {}

impl Focusable for WorkList {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl WorkList {
    /// An empty list, reading its first tasks.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| {
            let locale = glint_ui::locale(cx);
            InputState::new(window, cx).placeholder(tr!(locale, "Search tasks…"))
        });
        let subscription = cx.subscribe_in(
            &filter,
            window,
            |this, filter, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    this.state.filter = filter.read(cx).value().to_string();
                    this.rebuild(cx);
                }
            },
        );
        Self {
            focus_handle: cx.focus_handle(),
            snapshot: Snapshot::default(),
            chats: Vec::new(),
            links: ChatLinks::default(),
            state: ListState {
                loose_chats: true,
                ..ListState::default()
            },
            loading: Loading::Quiet,
            lines: Vec::new(),
            tick: None,
            current: None,
            selected: None,
            menu_line: None,
            filter,
            scroll: UniformListScrollHandle::new(),
            _subscriptions: vec![subscription],
        }
    }

    /// Shows a newly read snapshot. The scroll position and the selected task stay.
    pub fn set_snapshot(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        self.snapshot = snapshot;
        self.loading = Loading::Ready;
        self.rebuild(cx);
    }

    /// The chats of the project and the machine's links.
    pub fn set_chats(&mut self, chats: Vec<Row>, links: ChatLinks, cx: &mut Context<Self>) {
        if self.chats != chats || self.links != links {
            self.chats = chats;
            self.links = links;
            self.rebuild(cx);
        }
    }

    /// `glint.work.looseChats`.
    pub fn set_loose_chats(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.state.loose_chats != on {
            self.state.loose_chats = on;
            self.rebuild(cx);
        }
    }

    /// Where the first read stands (the host shows the spinner only after
    /// [`SPINNER_DELAY`](super::SPINNER_DELAY)).
    pub fn set_loading(&mut self, loading: Loading, cx: &mut Context<Self>) {
        if self.loading != loading {
            self.loading = loading;
            cx.notify();
        }
    }

    /// Where the first read stands.
    pub fn loading(&self) -> Loading {
        self.loading
    }

    /// The task of the tab in front: its row is selected.
    pub fn set_current(&mut self, task: Option<u32>, cx: &mut Context<Self>) {
        if self.current != task {
            self.current = task;
            // Another tab in front: the highlight goes to its task's row.
            self.selected = None;
            cx.notify();
        }
    }

    /// The task of the tab in front.
    pub fn current(&self) -> Option<u32> {
        self.current
    }

    /// The groups the person opened, by their ids, for the host to remember.
    pub fn open_groups(&self) -> Vec<&'static str> {
        let mut groups: Vec<Group> = self.state.open_groups.iter().copied().collect();
        groups.sort();
        groups.into_iter().map(Group::as_str).collect()
    }

    /// Opens the groups remembered for the project.
    pub fn restore_groups(&mut self, groups: &[String], cx: &mut Context<Self>) {
        self.state.open_groups = groups.iter().filter_map(|g| Group::from_id(g)).collect();
        self.rebuild(cx);
    }

    /// Opens or closes a group.
    pub fn toggle_group(&mut self, group: Group, cx: &mut Context<Self>) {
        if !self.state.open_groups.remove(&group) {
            self.state.open_groups.insert(group);
        }
        self.rebuild(cx);
        cx.emit(WorkEvent::GroupsChanged);
    }

    /// Opens or closes a task to its documents and chats.
    pub fn toggle_task(&mut self, name: &str, cx: &mut Context<Self>) {
        if !self.state.expanded.remove(name) {
            self.state.expanded.insert(name.to_owned());
        }
        self.rebuild(cx);
    }

    /// The snapshot shown.
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    /// The chats shown.
    pub fn chats(&self) -> &[Row] {
        &self.chats
    }

    /// The links shown.
    pub fn links(&self) -> &ChatLinks {
        &self.links
    }

    /// The rows, as [`Line::describe`] says them (tests).
    pub fn describe(&self) -> Vec<String> {
        self.lines.iter().map(Line::describe).collect()
    }

    /// The rows.
    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// The row of the task of the tab in front, if it is listed.
    pub fn selected_line(&self) -> Option<usize> {
        let current = self.current?;
        self.lines
            .iter()
            .position(|line| matches!(line, Line::Task { number, .. } if *number == current))
    }

    /// The scroll handle (tests read the offset).
    pub fn scroll_handle(&self) -> &UniformListScrollHandle {
        &self.scroll
    }

    /// Does what a click on row `ix` does: a task shows in the panel (its chats are rows under it);
    /// a document opens in the editor; a chat opens as a tab; a group opens or closes.
    pub fn activate(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.activate_with(ix, false, cx);
    }

    /// [`activate`](Self::activate); `focus` gives a task's panel the keyboard (Enter).
    pub fn activate_with(&mut self, ix: usize, focus: bool, cx: &mut Context<Self>) {
        // A click may still name a row that a refresh has just taken away.
        let Some(line) = self.lines.get(ix).cloned() else {
            return;
        };
        self.selected = Some(ix);
        match line {
            Line::Task { number, .. } => {
                self.current = Some(number);
                cx.emit(WorkEvent::Selected(number));
                cx.emit(WorkEvent::ShowTask(number, focus));
            }
            Line::Document { path, .. } => cx.emit(WorkEvent::OpenFile(path)),
            Line::Chat { row, .. } => cx.emit(WorkEvent::OpenChat(row)),
            Line::Group { group, .. } => self.toggle_group(group, cx),
            Line::OpenBoard => cx.emit(WorkEvent::OpenBoard),
            Line::Calm | Line::NoTasks | Line::Problem(_) => {}
        }
        cx.notify();
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let selected_key = self
            .selected
            .and_then(|ix| self.lines.get(ix))
            .map(line_key);
        self.lines = lines(&self.snapshot, &self.chats, &self.links, &self.state);
        self.keep_ticking(cx);
        // The selection follows its row, wherever the refresh put it.
        self.selected =
            selected_key.and_then(|key| self.lines.iter().position(|l| line_key(l) == key));
        self.menu_line = None;
        cx.notify();
    }

    /// Starts the minute's redraw while a row's agent time moves, and stops it after.
    fn keep_ticking(&mut self, cx: &mut Context<Self>) {
        let moves = self
            .lines
            .iter()
            .any(|line| matches!(line, Line::Task { turn, .. } if turn.moves()));
        if !moves {
            self.tick = None;
        } else if self.tick.is_none() {
            self.tick = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(super::turn::TICK).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }));
        }
    }

    /// The one highlighted row: the one picked in the list, else the task of the tab in front.
    fn highlighted(&self) -> Option<usize> {
        self.selected.or_else(|| self.selected_line())
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.step_from(self.highlighted(), delta, cx);
    }

    /// `delta` rows from the line `from`; from none, down goes to the first row and up to the last.
    fn step_from(&mut self, from: Option<usize>, delta: isize, cx: &mut Context<Self>) {
        let notes = self.notes_above();
        let from = from.and_then(|ix| ix.checked_sub(notes));
        if let Some(row) = list::step(from, delta, self.lines.len() - notes) {
            self.pick(row + notes, cx);
        }
    }

    fn pick(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.selected = Some(ix);
        let row = ix.saturating_sub(self.notes_above());
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// → opens the highlighted task or group; from an open one it goes to its first row.
    fn expand_highlighted(&mut self, cx: &mut Context<Self>) {
        let Some(ix) = self.highlighted() else {
            return;
        };
        match self.lines[ix].is_open() {
            Some(false) => self.toggle(ix, cx),
            Some(true) if self.lines.get(ix + 1).is_some_and(Line::is_under) => {
                self.pick(ix + 1, cx)
            }
            _ => {}
        }
    }

    /// ← closes it; from one of its rows it goes to it.
    fn collapse_highlighted(&mut self, cx: &mut Context<Self>) {
        let Some(ix) = self.highlighted() else {
            return;
        };
        let above = self.lines[..ix].iter().rposition(|line| !line.is_under());
        if self.lines[ix].is_open() == Some(true) {
            self.toggle(ix, cx);
        } else if let Some(above) = above.filter(|_| self.lines[ix].is_under()) {
            self.pick(above, cx);
        }
    }

    /// Opens or closes the task or the group of line `ix`.
    fn toggle(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.selected = Some(ix);
        match self.lines[ix].clone() {
            Line::Task { name, .. } => self.toggle_task(&name, cx),
            Line::Group { group, .. } => self.toggle_group(group, cx),
            _ => {}
        }
    }

    /// Enter, with a task's panel to take the keyboard (`focus`), and Space, which leaves it in the
    /// list. A button of the tool that has the keyboard itself is pressed instead.
    fn open_highlighted(&mut self, focus: bool, window: &Window, cx: &mut Context<Self>) {
        if !self.focus_handle.is_focused(window) {
            cx.propagate();
        } else if let Some(ix) = self.highlighted() {
            self.activate_with(ix, focus, cx);
        }
    }

    /// How many of the first lines are a note drawn above the rows, not one of them: a
    /// uniform list gives every row one height, so a note that wraps would be drawn over
    /// the row under it.
    fn notes_above(&self) -> usize {
        usize::from(matches!(
            self.lines.first(),
            Some(Line::Calm | Line::NoTasks | Line::Problem(_))
        ))
    }

    /// Empties the search; `false` when nothing is typed in it.
    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.filter.read(cx).value().is_empty() {
            return false;
        }
        self.filter
            .update(cx, |filter, cx| filter.set_value("", window, cx));
        self.state.filter.clear();
        self.rebuild(cx);
        true
    }

    fn task_entry(&self, number: u32) -> Option<&TaskEntry> {
        self.snapshot.task(number)
    }

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let locale = glint_ui::locale(cx);
        glint_ui::ToolHeader::top("work-header")
            .search(&self.filter)
            .action(
                IconButton::new("work-open-board", IconName::SquareKanban)
                    .icon_selector("work-open-board")
                    .tooltip(tr!(locale, "Open Board").to_string())
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(WorkEvent::OpenBoard))),
            )
            .action(
                IconButton::new("work-new-task", IconName::Plus)
                    .tooltip(tr!(locale, "New Task").to_string())
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(WorkEvent::NewTask))),
            )
            .into_any_element()
    }

    fn render_line(&self, ix: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let Some(line) = self.lines.get(ix).cloned() else {
            return div().into_any_element();
        };
        let selected = self.highlighted() == Some(ix);
        let base = |depth: usize| {
            ToolRow::new(("work-row", ix))
                .debug_selector(move || format!("work-row-{ix}"))
                .indent(depth)
                .selected(selected)
        };
        let row_events = |row: ToolRow, cx: &mut Context<Self>| {
            row.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.activate(ix, cx)))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        this.selected = Some(ix);
                        this.menu_line = Some(ix);
                        cx.notify();
                    }),
                )
        };
        match line {
            Line::Task {
                number,
                name,
                stage,
                title,
                turn,
                expanded,
                problems,
                machine,
            } => {
                let (glyph, color) = stage_glyph(stage, &t);
                let toggle_name = name;
                let group = SharedString::from(format!("work-row-{ix}"));
                // Its mark is its stage. Under the pointer, and while the keyboard is on the row, the
                // chevron that opens it stands there instead, in the same square.
                let on_row = self.selected == Some(ix) && self.focus_handle.is_focused(window);
                let chevron = IconButton::new(
                    ("work-chevron", ix),
                    if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    },
                )
                .size(glint_ui::IconButtonSize::Small)
                .tooltip(if expanded {
                    tr!(locale, "Collapse").to_string()
                } else {
                    tr!(locale, "Expand").to_string()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_task(&toggle_name, cx)
                }));
                let mark = div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size_full()
                    .child(
                        div()
                            .when(on_row, |stage| stage.invisible())
                            .group_hover(group.clone(), |stage| stage.invisible())
                            .child(icon(glyph, px(14.), color)),
                    )
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            // Not `invisible`: what is not in sight takes no click, and a click on
                            // the mark is one on the chevron that is about to stand there.
                            .when(!on_row, |chevron| chevron.opacity(0.))
                            .group_hover(group.clone(), |chevron| chevron.opacity(1.))
                            .child(chevron),
                    );
                let warning = (!problems.is_empty()).then(|| {
                    let tip: SharedString = problems.join("\n").into();
                    div()
                        .id(("work-problems", ix))
                        .debug_selector(move || format!("work-problems-{number}"))
                        .flex_none()
                        .child(icon(IconName::TriangleAlert, px(13.), t.status.warning))
                        .tip(move |_, _| glint_ui::tooltip(tip.clone()))
                });
                let row = base(0)
                    .group(group)
                    .mark(mark)
                    .title(
                        div()
                            .flex_none()
                            .text_color(t.text.faint)
                            .child(glint_tasks::format_number(number)),
                    )
                    .title(
                        div()
                            .flex_1()
                            // A few letters of the name stay beside a long turn.
                            .min_w(px(40.))
                            .truncate()
                            .text_color(t.text.primary)
                            .child(title),
                    )
                    .when_some(warning, |row, warning| row.title(warning))
                    .when_some(machine, |row, machine| {
                        row.title(
                            div()
                                .flex_none()
                                .debug_selector(move || format!("work-machine-{number}"))
                                .text_size(t.font.ui_size_sm)
                                .text_color(t.text.faint)
                                .child(machine),
                        )
                    })
                    .title(
                        div()
                            .flex()
                            .flex_shrink(1.)
                            .min_w_0()
                            .max_w(gpui_kit::relative(0.7))
                            .debug_selector(move || format!("work-turn-{number}"))
                            .child(super::turn::chip(&turn, SystemTime::now(), locale, cx))
                            .into_any_element(),
                    );
                row_events(row, cx).into_any_element()
            }
            Line::Document { name, .. } => {
                let row = base(1)
                    .text_color(t.text.secondary)
                    .mark(icon(IconName::FileText, px(14.), t.text.faint))
                    .title(div().flex_1().min_w_0().truncate().child(name));
                row_events(row, cx).into_any_element()
            }
            Line::Chat { row: chat, task } => {
                // Under its task; and as a chat another started, or a run after the first, stands in
                // Chats.
                let depth = usize::from(task.is_some()) + usize::from(chat.under_first);
                let state = chat.state.and_then(State::label);
                let end: AnyElement = match (chat.state, state) {
                    (Some(State::NeedsYou), Some(label)) => div()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.status.warning)
                        .child(translate(locale, label).to_string())
                        .into_any_element(),
                    (_, Some(label)) => div()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.faint)
                        .child(translate(locale, label).to_string())
                        .into_any_element(),
                    (_, None) => div()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.faint)
                        .children(
                            chat.place
                                .map(|m| super::age::age(m, SystemTime::now(), locale)),
                        )
                        .into_any_element(),
                };
                let title = if chat.untitled {
                    translate(locale, &chat.title).to_string()
                } else {
                    chat.title.clone()
                };
                let row = base(depth)
                    .mark(glint_tools::agents::mark(chat.agent, px(18.), cx))
                    .title(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(t.text.secondary)
                            .child(title),
                    )
                    .end(end);
                row_events(row, cx).into_any_element()
            }
            Line::Group { group, count, open } => div()
                .w_full()
                .rounded(t.radius.sm)
                .when(selected, |row| selected_row(row, &t))
                .child(
                    SectionHeader::new(("work-group", ix), group.label(locale).to_string())
                        .count(count)
                        .collapsed(!open)
                        .on_toggle({
                            let this = cx.entity().downgrade();
                            move |_, _, cx| {
                                if let Some(this) = this.upgrade() {
                                    this.update(cx, |this, cx| this.toggle_group(group, cx));
                                }
                            }
                        }),
                )
                .into_any_element(),
            Line::Calm => div()
                .debug_selector(|| "work-calm".into())
                .w_full()
                .px(px(8.))
                .py(px(6.))
                .text_color(t.text.faint)
                .whitespace_normal()
                .child(tr!(locale, "Nothing waits for you, and no agent works now.").to_string())
                .into_any_element(),
            Line::OpenBoard => base(0)
                .debug_selector(|| "work-open-board-row".into())
                .text_color(t.text.muted)
                .mark(icon(IconName::SquareKanban, px(14.), t.text.faint))
                .title(
                    div()
                        .flex_1()
                        .child(tr!(locale, "Open the board").to_string()),
                )
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(WorkEvent::OpenBoard)))
                .into_any_element(),
            Line::Problem(why) => div()
                .debug_selector(|| "work-problem".into())
                .w_full()
                .px(px(8.))
                .py(px(6.))
                .flex()
                .gap(px(6.))
                .text_color(t.text.muted)
                .whitespace_normal()
                .child(div().flex_none().pt(px(2.)).child(icon(
                    IconName::TriangleAlert,
                    px(13.),
                    t.status.warning,
                )))
                .child(tr!(locale, "Could not read the tasks: {why}", why = why))
                .into_any_element(),
            Line::NoTasks => div()
                .debug_selector(|| "work-empty".into())
                .w_full()
                .px(px(8.))
                .py(px(6.))
                .text_color(t.text.faint)
                .whitespace_normal()
                .child(
                    tr!(
                        locale,
                        "No tasks in this project yet. Chats that belong to no task stay here."
                    )
                    .to_string(),
                )
                .into_any_element(),
        }
    }
}

/// What a row is, kept across refreshes: the selection follows it.
fn line_key(line: &Line) -> String {
    match line {
        Line::Task { name, .. } => format!("task:{name}"),
        Line::Document { path, .. } => format!("doc:{}", path.display()),
        Line::Chat { row, task } => format!(
            "chat:{:?}:{}:{}",
            task,
            row.agent.as_str(),
            row.session.clone().unwrap_or_else(|| row.title.clone())
        ),
        Line::Group { group, .. } => format!("group:{}", group.as_str()),
        Line::Calm => "calm".into(),
        Line::OpenBoard => "board".into(),
        Line::NoTasks => "empty".into(),
        Line::Problem(_) => "problem".into(),
    }
}

/// The menu of the row a right click was on.
fn row_menu(
    menu: PopupMenu,
    this: WeakEntity<WorkList>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(list) = this.upgrade() else {
        return menu;
    };
    let locale = glint_ui::locale(cx);
    let (line, entry, chats) = {
        let list = list.read(cx);
        let Some(line) = list.menu_line.and_then(|ix| list.lines.get(ix)).cloned() else {
            return menu;
        };
        let entry = match &line {
            Line::Task { number, .. } | Line::Document { task: number, .. } => {
                list.task_entry(*number).cloned()
            }
            Line::Chat {
                task: Some(number), ..
            } => list.task_entry(*number).cloned(),
            _ => None,
        };
        (line, entry, ())
    };
    let () = chats;
    let emit = |event: WorkEvent| {
        let list = list.downgrade();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            if let Some(list) = list.upgrade() {
                list.update(cx, |_, cx| cx.emit(event.clone()));
            }
        }
    };
    match line {
        Line::Task { number, .. } => {
            let Some(entry) = entry else { return menu };
            let read_only = entry.read_only_reason_in(locale);
            let mut menu = menu.item(
                PopupMenuItem::new(tr!(locale, "Open task.md"))
                    .disabled(!entry.writable())
                    .on_click(emit(WorkEvent::OpenTaskFile(number))),
            );
            menu = menu.separator();
            {
                let current = entry.stage();
                let read_only = read_only.is_some();
                let list = list.downgrade();
                menu = menu.submenu(tr!(locale, "Move to"), window, cx, move |mut sub, _, cx| {
                    let locale = glint_ui::locale(cx);
                    for stage in super::STAGES {
                        let list = list.clone();
                        sub = sub.item(
                            PopupMenuItem::new(stage_name(stage, locale).to_string())
                                .checked(current == stage)
                                .disabled(read_only)
                                .on_click(move |_, _, cx| {
                                    if let Some(list) = list.upgrade() {
                                        list.update(cx, |_, cx| {
                                            cx.emit(WorkEvent::Move(number, stage))
                                        });
                                    }
                                }),
                        );
                    }
                    sub
                });
            }
            let autostart = entry.task.file.fields.autostart;
            menu = menu.separator().item(
                PopupMenuItem::new(tr!(locale, "Autostart"))
                    .checked(autostart)
                    .disabled(read_only.is_some())
                    .on_click(emit(WorkEvent::SetAutostart(number, !autostart))),
            );
            menu = menu.item(
                PopupMenuItem::new(tr!(locale, "Link Chat…"))
                    .on_click(emit(WorkEvent::PickChat(number))),
            );
            menu.separator()
                .item(
                    PopupMenuItem::new(tr!(locale, "Reveal in Files"))
                        .disabled(entry.folder.is_none())
                        .on_click(emit(WorkEvent::Reveal(
                            entry.folder.clone().unwrap_or_default(),
                        ))),
                )
                .item(
                    PopupMenuItem::new(tr!(locale, "Copy Path"))
                        .disabled(entry.folder.is_none())
                        .on_click(emit(WorkEvent::CopyPath(entry.folder.unwrap_or_default()))),
                )
        }
        Line::Document { path, .. } => menu
            .item(
                PopupMenuItem::new(tr!(locale, "Open"))
                    .on_click(emit(WorkEvent::OpenFile(path.clone()))),
            )
            .item(
                PopupMenuItem::new(tr!(locale, "Reveal in Files"))
                    .on_click(emit(WorkEvent::Reveal(path.clone()))),
            )
            .item(
                PopupMenuItem::new(tr!(locale, "Copy Path"))
                    .on_click(emit(WorkEvent::CopyPath(path))),
            ),
        Line::Chat { row, task } => {
            let key = chat_key(&row);
            let mut menu = menu.item(
                PopupMenuItem::new(tr!(locale, "Open"))
                    .on_click(emit(WorkEvent::OpenChat(row.clone()))),
            );
            menu = menu.item(
                PopupMenuItem::new(tr!(locale, "Link to Task…"))
                    .disabled(key.is_none())
                    .on_click(emit(WorkEvent::PickTask(row.clone()))),
            );
            // One listed under the chat that started it has no link of its own to take off.
            let is_linked = list.read(cx).links.task_of_row(&row).is_some();
            match (task.filter(|_| is_linked || !row.under_first), key) {
                (Some(_), Some(key)) => menu.item(
                    PopupMenuItem::new(tr!(locale, "Unlink from Task"))
                        .on_click(emit(WorkEvent::Unlink(key))),
                ),
                (None, key) => menu.item(
                    PopupMenuItem::new(tr!(locale, "Make Task from Chat"))
                        .disabled(key.is_none())
                        .on_click(emit(WorkEvent::MakeTask(row))),
                ),
                (Some(_), None) => menu,
            }
        }
        Line::Group { .. } | Line::Calm | Line::OpenBoard | Line::NoTasks | Line::Problem(_) => {
            menu
        }
    }
}

impl Render for WorkList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let root = tool_root(&t)
            .id("work-tool")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            // In the search, Esc empties it first: then it goes on to the shell.
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                if this.clear_search(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(self.render_header(cx));
        let body: AnyElement = match self.loading {
            // The first read: nothing for a moment, then a spinner.
            Loading::Quiet => div().into_any_element(),
            Loading::Spinner => div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(14.))
                .py(px(8.))
                .text_color(t.text.faint)
                .child(glint_ui::spinner(px(14.), t.text.faint, cx))
                .child(tr!(locale, "Reading tasks…").to_string())
                .debug_selector(|| "work-reading".into())
                .into_any_element(),
            Loading::Ready => {
                let notes = self.notes_above();
                let count = self.lines.len() - notes;
                let rows = uniform_list(
                    "work-rows",
                    count,
                    cx.processor(move |this, range: Range<usize>, window, cx| {
                        range
                            .map(|ix| {
                                div().w_full().px(px(6.)).child(this.render_line(
                                    ix + notes,
                                    window,
                                    cx,
                                ))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.scroll)
                .pb(px(8.))
                .flex_1()
                .min_h_0()
                .w_full();
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .children((0..notes).map(|ix| {
                        div()
                            .w_full()
                            .flex_none()
                            .px(px(6.))
                            .child(self.render_line(ix, window, cx))
                    }))
                    .child(rows)
                    .into_any_element()
            }
        };
        root.on_action(cx.listener(|this, _: &list::SelectNext, _, cx| this.move_selection(1, cx)))
            .on_action(
                cx.listener(|this, _: &list::SelectPrevious, _, cx| this.move_selection(-1, cx)),
            )
            .on_action(cx.listener(|this, _: &list::SelectPageDown, _, cx| {
                this.move_selection(list::PAGE, cx)
            }))
            .on_action(cx.listener(|this, _: &list::SelectPageUp, _, cx| {
                this.move_selection(-list::PAGE, cx)
            }))
            .on_action(
                cx.listener(|this, _: &list::SelectFirst, _, cx| this.step_from(None, 1, cx)),
            )
            .on_action(
                cx.listener(|this, _: &list::SelectLast, _, cx| this.step_from(None, -1, cx)),
            )
            .on_action(
                cx.listener(|this, _: &list::ExpandSelected, _, cx| this.expand_highlighted(cx)),
            )
            .on_action(
                cx.listener(|this, _: &list::CollapseSelected, _, cx| {
                    this.collapse_highlighted(cx)
                }),
            )
            .on_action(cx.listener(|this, _: &list::OpenSelected, window, cx| {
                this.open_highlighted(true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &list::PreviewSelected, window, cx| {
                this.open_highlighted(false, window, cx)
            }))
            .child(div().flex_1().min_h_0().child(body).context_menu({
                let this = cx.entity().downgrade();
                move |menu, window, cx| row_menu(menu, this.clone(), window, cx)
            }))
    }
}

/// A machine's name for a row. The whole name: a part of it ("PC" of "Home PC") would say the same
/// for "Home PC" and "Office PC".
pub fn short_machine_name(name: &str) -> String {
    name.trim().to_owned()
}
