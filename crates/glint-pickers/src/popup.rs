//! The CommandPopup: one ⌘K popup (glint-ui [`Picker`]) with five modes.
//!
//! - **All** — the tab it opens on: one query finds files, symbols of the active
//!   file, tools, actions and text at once, a short group of each (JetBrains'
//!   Search Everywhere); a group with more rows ends in a row that opens its own tab.
//!   Go to's prefixes work here as in Go to.
//! - **Go to** — files from the background [`ProjectIndex`] (fuzzy, recent files
//!   boosted, ranked on a background thread), recent and open files for an empty
//!   query, symbols of the active file; prefixes `:` line (`42` or `42:9`), `@`
//!   symbols in the active file (glint-syntax outline), `#` symbols of every open
//!   file, `>` switches to Actions.
//! - **Actions** — the command registry with key hints from the live keymap; ↵ runs
//!   the command's action (dimmed rows have no action yet).
//! - **Tools** — open tool instances (ACTIVE) and every registered tool (NEW).
//! - **Search** — streaming project text search (glint-project) with `Aa` / `W` /
//!   `.*` toggles and a syntax-highlighted preview.
//!
//! Confirming dismisses the popup first and then hands a [`PopupOutcome`] to the
//! workspace, so focus is back where it was before an action runs.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glint_l10n::{Locale, en, tr, trn};
use glint_platform::num::saturate;
use glint_project::{
    FileMatches, FuzzyMatch, ProjectIndex, ProjectOptions, RecentFiles, SearchEvent, SearchQuery,
    SearchSummary, fuzzy_match_paths,
};
use glint_ui::picker::{
    CodeLine, CodePreview, KeyHint, Picker, PickerDelegate, PickerRow, ToggleChip,
};
use glint_ui::{FileIcon, HighlightedLabel, IconName, Kbd, KindBadge, MatchStyle, icon};
use gpui_kit::{
    AnyElement, AppContext as _, Context, DismissEvent, EntityId, IntoElement, ParentElement,
    SharedString, Styled, Task, WeakEntity, Window, div, px,
};

use glint_base::highlight::TextDoc;
use glint_base::item::OutlineEntry;
use glint_base::tools::{Dock, ToolId};

/// Popup modes, in tab order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PopupMode {
    /// Everything at once: a short group from each of the other tabs.
    All,
    /// Files, symbols, lines.
    GoTo,
    /// Commands.
    Actions,
    /// Tools.
    Tools,
    /// Text search.
    Search,
}

impl PopupMode {
    /// All modes in tab order.
    pub const ALL: [PopupMode; 5] = [
        PopupMode::All,
        PopupMode::GoTo,
        PopupMode::Actions,
        PopupMode::Tools,
        PopupMode::Search,
    ];

    /// Tab label, in `locale`.
    pub fn label(self, locale: Locale) -> &'static str {
        match self {
            PopupMode::All => tr!(locale, "All", in "tab"),
            PopupMode::GoTo => tr!(locale, "Go to"),
            PopupMode::Actions => tr!(locale, "Actions"),
            PopupMode::Tools => tr!(locale, "Tools"),
            PopupMode::Search => tr!(locale, "Search"),
        }
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|m| *m == self).unwrap_or(0)
    }

    /// The tab's name in a row that points at it.
    fn title(self, locale: Locale) -> &'static str {
        self.label(locale)
    }

    /// "No files match 'text'": what the tab says when the text matches none of its
    /// rows (Search says it in its own words).
    fn none_match(self, query: &str, locale: Locale) -> String {
        match self {
            PopupMode::All => tr!(locale, "Nothing matches '{query}'", query = query),
            PopupMode::GoTo => tr!(locale, "No files match '{query}'", query = query),
            PopupMode::Actions => tr!(locale, "No actions match '{query}'", query = query),
            PopupMode::Tools => tr!(locale, "No tools match '{query}'", query = query),
            PopupMode::Search => tr!(locale, "No matches for '{query}'", query = query),
        }
    }

    /// Its icon.
    fn icon(self) -> IconName {
        match self {
            PopupMode::All => IconName::Search,
            PopupMode::GoTo => IconName::File,
            PopupMode::Actions => IconName::Command,
            PopupMode::Tools => IconName::LayoutGrid,
            PopupMode::Search => IconName::TextSearch,
        }
    }
}

/// What the query matches in the tabs other than the one shown.
#[derive(Clone, Debug, Default)]
struct Elsewhere {
    /// The query they were counted for (`None`: nothing is counted).
    query: Option<String>,
    /// Each other tab with what it matches.
    counts: Vec<(PopupMode, usize)>,
    /// Which count this is: a file count that comes back late for an older
    /// query is dropped.
    generation: u64,
}

/// Whether two rows are the same row (the selection survives a recompose).
fn same_row(a: &Row, b: &Row) -> bool {
    match (a, b) {
        (Row::Elsewhere { mode: x, .. }, Row::Elsewhere { mode: y, .. }) => x == y,
        (Row::SearchFor(x), Row::SearchFor(y)) => x == y,
        (Row::Command { ix: x, .. }, Row::Command { ix: y, .. }) => x == y,
        (Row::File { rel: x, .. }, Row::File { rel: y, .. }) => x == y,
        (Row::Tool { title: x, .. }, Row::Tool { title: y, .. }) => x == y,
        (Row::Terminal { title: x, .. }, Row::Terminal { title: y, .. }) => x == y,
        _ => false,
    }
}

/// What the Go to input asks for (from its prefix).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GoToQuery {
    /// Files (and symbols of the active file).
    Files(String),
    /// `name:line[:column]` or `name(line,column)`, as compilers print it: files
    /// matching `name`, opened at that (1-based) position.
    FileAt {
        /// The file part.
        name: String,
        /// 1-based line.
        line: u32,
        /// 1-based column.
        column: Option<u32>,
    },
    /// `:line[:column]` (1-based; negative lines count from the end, `-1` is the
    /// last line; `None` when not parsable yet).
    Line(Option<(i64, Option<u32>)>),
    /// `?`: the list of prefixes.
    Help,
    /// `@name`: symbols in the active file.
    FileSymbols(String),
    /// `#name`: symbols of every open file.
    WorkspaceSymbols(String),
    /// `>name`: switch to Actions.
    Actions(String),
}

/// Splits a trailing `:line[:column]` or `(line[,column])` off a file query.
fn split_position(query: &str) -> Option<(&str, u32, Option<u32>)> {
    let number = |s: &str| s.trim().parse::<u32>().ok().filter(|n| *n > 0);
    if let Some(open) = query
        .strip_suffix(')')
        .and_then(|q| q.rfind('(').map(|i| (q, i)))
    {
        let (q, i) = open;
        let inner = &q[i + 1..];
        let mut parts = inner.splitn(2, ',');
        let line = number(parts.next()?)?;
        let column = match parts.next() {
            Some(c) => Some(number(c)?),
            None => None,
        };
        let name = q[..i].trim_end();
        return (!name.is_empty()).then_some((name, line, column));
    }
    let (head, last) = query.rsplit_once(':')?;
    let last = number(last)?;
    match head.rsplit_once(':') {
        Some((name, line)) if number(line).is_some() && !name.is_empty() => {
            Some((name, number(line)?, Some(last)))
        }
        _ => (!head.is_empty()).then_some((head, last, None)),
    }
}

/// Parses the Go to input.
pub fn parse_goto(query: &str) -> GoToQuery {
    let trimmed = query.trim_start();
    if let Some(rest) = trimmed.strip_prefix(':') {
        let mut parts = rest.trim().splitn(2, ':');
        let line = parts.next().and_then(|l| l.trim().parse::<i64>().ok());
        let column = parts.next().and_then(|c| c.trim().parse::<u32>().ok());
        return GoToQuery::Line(line.map(|l| (if l < 0 { l } else { l.max(1) }, column)));
    }
    if trimmed == "?" {
        return GoToQuery::Help;
    }
    if let Some(rest) = trimmed.strip_prefix('@') {
        return GoToQuery::FileSymbols(rest.trim().to_string());
    }
    if let Some(rest) = trimmed.strip_prefix('#') {
        return GoToQuery::WorkspaceSymbols(rest.trim().to_string());
    }
    if let Some(rest) = trimmed.strip_prefix('>') {
        return GoToQuery::Actions(rest.to_string());
    }
    let query = query.trim();
    if let Some((name, line, column)) = split_position(query) {
        return GoToQuery::FileAt {
            name: name.to_string(),
            line,
            column,
        };
    }
    GoToQuery::Files(query.to_string())
}

/// The line a `:` query names in a file of `line_count` lines: negative lines
/// count from the end; the result is 1-based and at least 1.
pub fn resolve_line(line: i64, line_count: Option<u32>) -> u32 {
    if line < 0 {
        let count = i64::from(line_count.unwrap_or(1));
        saturate((count + line + 1).max(1))
    } else {
        saturate(line.max(1))
    }
}

/// The `?` list: every prefix, what it does and the key that opens it directly.
const PREFIXES: &[(&str, &str, Option<&str>)] = &[
    (">", en!("Actions"), Some("workbench.action.showCommands")),
    (
        "#",
        en!("Symbols in open files"),
        Some("workbench.action.showAllSymbols"),
    ),
    (
        "@",
        en!("Symbols in the current file"),
        Some("workbench.action.gotoSymbol"),
    ),
    (
        ":",
        en!("Go to line (:42, :42:9, :-1 for the last line)"),
        Some("workbench.action.gotoLine"),
    ),
    ("?", en!("This help"), None),
];

/// A command for the Actions mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandEntry {
    /// Command id.
    pub id: SharedString,
    /// `"View: Toggle Terminal"`, in the interface's language:
    /// «Вид: Переключить терминал».
    pub label: SharedString,
    /// The English label when `label` is a translation of it: shown beside it, and found by English
    /// words as VS Code finds a command with a language pack. `None` in English, or when the two
    /// are the same.
    pub alias: Option<SharedString>,
    /// Primary key in GPUI syntax.
    pub key: Option<SharedString>,
    /// Has an action.
    pub available: bool,
}

/// An open tool instance for the Tools mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolInstance {
    /// The tool.
    pub tool: ToolId,
    /// The tab's item (`None`: a default tool of a panel that was never shown; it is
    /// created, with its siblings in order, when focused).
    pub item: Option<EntityId>,
    /// Tab title.
    pub title: SharedString,
    /// `"left"`, `"bottom"`, `"right"`, `"editor"`.
    pub location: SharedString,
}

/// A symbol of an open file.
#[derive(Clone, Debug)]
pub struct FileSymbol {
    /// The symbol.
    pub entry: OutlineEntry,
    /// Root-relative file path.
    pub file: SharedString,
    /// Absolute path.
    pub path: PathBuf,
}

/// Everything the popup needs, captured when it opens.
#[derive(Clone, Default)]
pub struct PopupSources {
    /// The platform whose spelling of keys the popup uses (`None`: this build's).
    pub platform: Option<glint_theme::Platform>,
    /// The language the popup speaks.
    pub locale: Locale,
    /// What does a picked row, in the window that opened the popup.
    pub host: Option<OutcomeHandler>,
    /// Finds [`Self::workspace_symbols`], when a query first asks for them.
    pub find_symbols: Option<FindSymbols>,
    /// Project root.
    pub root: Option<PathBuf>,
    /// File index.
    pub index: Option<ProjectIndex>,
    /// Filtering options (search).
    pub options: Option<ProjectOptions>,
    /// Recency boost.
    pub recent: Option<RecentFiles>,
    /// Recent files (root-relative), most recent first.
    pub recent_files: Vec<String>,
    /// Open files (root-relative).
    pub open_files: Vec<String>,
    /// Outline of the active item.
    pub active_outline: Vec<OutlineEntry>,
    /// Line count of the active file (`:-1`, line labels).
    pub active_line_count: Option<u32>,
    /// Key labels of the commands the `?` help lists (command id → key).
    pub prefix_keys: Vec<(SharedString, SharedString)>,
    /// Title of the active item.
    pub active_title: Option<SharedString>,
    /// Symbols of open files.
    pub workspace_symbols: Option<Vec<FileSymbol>>,
    /// Commands.
    pub commands: Vec<CommandEntry>,
    /// Recently run command ids, most recent first.
    pub recent_commands: Vec<SharedString>,
    /// Registered tools.
    pub tools: Vec<(ToolId, SharedString, IconName, Dock)>,
    /// Open tool instances.
    pub tool_instances: Vec<ToolInstance>,
    /// The shells a new terminal can run: `(name, program, is the default)`.
    pub terminal_profiles: Vec<(SharedString, SharedString, bool)>,
    /// Recent search queries.
    pub recent_searches: Vec<String>,
    /// Recent workspaces `(name, root)`, listed by Go to when no folder is open.
    pub recent_workspaces: Vec<(SharedString, PathBuf)>,
    /// The one mode the popup shows, without the tabs of the others (the Agents window's
    /// palette is its Actions alone: it has no files of its own to go to or search).
    pub only: Option<PopupMode>,
}

/// Does what a picked row says (see [`PopupSources::host`]). A row picked in Search comes with
/// the query, to be remembered.
pub type OutcomeHandler =
    std::rc::Rc<dyn Fn(PopupOutcome, Option<String>, &mut Window, &mut gpui_kit::App)>;

/// Finds the symbols of the open files (see [`PopupSources::find_symbols`]).
pub type FindSymbols = std::rc::Rc<dyn Fn(&gpui_kit::App) -> Vec<FileSymbol>>;

/// What confirming a row does.
#[derive(Clone, Debug, PartialEq)]
pub enum PopupOutcome {
    /// Open a file (optionally at a 0-based position, in a split).
    OpenFile {
        /// Absolute path.
        path: PathBuf,
        /// 0-based line/column.
        position: Option<(u32, u32)>,
        /// ⌘↵: open in a split to the right.
        split: bool,
    },
    /// Reveal a 0-based line/column in the active item.
    GoToLine(u32, u32),
    /// Run a command id.
    RunCommand(SharedString),
    /// Open a new instance of a tool.
    NewTool(ToolId),
    /// Open a new terminal running this profile's shell.
    NewTerminal(SharedString),
    /// Make this profile the one new terminals start with.
    DefaultTerminal(SharedString),
    /// Focus an existing tab.
    FocusItem(EntityId),
    /// Focus a tool of a panel that was not shown yet (creating its tools).
    FocusTool(ToolId),
    /// Open a folder as the workspace.
    OpenWorkspace(PathBuf),
}

#[derive(Clone, Debug)]
enum Row {
    Heading(SharedString),
    File {
        rel: Arc<str>,
        ranges: Vec<Range<usize>>,
        /// "Open" for a file open in a tab, in the popup's language.
        tag: Option<&'static str>,
    },
    /// A 1-based line, and whether the requested one was past the end.
    Line(u32, Option<u32>, bool),
    NoLine(SharedString),
    Prefix {
        prefix: &'static str,
        label: &'static str,
        key: Option<SharedString>,
    },
    Symbol {
        entry: OutlineEntry,
        ranges: Vec<Range<usize>>,
        file: Option<(SharedString, PathBuf)>,
    },
    Command {
        ix: usize,
        /// Matched in the label.
        ranges: Vec<Range<usize>>,
        /// Matched in the English alias.
        alias_ranges: Vec<Range<usize>>,
    },
    Tool {
        tool: ToolId,
        title: SharedString,
        detail: SharedString,
        ranges: Vec<Range<usize>>,
        /// `Some(item)`: listed under ACTIVE (`Some(None)` not created yet).
        existing: Option<Option<EntityId>>,
    },
    /// A terminal profile: a new terminal with its shell, or (`set_default`)
    /// that shell as the default.
    Terminal {
        profile: SharedString,
        title: SharedString,
        detail: SharedString,
        ranges: Vec<Range<usize>>,
        is_default: bool,
        set_default: bool,
    },
    Hit {
        file: usize,
        line: usize,
    },
    SearchFor(SharedString),
    /// The query matches `count` rows of another tab: ↵ goes there with it.
    Elsewhere {
        mode: PopupMode,
        count: usize,
    },
    RecentSearch(SharedString),
    Workspace {
        name: SharedString,
        path: PathBuf,
        ranges: Vec<Range<usize>>,
    },
}

/// Text-search toggles and results.
#[derive(Default)]
struct SearchState {
    case_sensitive: bool,
    whole_word: bool,
    regex: bool,
    /// What was found; until the first find of a new query, what the one before it found.
    files: Vec<FileMatches>,
    /// The query has found nothing yet, and is not done: `files` are the last one's.
    awaiting: bool,
    /// It has found nothing for [`HOLD_HITS`]: the last query's rows are gone.
    late: bool,
    summary: Option<SearchSummary>,
    error: Option<String>,
    started: Option<Instant>,
    pattern: String,
}

/// The All tab's rows, kept apart because they arrive at different times: files
/// from the background index, text from the streaming search.
#[derive(Default)]
struct AllParts {
    /// The query they are for (prefix-free and trimmed).
    query: String,
    /// The Files group (or the recent workspaces when no folder is open).
    files: Vec<Row>,
    /// Symbols, tools and actions: found at once.
    rest: Vec<Row>,
}

/// The CommandPopup delegate.
pub struct CommandPopup {
    sources: PopupSources,
    mode: PopupMode,
    /// What is shown: the tab's own rows, then what the other tabs found.
    rows: Vec<Row>,
    /// The tab's own rows.
    base: Vec<Row>,
    /// What the query finds in the other tabs (see [`Elsewhere`]).
    elsewhere: Elsewhere,
    selected: usize,
    search: SearchState,
    previews: HashMap<PathBuf, Option<Arc<TextDoc>>>,
    preview_task: Option<Task<()>>,
    /// The file `preview_task` reads.
    preview_loading: Option<PathBuf>,
    /// The last preview that was ready: it stays while the next file is read.
    preview_shown: Option<Preview>,
    /// The files of the query are being looked for: the rows are still the last query's.
    awaiting_files: bool,
    /// The position a `file:line` query opens files at (0-based).
    open_at: Option<(u32, u32)>,
    /// The All tab's groups (see [`AllParts`]).
    all: AllParts,
}

/// How long the finds of the last query stay while the new one finds nothing: longer, they would
/// pass for its own.
const HOLD_HITS: Duration = Duration::from_millis(300);

/// A place in a file, as the box under the list shows it.
#[derive(Clone)]
struct Preview {
    doc: Arc<TextDoc>,
    /// The 0-based line.
    line: usize,
    /// What the text search found in that line.
    hit: Vec<Range<usize>>,
    /// The line is what the row is about, not just where the file begins.
    current: bool,
}

/// Rows shown at most per group.
const MAX_FILES: usize = 200;

impl CommandPopup {
    /// The commands listed in Actions mode (labels and key hints).
    pub fn commands(&self) -> &[CommandEntry] {
        &self.sources.commands
    }

    /// A popup over `sources`, opening in `mode`.
    pub fn new(sources: PopupSources, mode: PopupMode) -> Self {
        Self {
            sources,
            mode,
            rows: Vec::new(),
            base: Vec::new(),
            elsewhere: Elsewhere::default(),
            selected: 0,
            search: SearchState::default(),
            previews: HashMap::new(),
            preview_task: None,
            preview_loading: None,
            preview_shown: None,
            awaiting_files: false,
            open_at: None,
            all: AllParts::default(),
        }
    }

    /// The language the popup speaks.
    pub fn locale(&self) -> Locale {
        self.sources.locale
    }

    /// Takes `sources` captured afresh (the interface language changed while the popup was open);
    /// the caller sets the query again to redraw.
    pub fn replace_sources(&mut self, sources: PopupSources) {
        self.sources = sources;
    }

    /// The active mode.
    pub fn mode(&self) -> PopupMode {
        self.mode
    }

    /// Number of result rows (headings included).
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// Labels of the rows (headings in upper case), for tests.
    pub fn row_labels(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|row| match row {
                Row::Heading(h) => h.to_uppercase(),
                Row::File { rel, .. } => rel.to_string(),
                Row::Line(l, c, _) => {
                    format!(":{l}{}", c.map(|c| format!(":{c}")).unwrap_or_default())
                }
                Row::NoLine(t) => t.to_string(),
                Row::Prefix { prefix, .. } => format!("prefix:{prefix}"),
                Row::Symbol { entry, .. } => entry.name.to_string(),
                Row::Command { ix, .. } => self.sources.commands[*ix].label.to_string(),
                Row::Tool { title, .. } => title.to_string(),
                Row::Terminal { title, .. } => title.to_string(),
                Row::Hit { file, line } => self.search.files[*file].lines[*line]
                    .text
                    .trim()
                    .to_string(),
                Row::SearchFor(q) => format!("search:{q}"),
                Row::Elsewhere { mode, count } => {
                    format!("in {}: {count}", mode.title(self.sources.locale))
                }
                Row::RecentSearch(q) => q.to_string(),
                Row::Workspace { name, .. } => format!("workspace:{name}"),
            })
            .collect()
    }

    fn root(&self) -> Option<&Path> {
        self.sources.root.as_deref()
    }

    fn abs(&self, rel: &str) -> PathBuf {
        match self.root() {
            Some(root) => root.join(rel),
            None => PathBuf::from(rel),
        }
    }

    fn rel_display(&self, path: &Path) -> String {
        glint_base::item::display_path(path, self.root())
    }

    fn first_selectable(&self) -> usize {
        self.rows
            .iter()
            .position(|r| !matches!(r, Row::Heading(_) | Row::NoLine(_)))
            .or_else(|| self.rows.iter().position(|r| !matches!(r, Row::Heading(_))))
            .unwrap_or(0)
    }

    /// Whether any row can be opened (the hint bar only offers ↵ then).
    fn has_actionable_rows(&self) -> bool {
        self.rows
            .iter()
            .any(|r| !matches!(r, Row::Heading(_) | Row::NoLine(_)))
    }

    fn set_rows(&mut self, rows: Vec<Row>) {
        self.base = rows;
        self.rows = self.composed();
        self.selected = self.first_selectable();
    }

    /// The tab's own rows, then — when the query is one every tab can take —
    /// what it matches in the other tabs, each a row that goes there. A tab
    /// that found nothing says so first, and offers the text search.
    fn composed(&self) -> Vec<Row> {
        let mut rows = self.base.clone();
        let Some(query) = self.elsewhere.query.clone() else {
            return rows;
        };
        let others: Vec<Row> = self
            .elsewhere
            .counts
            .iter()
            .filter(|(mode, count)| *mode != self.mode && *count > 0)
            .map(|(mode, count)| Row::Elsewhere {
                mode: *mode,
                count: *count,
            })
            .collect();
        // A text search still running has not found nothing yet.
        if self.mode == PopupMode::Search
            && self.search.started.is_some()
            && self.search.summary.is_none()
        {
            return rows;
        }
        let empty = !rows
            .iter()
            .any(|row| !matches!(row, Row::Heading(_) | Row::NoLine(_)));
        let search_for = empty
            && self.mode != PopupMode::Search
            && self.sources.root.is_some()
            && !rows.iter().any(|row| matches!(row, Row::SearchFor(_)));
        if others.is_empty() && !search_for {
            return rows;
        }
        let locale = self.sources.locale;
        if empty && !rows.iter().any(|row| matches!(row, Row::NoLine(_))) {
            let none = match self.mode {
                PopupMode::GoTo if self.sources.root.is_none() => tr!(
                    locale,
                    "No recent workspaces match '{query}'",
                    query = query
                ),
                mode => mode.none_match(&query, locale),
            };
            rows.push(Row::NoLine(none.into()));
        }
        if !others.is_empty() {
            rows.push(Row::Heading(tr!(locale, "In other tabs").into()));
            rows.extend(others);
        }
        if search_for {
            rows.push(Row::SearchFor(query.into()));
        }
        rows
    }

    /// Recomposes the rows when what the other tabs found changed, keeping
    /// the selected row.
    fn recompose(&mut self) {
        let selected = self.rows.get(self.selected).cloned();
        self.rows = self.composed();
        self.selected = selected
            .and_then(|row| self.rows.iter().position(|r| same_row(r, &row)))
            .unwrap_or_else(|| self.first_selectable());
    }

    /// Counts what `query` matches in the tabs other than this one: tools and
    /// actions at once, files in the background. Text search is never run for
    /// it. A query with a Go to prefix (`>`, `#`, `@`, `:`, `?`) is that
    /// prefix's, and counts nowhere else.
    fn count_elsewhere(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) {
        let text = match self.mode {
            PopupMode::Actions => query.trim_start().trim_start_matches('>'),
            _ => query,
        }
        .trim()
        .to_string();
        let prefixed = text.starts_with(['>', '#', '@', ':', '?']);
        // All lists what every tab finds itself.
        if text.is_empty() || prefixed || self.mode == PopupMode::All {
            self.elsewhere = Elsewhere::default();
            return;
        }
        let generation = self.elsewhere.generation + 1;
        let mut counts = Vec::new();
        if self.mode != PopupMode::Actions {
            counts.push((
                PopupMode::Actions,
                command_matches(&self.sources.commands, &text).len(),
            ));
        }
        if self.mode != PopupMode::Tools {
            let found = self
                .tool_matches(&text)
                .iter()
                .filter(|row| matches!(row, Row::Tool { .. } | Row::Terminal { .. }))
                .count();
            counts.push((PopupMode::Tools, found));
        }
        let files = (self.mode != PopupMode::GoTo && self.sources.root.is_some())
            .then(|| self.sources.index.clone())
            .flatten();
        self.elsewhere = Elsewhere {
            query: Some(text.clone()),
            counts,
            generation,
        };
        let Some(index) = files else {
            return;
        };
        // Files, and the symbols of the file in front, as Go to lists them.
        let symbols = filter_symbols(&self.sources.active_outline, &text).len();
        let found = cx.background_spawn(async move { index.query(&text, 100).len() });
        cx.spawn_in(window, async move |picker, cx| {
            let files = found.await;
            (picker.update_in(cx, |picker, window, cx| {
                let delegate = &mut picker.delegate;
                if delegate.elsewhere.generation != generation {
                    return;
                }
                // Go to first, as the tabs are.
                delegate
                    .elsewhere
                    .counts
                    .insert(0, (PopupMode::GoTo, files + symbols));
                delegate.recompose();
                picker.matches_updated(window, cx);
            }))
            .ok();
        })
        .detach();
    }

    // ----- All -----

    /// The All tab. An empty query lists the recent files and actions; a Go to
    /// prefix (`:42`, `@`, `#`, `>`, `?`, `file:line`) is Go to's here too.
    /// Any other text gets a short group from each tab: the symbols of the front
    /// file, tools and actions at once, files from the index and text from a
    /// small search as they arrive.
    fn all_rows(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        let text = match parse_goto(query) {
            GoToQuery::Files(text) => text,
            _ => return self.goto_rows(query, window, cx),
        };
        self.open_at = None;
        self.hold_hits();
        self.search.summary = None;
        self.search.error = None;
        self.search.started = None;
        self.search.pattern = text.clone();
        let locale = self.sources.locale;
        if text.is_empty() {
            self.search.files.clear();
            self.all = AllParts::default();
            let mut rows = match self.sources.root {
                Some(_) => self.recent_file_rows(false),
                None => self.workspace_rows(""),
            };
            let recent: Vec<Row> = self
                .sources
                .recent_commands
                .iter()
                .filter_map(|id| self.sources.commands.iter().position(|c| &c.id == id))
                .take(5)
                .map(|ix| Row::Command {
                    ix,
                    ranges: Vec::new(),
                    alias_ranges: Vec::new(),
                })
                .collect();
            if !recent.is_empty() {
                // Fewer files, so that the actions under them are seen without scrolling
                // (Go to has the rest of the files).
                if self.sources.root.is_some() {
                    rows.truncate(1 + ALL_GROUP);
                    if matches!(rows.last(), Some(Row::Heading(_))) {
                        rows.pop();
                    }
                }
                rows.push(Row::Heading(tr!(locale, "Recent actions").into()));
                rows.extend(recent);
            }
            // A project nothing was opened in yet: its files, as Go to lists them.
            if rows.is_empty() && self.sources.root.is_some() {
                rows = self.recent_file_rows(true);
            }
            self.set_rows(rows);
            return Task::ready(());
        }
        let mut rest = Vec::new();
        let symbols = filter_symbols(&self.sources.active_outline, &text);
        let symbols = symbols
            .into_iter()
            .map(|(entry, ranges)| Row::Symbol {
                entry,
                ranges,
                file: None,
            })
            .collect();
        push_group(&mut rest, tr!(locale, "Symbols"), PopupMode::GoTo, symbols);
        let tools = self
            .tool_matches(&text)
            .into_iter()
            .filter(|row| matches!(row, Row::Tool { .. } | Row::Terminal { .. }))
            .collect();
        push_group(&mut rest, tr!(locale, "Tools"), PopupMode::Tools, tools);
        let actions = command_matches(&self.sources.commands, &text)
            .into_iter()
            .map(|found| Row::Command {
                ix: found.ix,
                ranges: found.ranges,
                alias_ranges: found.alias_ranges,
            })
            .collect();
        push_group(
            &mut rest,
            tr!(locale, "Actions"),
            PopupMode::Actions,
            actions,
        );
        let files = match self.sources.root {
            Some(_) => Vec::new(),
            None => self.workspace_rows(&text),
        };
        let parts = AllParts {
            query: text.clone(),
            files,
            rest,
        };
        let (Some(root), Some(options)) = (self.sources.root.clone(), self.sources.options.clone())
        else {
            self.search.files.clear();
            self.all = parts;
            self.compose_all();
            self.selected = self.first_selectable();
            return Task::ready(());
        };
        let index = self.sources.index.clone();
        let recent = self.sources.recent.clone().unwrap_or_default();
        let open = self.sources.open_files.clone();
        // The text group is a glimpse: a plain search, stopped early. The Search
        // tab, with its toggles, has the rest.
        let mut search = SearchQuery::new(text.clone());
        search.max_matches = 50;
        let searchable = search.compile().is_ok();
        if searchable {
            self.search.started = Some(Instant::now());
            self.search.awaiting = true;
        } else {
            self.search.files.clear();
        }
        // The groups come in one go with the files, which are first: until then the last
        // query's rows stay, so that the list does not move twice for each letter.
        let mut parts = Some(parts);
        if index.is_some() {
            self.awaiting_files = true;
        } else if let Some(parts) = parts.take() {
            self.all = parts;
            self.compose_all();
        }
        self.selected = self.first_selectable();
        cx.spawn_in(window, async move |picker, cx| {
            if let Some(index) = index {
                let query = text.clone();
                let matches = cx
                    .background_spawn(async move { index.query_with(&query, MAX_FILES, &recent) })
                    .await;
                let shown = picker.update_in(cx, |picker, window, cx| {
                    let popup = &mut picker.delegate;
                    let files = matches
                        .into_iter()
                        .map(|m| {
                            let tag = open
                                .iter()
                                .any(|o| o.as_str() == &*m.path)
                                .then_some(tr!(locale, "Open", in "tag"));
                            let ranges = m.highlight_ranges();
                            Row::File {
                                rel: m.path,
                                ranges,
                                tag,
                            }
                        })
                        .collect();
                    let mut rows = Vec::new();
                    push_group(&mut rows, tr!(locale, "Files"), PopupMode::GoTo, files);
                    // Files go first: a selection still on the first row moves up to
                    // the best file, one the user moved stays on its row.
                    let first = popup.selected == popup.first_selectable();
                    let selected = popup.rows.get(popup.selected).cloned();
                    if let Some(parts) = parts.take() {
                        popup.all = parts;
                    }
                    popup.all.files = rows;
                    popup.awaiting_files = false;
                    if popup
                        .search
                        .started
                        .is_some_and(|started| started.elapsed() >= HOLD_HITS)
                    {
                        popup.drop_held_hits();
                    }
                    popup.compose_all();
                    popup.selected = match selected {
                        Some(row) if !first => popup
                            .rows
                            .iter()
                            .position(|r| same_row(r, &row))
                            .unwrap_or_else(|| popup.first_selectable()),
                        _ => popup.first_selectable(),
                    };
                    picker.matches_updated(window, cx);
                    picker.delegate.ensure_preview(window, cx);
                });
                if shown.is_err() {
                    return;
                }
            }
            if !searchable {
                return;
            }
            // Debounce typing: a newer query drops this task before the search starts.
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            stream_search(picker, cx, root, options, search, CommandPopup::compose_all).await;
        })
    }

    /// The All tab's rows from its parts: files, symbols, tools, actions, the
    /// first text matches and the row that runs the full text search. A query
    /// nothing matches says so first.
    fn compose_all(&mut self) {
        let locale = self.sources.locale;
        let mut rows = self.all.files.clone();
        rows.extend(self.all.rest.iter().cloned());
        let hits = self.search_rows();
        if !hits.is_empty() {
            rows.push(Row::Heading(tr!(locale, "Text").into()));
            rows.extend(hits.into_iter().take(ALL_GROUP));
        }
        // Still counting, or still searching, has not found nothing yet.
        let done = self.search.started.is_none() || self.search.summary.is_some();
        if done && rows.iter().all(|row| matches!(row, Row::Heading(_))) {
            rows.push(Row::NoLine(
                PopupMode::All.none_match(&self.all.query, locale).into(),
            ));
        }
        if self.sources.root.is_some() && !self.all.query.is_empty() {
            rows.push(Row::SearchFor(self.all.query.clone().into()));
        }
        self.base = rows;
        self.rows = self.composed();
    }

    // ----- Go to -----

    fn goto_rows(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        let mut parsed = parse_goto(query);
        self.open_at = None;
        if let GoToQuery::FileAt { name, line, column } = parsed {
            self.open_at = Some((line - 1, column.unwrap_or(1) - 1));
            parsed = GoToQuery::Files(name);
        }
        if self.sources.root.is_none()
            && let GoToQuery::Files(text) = &parsed
        {
            // No folder open: Go to lists recent workspaces (fleet-ux-spec §3.4).
            self.set_rows(self.workspace_rows(text));
            return Task::ready(());
        }
        match parsed {
            GoToQuery::Actions(rest) => {
                cx.defer_in(window, move |picker, window, cx| {
                    picker.set_mode(PopupMode::Actions.index(), window, cx);
                    picker.set_query(rest, window, cx);
                });
                Task::ready(())
            }
            // Turned into `Files` above.
            GoToQuery::FileAt { .. } => Task::ready(()),
            GoToQuery::Help => {
                let keys = &self.sources.prefix_keys;
                let locale = self.sources.locale;
                let rows = PREFIXES
                    .iter()
                    .map(|(prefix, label, command)| Row::Prefix {
                        prefix,
                        label: glint_l10n::translate(locale, label),
                        key: command.and_then(|id| {
                            keys.iter()
                                .find(|(c, _)| c.as_ref() == id)
                                .map(|(_, k)| k.clone())
                        }),
                    })
                    .collect();
                self.set_rows(rows);
                Task::ready(())
            }
            GoToQuery::Line(target) => {
                let count = self.sources.active_line_count;
                let locale = self.sources.locale;
                let rows = match (target, &self.sources.active_title) {
                    (_, None) => vec![Row::NoLine(
                        tr!(locale, "Open a file to go to a line").into(),
                    )],
                    (Some((line, column)), Some(_)) => {
                        let wanted = resolve_line(line, count);
                        let last = count.unwrap_or(u32::MAX).max(1);
                        vec![Row::Line(wanted.min(last), column, wanted > last)]
                    }
                    (None, Some(title)) => {
                        vec![Row::NoLine(
                            tr!(locale, "Type a line number for {title}", title = title).into(),
                        )]
                    }
                };
                self.set_rows(rows);
                Task::ready(())
            }
            GoToQuery::FileSymbols(name) => {
                let mut rows = Vec::new();
                let locale = self.sources.locale;
                match &self.sources.active_title {
                    None => rows.push(Row::NoLine(
                        tr!(locale, "Open a file to see its symbols").into(),
                    )),
                    Some(title) => {
                        let symbols = filter_symbols(&self.sources.active_outline, &name);
                        if !symbols.is_empty() {
                            rows.push(Row::Heading(
                                tr!(locale, "Symbols in {title}", title = title).into(),
                            ));
                        }
                        rows.extend(symbols.into_iter().map(|(entry, ranges)| Row::Symbol {
                            entry,
                            ranges,
                            file: None,
                        }));
                    }
                }
                self.set_rows(rows);
                Task::ready(())
            }
            GoToQuery::WorkspaceSymbols(name) => {
                if self.sources.workspace_symbols.is_none() {
                    // Built on the first `#` query, not on every popup open. The query
                    // may arrive while the workspace itself is being updated (it set
                    // it), so the workspace is read in the next effect cycle.
                    let find = self.sources.find_symbols.clone();
                    let query = query.to_string();
                    return cx.spawn_in(window, async move |picker, cx| {
                        let symbols = find
                            .and_then(|find| cx.update(|_, cx| find(cx)).ok())
                            .unwrap_or_default();
                        picker
                            .update_in(cx, |picker, window, cx| {
                                picker.delegate.sources.workspace_symbols = Some(symbols);
                                picker.delegate.goto_rows(&query, window, cx).detach();
                                picker.matches_updated(window, cx);
                            })
                            .ok();
                    });
                }
                let all = self
                    .sources
                    .workspace_symbols
                    .as_deref()
                    .unwrap_or_default();
                let entries: Vec<OutlineEntry> = all.iter().map(|s| s.entry.clone()).collect();
                let matched = filter_symbol_indices(&entries, &name);
                let mut rows = Vec::new();
                if !matched.is_empty() {
                    rows.push(Row::Heading(tr!(self.sources.locale, "Symbols").into()));
                }
                for (ix, ranges) in matched {
                    let Some(symbol) = all.get(ix) else { continue };
                    rows.push(Row::Symbol {
                        entry: symbol.entry.clone(),
                        ranges,
                        file: Some((symbol.file.clone(), symbol.path.clone())),
                    });
                }
                self.set_rows(rows);
                Task::ready(())
            }
            GoToQuery::Files(text) if text.is_empty() => {
                let rows = self.recent_file_rows(true);
                self.set_rows(rows);
                Task::ready(())
            }
            GoToQuery::Files(text) => {
                let locale = self.sources.locale;
                let symbols = filter_symbols(&self.sources.active_outline, &text);
                let Some(index) = self.sources.index.clone() else {
                    let mut rows = Vec::new();
                    push_symbols(&mut rows, symbols, locale);
                    if rows.is_empty() {
                        rows.push(Row::NoLine(
                            PopupMode::GoTo.none_match(&text, locale).into(),
                        ));
                        rows.push(Row::SearchFor(text.into()));
                    }
                    self.set_rows(rows);
                    return Task::ready(());
                };
                let recent = self.sources.recent.clone().unwrap_or_default();
                let open: Vec<String> = self.sources.open_files.clone();
                let query = text.clone();
                self.awaiting_files = true;
                self.selected = self.first_selectable();
                let matches = cx
                    .background_spawn(async move { index.query_with(&query, MAX_FILES, &recent) });
                cx.spawn_in(window, async move |picker, cx| {
                    let matches = matches.await;
                    picker
                        .update_in(cx, |picker, window, cx| {
                            let mut rows = Vec::new();
                            if !matches.is_empty() {
                                rows.push(Row::Heading(tr!(locale, "Files").into()));
                            }
                            rows.extend(matches.into_iter().map(|m| {
                                let tag = open
                                    .iter()
                                    .any(|o| o.as_str() == &*m.path)
                                    .then_some(tr!(locale, "Open", in "tag"));
                                let ranges = m.highlight_ranges();
                                Row::File {
                                    rel: m.path,
                                    ranges,
                                    tag,
                                }
                            }));
                            push_symbols(&mut rows, symbols, locale);
                            if rows.is_empty() {
                                // fleet-ux-spec §3.4: say so, then offer the text search.
                                rows.push(Row::NoLine(
                                    PopupMode::GoTo.none_match(&text, locale).into(),
                                ));
                                rows.push(Row::SearchFor(text.into()));
                            }
                            picker.delegate.awaiting_files = false;
                            picker.delegate.set_rows(rows);
                            picker.matches_updated(window, cx);
                            picker.delegate.ensure_preview(window, cx);
                        })
                        .ok();
                })
            }
        }
    }

    fn workspace_rows(&self, query: &str) -> Vec<Row> {
        let recent = &self.sources.recent_workspaces;
        let matched: Vec<(usize, Vec<Range<usize>>)> = if query.is_empty() {
            (0..recent.len()).map(|ix| (ix, Vec::new())).collect()
        } else {
            let names: Vec<&str> = recent.iter().map(|(n, _)| n.as_ref()).collect();
            let mut used = vec![false; names.len()];
            fuzzy_match_paths(names.iter().copied(), query, 50)
                .into_iter()
                .filter_map(|m| {
                    let ix = (0..names.len()).find(|&ix| !used[ix] && names[ix] == &*m.path)?;
                    used[ix] = true;
                    Some((ix, m.highlight_ranges()))
                })
                .collect()
        };
        let mut rows = Vec::new();
        if !matched.is_empty() {
            rows.push(Row::Heading(
                tr!(self.sources.locale, "Recent workspaces").into(),
            ));
        }
        rows.extend(matched.into_iter().map(|(ix, ranges)| Row::Workspace {
            name: recent[ix].0.clone(),
            path: recent[ix].1.clone(),
            ranges,
        }));
        rows
    }

    /// Go to's rows for an empty query: recent files, open files and, with
    /// `all_files`, the first files of the project.
    fn recent_file_rows(&self, all_files: bool) -> Vec<Row> {
        let locale = self.sources.locale;
        let mut rows = Vec::new();
        let mut seen = std::collections::HashSet::new();
        // Files deleted or renamed outside Glint stay in the list until
        // then: offer only those still on disk.
        let root = self.sources.root.clone();
        let recent: Vec<String> = self
            .sources
            .recent_files
            .iter()
            .filter(|rel| root.as_ref().is_none_or(|root| root.join(rel).is_file()))
            .take(8)
            .cloned()
            .collect();
        if !recent.is_empty() {
            rows.push(Row::Heading(tr!(locale, "Recent").into()));
            for rel in recent {
                seen.insert(rel.clone());
                let tag = self
                    .sources
                    .open_files
                    .contains(&rel)
                    .then_some(tr!(locale, "Open", in "tag"));
                rows.push(Row::File {
                    rel: rel.into(),
                    ranges: Vec::new(),
                    tag,
                });
            }
        }
        let open: Vec<String> = self
            .sources
            .open_files
            .iter()
            .filter(|f| !seen.contains(*f))
            .cloned()
            .collect();
        if !open.is_empty() {
            rows.push(Row::Heading(tr!(locale, "Open", in "heading").into()));
            for rel in open {
                seen.insert(rel.clone());
                rows.push(Row::File {
                    rel: rel.into(),
                    ranges: Vec::new(),
                    tag: None,
                });
            }
        }
        if let Some(index) = &self.sources.index
            && all_files
        {
            let files: Vec<FuzzyMatch> = index
                .query("", 60)
                .into_iter()
                .filter(|m| !seen.contains(&*m.path))
                .take(40)
                .collect();
            if !files.is_empty() {
                rows.push(Row::Heading(tr!(locale, "Files").into()));
                rows.extend(files.into_iter().map(|m| Row::File {
                    rel: m.path,
                    ranges: Vec::new(),
                    tag: None,
                }));
            }
        }
        rows
    }

    // ----- Actions -----

    fn action_rows(&mut self, query: &str) {
        let commands = &self.sources.commands;
        let locale = self.sources.locale;
        let mut rows = Vec::new();
        if query.trim().is_empty() {
            let recent: Vec<usize> = self
                .sources
                .recent_commands
                .iter()
                .filter_map(|id| commands.iter().position(|c| &c.id == id))
                .take(5)
                .collect();
            if !recent.is_empty() {
                rows.push(Row::Heading(tr!(locale, "Recent").into()));
                rows.extend(recent.iter().map(|&ix| Row::Command {
                    ix,
                    ranges: Vec::new(),
                    alias_ranges: Vec::new(),
                }));
                rows.push(Row::Heading(tr!(locale, "All actions").into()));
            }
            rows.extend(
                (0..commands.len())
                    .filter(|ix| !recent.contains(ix))
                    .map(|ix| Row::Command {
                        ix,
                        ranges: Vec::new(),
                        alias_ranges: Vec::new(),
                    }),
            );
        } else {
            let query = query.trim();
            // A category with its colon ("Agent:", «Агент:») lists that category
            // first, in the list's order ("Agent: Claude", "Agent: Codex", … each
            // agent as the list has them), then whatever else matches.
            let mut listed = Vec::new();
            if query.chars().count() > 1 && query.ends_with(':') {
                for (ix, command) in commands.iter().enumerate() {
                    let in_label = starts_with_folded(&command.label, query);
                    let in_alias = command
                        .alias
                        .as_ref()
                        .and_then(|alias| starts_with_folded(alias, query));
                    if in_label.is_some() || in_alias.is_some() {
                        listed.push(ix);
                        rows.push(Row::Command {
                            ix,
                            ranges: in_label.into_iter().collect(),
                            alias_ranges: in_alias.into_iter().collect(),
                        });
                    }
                }
            }
            for found in command_matches(commands, query) {
                if !listed.contains(&found.ix) {
                    rows.push(Row::Command {
                        ix: found.ix,
                        ranges: found.ranges,
                        alias_ranges: found.alias_ranges,
                    });
                }
            }
        }
        self.set_rows(rows);
    }

    // ----- Tools -----

    fn tool_rows(&mut self, query: &str) {
        let rows = self.tool_matches(query);
        self.set_rows(rows);
    }

    /// The Tools tab's rows for `query`.
    fn tool_matches(&self, query: &str) -> Vec<Row> {
        let query = query.trim();
        let matches = |text: &str| -> Option<Vec<Range<usize>>> {
            if query.is_empty() {
                return Some(Vec::new());
            }
            fuzzy_match_paths([text], query, 1)
                .into_iter()
                .next()
                .map(|m| m.highlight_ranges())
        };
        let mut rows = Vec::new();
        let active: Vec<Row> = self
            .sources
            .tool_instances
            .iter()
            .filter_map(|instance| {
                let ranges = matches(&instance.title)?;
                Some(Row::Tool {
                    tool: instance.tool,
                    title: instance.title.clone(),
                    detail: dock_word(&instance.location, self.sources.locale).into(),
                    ranges,
                    existing: Some(instance.item),
                })
            })
            .collect();
        let locale = self.sources.locale;
        if !active.is_empty() {
            rows.push(Row::Heading(tr!(locale, "Active").into()));
            rows.extend(active);
        }
        let new: Vec<Row> = self
            .sources
            .tools
            .iter()
            // A window has one Extensions view: no second one to open.
            .filter(|(tool, ..)| {
                *tool != ToolId::Extensions
                    || !self.sources.tool_instances.iter().any(|i| i.tool == *tool)
            })
            .filter_map(|(tool, title, _, dock)| {
                let ranges = matches(title)?;
                Some(Row::Tool {
                    tool: *tool,
                    title: title.clone(),
                    detail: tr!(
                        locale,
                        "new · {dock}",
                        dock = dock_word(dock.name(), locale)
                    )
                    .into(),
                    ranges,
                    existing: None,
                })
            })
            .collect();
        // A terminal with a shell of one's choosing, where there is a choice.
        let profiles = &self.sources.terminal_profiles;
        let terminal = |set_default: bool| -> Vec<Row> {
            profiles
                .iter()
                .filter_map(|(name, program, is_default)| {
                    let title: SharedString = if set_default {
                        tr!(locale, "Default Terminal: {name}", name = name).into()
                    } else {
                        tr!(locale, "Terminal: {name}", name = name).into()
                    };
                    let ranges = matches(&title)?;
                    Some(Row::Terminal {
                        profile: name.clone(),
                        title,
                        detail: program.clone(),
                        ranges,
                        is_default: *is_default,
                        set_default,
                    })
                })
                .collect()
        };
        let mut new = new;
        // Listed when there is a choice, or when asked for by name.
        if profiles.len() > 1 || !query.is_empty() {
            new.extend(terminal(false));
        }
        if !new.is_empty() {
            rows.push(Row::Heading(tr!(locale, "New").into()));
            rows.extend(new);
        }
        // Which shell a plain new terminal runs: listed once asked for by name
        // ("def…", «терминал по…» in Russian), so the popup's own list stays short.
        let asked = query.to_lowercase();
        let default_title = tr!(locale, "Default terminal").to_lowercase();
        if asked.starts_with("def")
            || (asked.chars().count() >= 3 && default_title.starts_with(&asked))
            || (locale != Locale::En && asked.contains("умолч"))
        {
            let defaults = terminal(true);
            if !defaults.is_empty() {
                rows.push(Row::Heading(tr!(locale, "Default terminal").into()));
                rows.extend(defaults);
            }
        }
        rows
    }

    // ----- Search -----

    fn search_rows(&mut self) -> Vec<Row> {
        let mut rows = Vec::new();
        for (file, matches) in self.search.files.iter().enumerate() {
            for line in 0..matches.lines.len() {
                rows.push(Row::Hit { file, line });
            }
        }
        rows
    }

    /// A new query is looked for: what the last one found stays while its rows are shown.
    fn hold_hits(&mut self) {
        if !self.rows.iter().any(|row| matches!(row, Row::Hit { .. })) {
            self.search.files.clear();
        }
    }

    /// The first find of a query, its end or too long a wait: what the last query found goes.
    fn drop_held_hits(&mut self) {
        self.search.files.clear();
        if matches!(self.rows.get(self.selected), Some(Row::Hit { .. })) {
            self.selected = 0;
        }
    }

    fn start_search(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        self.hold_hits();
        self.search.summary = None;
        self.search.error = None;
        self.search.started = None;
        self.search.pattern = query.trim().to_string();
        let pattern = query.to_string();
        if pattern.trim().is_empty() {
            self.search.files.clear();
            let rows = self
                .sources
                .recent_searches
                .iter()
                .take(5)
                .map(|q| Row::RecentSearch(q.clone().into()))
                .collect::<Vec<_>>();
            let mut all = Vec::new();
            if !rows.is_empty() {
                all.push(Row::Heading(
                    tr!(self.sources.locale, "Recent searches").into(),
                ));
                all.extend(rows);
            }
            self.set_rows(all);
            return Task::ready(());
        }
        let (Some(root), Some(options)) = (self.sources.root.clone(), self.sources.options.clone())
        else {
            self.search.error = Some(tr!(self.sources.locale, "Open a folder to search it").into());
            self.set_rows(Vec::new());
            return Task::ready(());
        };
        let mut search = SearchQuery::new(pattern);
        search.case_sensitive = self.search.case_sensitive;
        search.whole_word = self.search.whole_word;
        search.regex = self.search.regex;
        search.max_matches = 2000;
        if let Err(error) = search.compile() {
            self.search.error = Some(error.to_string());
            self.set_rows(Vec::new());
            return Task::ready(());
        }
        self.selected = self.first_selectable();
        self.search.started = Some(Instant::now());
        self.search.awaiting = true;
        cx.spawn_in(window, async move |picker, cx| {
            // Debounce typing: a newer query drops this task before it starts.
            cx.background_executor()
                .timer(Duration::from_millis(40))
                .await;
            stream_search(picker, cx, root, options, search, |popup| {
                popup.base = popup.search_rows();
                popup.rows = popup.composed();
            })
            .await;
        })
    }

    // ----- Preview -----

    fn preview_target(&self) -> Option<(PathBuf, usize)> {
        match self.rows.get(self.selected)? {
            Row::File { rel, .. } => Some((self.abs(rel), 0)),
            Row::Symbol { entry, file, .. } => {
                let path = file.as_ref().map(|(_, p)| p.clone())?;
                Some((path, entry.line as usize))
            }
            Row::Hit { file, line } => {
                let m = self.search.files.get(*file)?;
                let path = if m.path.is_absolute() {
                    m.path.clone()
                } else {
                    self.abs(&m.path.to_string_lossy())
                };
                Some((path, m.lines.get(*line)?.line as usize))
            }
            _ => None,
        }
    }

    /// The selected row's place in its file, when the file is read.
    fn preview(&self) -> Option<Preview> {
        let (path, line) = self.preview_target()?;
        let doc = self.previews.get(&path)?.clone()?;
        let row = self.rows.get(self.selected);
        // Search hits are marked in the preview like find matches in the editor.
        let hit = match row {
            Some(Row::Hit { file, line }) => self
                .search
                .files
                .get(*file)
                .and_then(|f| f.lines.get(*line))
                .map(|m| {
                    m.ranges
                        .iter()
                        .map(|r| r.start + m.text_start..r.end + m.text_start)
                        .collect()
                })
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        Some(Preview {
            doc,
            line,
            hit,
            current: matches!(row, Some(Row::Hit { .. } | Row::Symbol { .. })),
        })
    }

    fn ensure_preview(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some((path, _)) = self.preview_target() else {
            return;
        };
        if let Some(ready) = self.preview() {
            self.preview_shown = Some(ready);
            return;
        }
        if self.previews.contains_key(&path) {
            return;
        }
        // The file read until now is read no further: asked for again, it starts anew.
        if let Some(left) = self.preview_loading.take() {
            self.previews.remove(&left);
        }
        if self.previews.len() > 16 {
            self.previews.clear();
        }
        self.previews.insert(path.clone(), None);
        self.preview_loading = Some(path.clone());
        let load_path = path.clone();
        let task = cx.background_spawn(async move { TextDoc::load(&load_path) });
        self.preview_task = Some(cx.spawn_in(window, async move |picker, cx| {
            let doc = task.await;
            picker
                .update(cx, |picker, cx| {
                    let popup = &mut picker.delegate;
                    popup.previews.insert(path, doc.map(Arc::new));
                    popup.preview_loading = None;
                    if let Some(ready) = popup.preview() {
                        popup.preview_shown = Some(ready);
                    }
                    cx.notify();
                })
                .ok();
        }));
    }

    fn command(&self, ix: usize) -> Option<&CommandEntry> {
        self.sources.commands.get(ix)
    }
}

/// Where a text-search hit opens: its 0-based line and the byte column of the
/// first match in the full line (the hit's text may be a window of a long line).
fn hit_position(hit: &glint_project::LineMatch) -> (u32, u32) {
    let column = hit
        .ranges
        .first()
        .map_or(0, |r| hit.text_start.saturating_add(r.start));
    (hit.line, u32::try_from(column).unwrap_or(u32::MAX))
}

/// Runs `search` under `root` and streams the files it finds into the popup's
/// search state in batches; after each batch `show` rebuilds the tab's rows from
/// it. Ends when the search does or the popup drops the task (which cancels it).
async fn stream_search(
    picker: WeakEntity<Picker<CommandPopup>>,
    cx: &mut gpui_kit::AsyncWindowContext,
    root: PathBuf,
    options: ProjectOptions,
    search: SearchQuery,
    show: fn(&mut CommandPopup),
) {
    let handle = match glint_project::search(&root, &options, search) {
        Ok(handle) => handle,
        Err(error) => {
            picker
                .update_in(cx, |picker, window, cx| {
                    picker.delegate.search.awaiting = false;
                    picker.delegate.search.error = Some(error.to_string());
                    picker.delegate.drop_held_hits();
                    show(&mut picker.delegate);
                    picker.matches_updated(window, cx);
                })
                .ok();
            return;
        }
    };
    let cancel = handle.cancel_flag();
    let _guard = CancelOnDrop(cancel);
    loop {
        let events = handle.events().clone();
        let (batch, disconnected) = cx
            .background_spawn(async move {
                let mut out = Vec::new();
                match events.recv_timeout(Duration::from_millis(30)) {
                    Ok(first) => {
                        out.push(first);
                        while out.len() < 256 {
                            match events.try_recv() {
                                Ok(event) => out.push(event),
                                Err(_) => break,
                            }
                        }
                        (out, false)
                    }
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => (out, false),
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => (out, true),
                }
            })
            .await;
        let mut finished = disconnected;
        let updated = picker.update_in(cx, |picker, window, cx| {
            let popup = &mut picker.delegate;
            let waited = popup
                .search
                .started
                .is_some_and(|started| started.elapsed() >= HOLD_HITS);
            let late = popup.search.awaiting && waited && !popup.search.late;
            if batch.is_empty() && !finished && !late {
                return;
            }
            if popup.search.awaiting {
                popup.drop_held_hits();
                popup.search.awaiting = batch.is_empty() && !finished;
                popup.search.late = late;
            }
            for event in batch {
                match event {
                    SearchEvent::File(file) => popup.search.files.push(file),
                    SearchEvent::Finished(summary) => {
                        popup.search.summary = Some(summary);
                        finished = true;
                    }
                }
            }
            let selected = picker.delegate.selected;
            show(&mut picker.delegate);
            picker.delegate.selected = selected.min(picker.delegate.rows.len().saturating_sub(1));
            picker.matches_updated(window, cx);
            picker.delegate.ensure_preview(window, cx);
        });
        if updated.is_err() || finished {
            break;
        }
    }
}

struct CancelOnDrop(Arc<std::sync::atomic::AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Rows each group of the All tab shows at most; a group with more ends in a row
/// that opens its own tab with the same text.
const ALL_GROUP: usize = 5;

/// Adds a group to the All tab's rows: its heading, its first rows and, when it
/// has more, the row that opens `mode` (see [`ALL_GROUP`]).
fn push_group(rows: &mut Vec<Row>, heading: &str, mode: PopupMode, found: Vec<Row>) {
    if found.is_empty() {
        return;
    }
    let count = found.len();
    rows.push(Row::Heading(heading.to_string().into()));
    rows.extend(found.into_iter().take(ALL_GROUP));
    if count > ALL_GROUP {
        rows.push(Row::Elsewhere { mode, count });
    }
}

fn push_symbols(
    rows: &mut Vec<Row>,
    symbols: Vec<(OutlineEntry, Vec<Range<usize>>)>,
    locale: Locale,
) {
    if symbols.is_empty() {
        return;
    }
    rows.push(Row::Heading(tr!(locale, "Symbols").into()));
    rows.extend(
        symbols
            .into_iter()
            .take(8)
            .map(|(entry, ranges)| Row::Symbol {
                entry,
                ranges,
                file: None,
            }),
    );
}

/// Outline entries matching `query` (all, in order, for an empty query), with
/// highlight ranges.
pub fn filter_symbols(
    entries: &[OutlineEntry],
    query: &str,
) -> Vec<(OutlineEntry, Vec<Range<usize>>)> {
    filter_symbol_indices(entries, query)
        .into_iter()
        .map(|(ix, ranges)| (entries[ix].clone(), ranges))
        .collect()
}

fn filter_symbol_indices(entries: &[OutlineEntry], query: &str) -> Vec<(usize, Vec<Range<usize>>)> {
    if query.is_empty() {
        return (0..entries.len()).map(|ix| (ix, Vec::new())).collect();
    }
    let names: Vec<String> = entries.iter().map(|e| e.name.to_string()).collect();
    let matches = fuzzy_match_paths(names.iter(), query, 200);
    let mut used = vec![false; entries.len()];
    let mut out = Vec::new();
    for m in matches {
        if let Some(ix) = (0..names.len()).find(|&ix| !used[ix] && names[ix] == *m.path) {
            used[ix] = true;
            out.push((ix, m.highlight_ranges()));
        }
    }
    out
}

/// Ranges of `ranges` (byte ranges into a full path) that fall into the file
/// name starting at `name_start`, shifted to the name.
fn name_ranges(ranges: &[Range<usize>], name_start: usize) -> Vec<Range<usize>> {
    ranges
        .iter()
        .filter(|r| r.end > name_start)
        .map(|r| r.start.max(name_start) - name_start..r.end - name_start)
        .collect()
}

/// A command that matches the query, in its label or its English alias.
#[derive(Debug)]
struct CommandMatch {
    ix: usize,
    score: u32,
    ranges: Vec<Range<usize>>,
    alias_ranges: Vec<Range<usize>>,
}

/// The commands `query` matches, best first: each is matched against its label and its English
/// alias (as VS Code does with a language pack), and keeps the better score; the letters are marked
/// in whichever matched. Russian «ё» and «е» are one letter ([`glint_l10n::search_key`]).
fn command_matches(commands: &[CommandEntry], query: &str) -> Vec<CommandMatch> {
    const LIMIT: usize = 100;
    let query = glint_l10n::search_key(query);
    let mut found: Vec<CommandMatch> = Vec::new();
    let mut add = |ix: usize, score: u32, ranges: Vec<Range<usize>>, alias: bool| match found
        .iter_mut()
        .find(|m| m.ix == ix)
    {
        Some(existing) => {
            existing.score = existing.score.max(score);
            if alias {
                existing.alias_ranges = ranges;
            } else {
                existing.ranges = ranges;
            }
        }
        None => found.push(CommandMatch {
            ix,
            score,
            ranges: if alias { Vec::new() } else { ranges.clone() },
            alias_ranges: if alias { ranges } else { Vec::new() },
        }),
    };
    for alias in [false, true] {
        let keys: Vec<(usize, String)> = commands
            .iter()
            .enumerate()
            .filter_map(|(ix, command)| {
                let text = if alias {
                    command.alias.as_ref()?
                } else {
                    &command.label
                };
                Some((ix, glint_l10n::search_key(text).into_owned()))
            })
            .collect();
        // Two commands may read the same: each match is given to the first not yet
        // given one.
        let mut used = vec![false; keys.len()];
        for m in fuzzy_match_paths(keys.iter().map(|(_, key)| key.as_str()), &query, LIMIT) {
            let Some(at) = (0..keys.len()).find(|&at| !used[at] && keys[at].1 == *m.path) else {
                continue;
            };
            used[at] = true;
            add(keys[at].0, m.score, m.highlight_ranges(), alias);
        }
    }
    // A stable sort by score alone: within a tie the matcher's own order stays
    // (shorter labels first), so English lists exactly as it did before.
    found.sort_by_key(|m| std::cmp::Reverse(m.score));
    found.truncate(LIMIT);
    found
}

/// The range of `text`'s start that `prefix` is, ignoring case and «ё»/«е».
fn starts_with_folded(text: &str, prefix: &str) -> Option<Range<usize>> {
    let key = glint_l10n::search_key(text);
    let prefix = glint_l10n::search_key(prefix);
    let head = key.get(..prefix.len())?;
    (head.to_lowercase() == prefix.to_lowercase()).then_some(0..prefix.len())
}

/// A panel's side as the Tools tab writes it ("new · left"); the Agents window's list of
/// tools writes it so too.
pub fn dock_word(side: &str, locale: Locale) -> &'static str {
    match side {
        "left" => tr!(locale, "left"),
        "bottom" => tr!(locale, "bottom"),
        "right" => tr!(locale, "right"),
        _ => tr!(locale, "editor"),
    }
}

impl CommandPopup {
    /// The keys of `command` (GPUI spelling) as the keymap has them when the popup
    /// opened, else `fallback` (`secondary` for ⌘ / Ctrl).
    fn keys_of(&self, command: &str, fallback: &str) -> String {
        self.sources
            .commands
            .iter()
            .find(|entry| entry.id.as_ref() == command)
            .and_then(|entry| entry.key.as_ref())
            .map_or_else(|| fallback.to_string(), |key| key.to_string())
    }
}

impl PickerDelegate for CommandPopup {
    fn modes(&self) -> Vec<SharedString> {
        let locale = self.sources.locale;
        if let Some(only) = self.sources.only {
            return vec![only.label(locale).into()];
        }
        PopupMode::ALL
            .iter()
            .map(|m| m.label(locale).into())
            .collect()
    }

    fn active_mode(&self) -> usize {
        if self.sources.only.is_some() {
            return 0;
        }
        self.mode.index()
    }

    fn set_active_mode(&mut self, ix: usize, _: &mut Window, _: &mut Context<Picker<Self>>) {
        if self.sources.only.is_some() {
            return;
        }
        self.mode = PopupMode::ALL.get(ix).copied().unwrap_or(PopupMode::All);
        self.rows.clear();
        self.base.clear();
        self.elsewhere = Elsewhere::default();
        self.selected = 0;
    }

    fn placeholder(&self) -> SharedString {
        let locale = self.sources.locale;
        match self.mode {
            PopupMode::GoTo if self.sources.root.is_none() => {
                tr!(locale, "Open a recent workspace").into()
            }
            PopupMode::GoTo => tr!(locale, "Go to file, :line, @symbol, #workspace symbol").into(),
            PopupMode::All if self.sources.root.is_none() => {
                tr!(locale, "Search recent workspaces, actions and tools").into()
            }
            PopupMode::All => tr!(locale, "Search files, actions, tools and text").into(),
            PopupMode::Actions => tr!(locale, "Run an action").into(),
            PopupMode::Tools => tr!(locale, "Open a tool").into(),
            PopupMode::Search => tr!(locale, "Search text in the project").into(),
        }
    }

    fn match_count(&self) -> usize {
        self.rows.len()
    }

    fn keeps_height(&self) -> bool {
        true
    }

    fn settled(&self) -> bool {
        if self.awaiting_files {
            return false;
        }
        if !self.search.awaiting {
            return true;
        }
        match self.rows.get(self.selected) {
            // Whatever is listed in this tab is the last query's.
            _ if self.mode == PopupMode::Search => false,
            // All has its other groups by now; the finds under them are the last query's.
            None | Some(Row::Hit { .. }) => false,
            // Nothing but the text can match: its first find is a moment away.
            Some(Row::SearchFor(_)) => self.search.late || self.selected != self.first_selectable(),
            Some(_) => true,
        }
    }

    fn selected_index(&self) -> usize {
        self.selected
    }

    fn set_selected_index(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) {
        self.selected = ix;
        self.ensure_preview(window, cx);
    }

    fn update_matches(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        self.awaiting_files = false;
        self.search.awaiting = false;
        self.search.late = false;
        // Before the tab's own rows, which are composed with what it finds.
        self.count_elsewhere(query, window, cx);
        let task = match self.mode {
            PopupMode::All => self.all_rows(query, window, cx),
            PopupMode::GoTo => self.goto_rows(query, window, cx),
            PopupMode::Actions => {
                self.action_rows(query.trim_start_matches('>'));
                Task::ready(())
            }
            PopupMode::Tools => {
                self.tool_rows(query);
                Task::ready(())
            }
            PopupMode::Search => self.start_search(query, window, cx),
        };
        self.ensure_preview(window, cx);
        task
    }

    fn section_header(&self, ix: usize) -> Option<SharedString> {
        match self.rows.get(ix)? {
            Row::Heading(title) => Some(title.clone()),
            _ => None,
        }
    }

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        _: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = self.sources.locale;
        let Some(row) = self.rows.get(ix) else {
            return div().into_any_element();
        };
        match row {
            Row::Heading(_) => div().into_any_element(),
            Row::File { rel, ranges, tag } => {
                let name_start = rel.rfind('/').map_or(0, |i| i + 1);
                let name = &rel[name_start..];
                let dir = rel[..name_start].trim_end_matches('/');
                let mut row = PickerRow::new(HighlightedLabel::new(
                    name.to_string(),
                    name_ranges(ranges, name_start),
                ))
                .leading(FileIcon::for_path(name));
                if !dir.is_empty() {
                    row = row.detail(dir.to_string());
                }
                if let Some(tag) = tag {
                    row = row.selected(selected).trailing_text(*tag);
                }
                row.into_any_element()
            }
            Row::Line(line, column, past_end) => PickerRow::new(HighlightedLabel::new(
                match (column, past_end) {
                    (_, true) => tr!(locale, "Go to the last line ({line})", line = line),
                    (Some(c), false) => tr!(
                        locale,
                        "Go to line {line}, column {column}",
                        line = line,
                        column = c
                    ),
                    (None, false) => tr!(locale, "Go to line {line}", line = line),
                },
                Vec::new(),
            ))
            .leading(icon(IconName::Hash, px(14.), t.text.primary))
            .detail(match (past_end, &self.sources.active_title) {
                (true, Some(title)) => trn!(
                    locale,
                    *line,
                    "{title} has {n} line",
                    "{title} has {n} lines",
                    title = title
                )
                .into(),
                (_, title) => title.clone().unwrap_or_default(),
            })
            .into_any_element(),
            Row::Prefix { prefix, label, key } => {
                let mut row = PickerRow::new(HighlightedLabel::new(
                    format!("{prefix}  {label}"),
                    std::iter::once(0..prefix.len()).collect(),
                ))
                .leading(icon(IconName::Info, px(14.), t.text.primary));
                if let Some(key) = key {
                    row = row.trailing(Kbd::keystroke(key).into_any_element());
                }
                row.into_any_element()
            }
            Row::NoLine(text) | Row::RecentSearch(text) => {
                let glyph = if matches!(row, Row::RecentSearch(_)) {
                    IconName::Clock
                } else {
                    IconName::Info
                };
                PickerRow::new(HighlightedLabel::new(text.clone(), Vec::new()))
                    .leading(icon(glyph, px(14.), t.text.primary))
                    .into_any_element()
            }
            Row::Elsewhere { mode, count } => {
                // In All the row ends a group of that tab's rows: it offers the rest.
                let label = match self.mode {
                    PopupMode::All => {
                        tr!(locale, "Show all in {tab}", tab = mode.title(locale)).into()
                    }
                    _ => SharedString::from(mode.title(locale)),
                };
                PickerRow::new(HighlightedLabel::new(label, Vec::new()))
                    .leading(icon(mode.icon(), px(14.), t.text.primary))
                    .detail(if *count >= 100 {
                        tr!(locale, "100+ matches").to_string()
                    } else {
                        trn!(locale, *count, "{n} match", "{n} matches")
                    })
                    .into_any_element()
            }
            Row::SearchFor(query) => PickerRow::new(HighlightedLabel::new(
                tr!(locale, "Search text for '{query}'", query = query),
                Vec::new(),
            ))
            .leading(icon(IconName::TextSearch, px(14.), t.text.primary))
            .trailing(
                Kbd::keystroke(&self.keys_of("workbench.action.findInFiles", "secondary-shift-f"))
                    .on_selected(selected),
            )
            .into_any_element(),
            Row::Symbol {
                entry,
                ranges,
                file,
            } => {
                let indent = if file.is_none() {
                    entry.depth.min(6) as f32 * 12.
                } else {
                    0.
                };
                let mut row =
                    PickerRow::new(HighlightedLabel::new(entry.name.clone(), ranges.clone()))
                        .leading(div().pl(px(indent)).child(KindBadge::new(entry.kind)));
                let location = match file {
                    Some((rel, _)) => {
                        let name = rel.rsplit('/').next().unwrap_or(rel);
                        format!("{name}:{}", entry.line + 1)
                    }
                    None => format!(":{}", entry.line + 1),
                };
                row = row.selected(selected).trailing_text(location);
                row.into_any_element()
            }
            Row::Command {
                ix,
                ranges,
                alias_ranges,
            } => {
                let Some(command) = self.command(*ix) else {
                    return div().into_any_element();
                };
                let label = HighlightedLabel::new(command.label.clone(), ranges.clone());
                let label = if command.available {
                    label
                } else {
                    label.color(t.text.faint)
                };
                let mut row = PickerRow::new(label);
                // The English original beside a translated title, always: it shows why English
                // words found the row.
                match (&command.alias, command.available) {
                    (Some(alias), true) => {
                        row = row.detail_highlighted(HighlightedLabel::new(
                            alias.clone(),
                            alias_ranges.clone(),
                        ));
                    }
                    (Some(alias), false) => {
                        let unavailable = tr!(locale, "not available yet");
                        let shift = unavailable.len() + " · ".len();
                        row = row.detail_highlighted(HighlightedLabel::new(
                            format!("{unavailable} · {alias}"),
                            alias_ranges
                                .iter()
                                .map(|r| r.start + shift..r.end + shift)
                                .collect(),
                        ));
                    }
                    (None, false) => row = row.detail(tr!(locale, "not available yet")),
                    (None, true) => {}
                }
                if let Some(key) = &command.key {
                    // shadcn CommandShortcut: muted text, not chips.
                    row = row
                        .selected(selected)
                        .trailing_text(glint_ui::key_text(key, cx));
                }
                row.into_any_element()
            }
            Row::Tool {
                tool,
                title,
                detail,
                ranges,
                existing,
            } => {
                let mut row = PickerRow::new(HighlightedLabel::new(title.clone(), ranges.clone()))
                    .leading(icon(tool.icon(), px(14.), t.text.primary))
                    .detail(detail.clone());
                if existing.is_some() {
                    row = row
                        .selected(selected)
                        .trailing_text(tr!(locale, "Open", in "tag"));
                }
                row.into_any_element()
            }
            Row::Terminal {
                title,
                detail,
                ranges,
                is_default,
                ..
            } => {
                let mut row = PickerRow::new(HighlightedLabel::new(title.clone(), ranges.clone()))
                    .leading(icon(
                        IconName::Terminal,
                        px(14.),
                        if *is_default {
                            t.accent.primary
                        } else {
                            t.text.primary
                        },
                    ))
                    .detail(detail.clone());
                if *is_default {
                    row = row.selected(selected).trailing_text(tr!(locale, "default"));
                }
                row.into_any_element()
            }
            Row::Workspace { name, path, ranges } => {
                PickerRow::new(HighlightedLabel::new(name.clone(), ranges.clone()))
                    .leading(icon(IconName::FolderOpen, px(14.), t.text.primary))
                    .detail(glint_ui::middle_ellipsis(
                        &glint_base::item::tilde_path(path),
                        64,
                    ))
                    .into_any_element()
            }
            Row::Hit { file, line } => {
                let Some(m) = self.search.files.get(*file) else {
                    return div().into_any_element();
                };
                let Some(hit) = m.lines.get(*line) else {
                    return div().into_any_element();
                };
                let trimmed = hit.text.trim_start();
                let shift = hit.text.len() - trimmed.len();
                let text: String = trimmed.chars().take(200).collect();
                let ranges: Vec<Range<usize>> = hit
                    .ranges
                    .iter()
                    .filter(|r| r.start >= shift && r.end - shift <= text.len())
                    .map(|r| r.start - shift..r.end - shift)
                    .filter(|r| text.is_char_boundary(r.start) && text.is_char_boundary(r.end))
                    .collect();
                let name = m
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                PickerRow::new(HighlightedLabel::new(text, ranges).match_style(MatchStyle::Fill))
                    .selected(selected)
                    .trailing_text(format!("{name}:{}", hit.line + 1))
                    .into_any_element()
            }
        }
    }

    fn confirm(&mut self, secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(row) = self.rows.get(self.selected).cloned() else {
            return;
        };
        let outcome = match row {
            Row::Heading(_) | Row::NoLine(_) => return,
            Row::Prefix { prefix, .. } => {
                let query: SharedString = prefix.into();
                cx.defer_in(window, move |picker, window, cx| {
                    picker.set_query(query, window, cx)
                });
                return;
            }
            Row::SearchFor(query) => {
                cx.defer_in(window, move |picker, window, cx| {
                    picker.set_mode(PopupMode::Search.index(), window, cx);
                    picker.set_query(query, window, cx);
                });
                return;
            }
            // The other tab, with the same text.
            Row::Elsewhere { mode, .. } => {
                let query = match self.mode {
                    PopupMode::All => self.all.query.clone(),
                    _ => self.elsewhere.query.clone().unwrap_or_default(),
                };
                cx.defer_in(window, move |picker, window, cx| {
                    picker.set_mode(mode.index(), window, cx);
                    picker.set_query(query, window, cx);
                });
                return;
            }
            Row::RecentSearch(query) => {
                cx.defer_in(window, move |picker, window, cx| {
                    picker.set_query(query, window, cx)
                });
                return;
            }
            Row::File { rel, .. } => PopupOutcome::OpenFile {
                path: self.abs(&rel),
                position: self.open_at,
                split: secondary,
            },
            Row::Line(line, column, _) => PopupOutcome::GoToLine(
                line.saturating_sub(1),
                column.unwrap_or(1).saturating_sub(1),
            ),
            Row::Symbol { entry, file, .. } => match file {
                Some((_, path)) => PopupOutcome::OpenFile {
                    path,
                    position: Some((entry.line, entry.column)),
                    split: secondary,
                },
                None => PopupOutcome::GoToLine(entry.line, entry.column),
            },
            Row::Command { ix, .. } => {
                let Some(command) = self.command(ix) else {
                    return;
                };
                PopupOutcome::RunCommand(command.id.clone())
            }
            Row::Workspace { path, .. } => PopupOutcome::OpenWorkspace(path),
            Row::Tool { tool, existing, .. } => match existing {
                Some(Some(item)) => PopupOutcome::FocusItem(item),
                Some(None) => PopupOutcome::FocusTool(tool),
                None => PopupOutcome::NewTool(tool),
            },
            Row::Terminal {
                profile,
                set_default,
                ..
            } => {
                if set_default {
                    PopupOutcome::DefaultTerminal(profile)
                } else {
                    PopupOutcome::NewTerminal(profile)
                }
            }
            Row::Hit { file, line } => {
                let Some(m) = self.search.files.get(file) else {
                    return;
                };
                let Some(hit) = m.lines.get(line) else { return };
                let path = if m.path.is_absolute() {
                    m.path.clone()
                } else {
                    self.abs(&m.path.to_string_lossy())
                };
                PopupOutcome::OpenFile {
                    path,
                    position: Some(hit_position(hit)),
                    split: secondary,
                }
            }
        };
        cx.emit(DismissEvent);
        if let Some(host) = self.sources.host.clone() {
            let query = (self.mode == PopupMode::Search).then(|| self.last_search_query());
            window.defer(cx, move |window, cx| {
                host(outcome, query.flatten(), window, cx)
            });
        }
    }

    fn render_input_suffix(
        &self,
        _: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Option<AnyElement> {
        if self.mode != PopupMode::Search {
            return None;
        }
        let chip =
            |id: &'static str, label: &'static str, on: bool, toggle: fn(&mut SearchState)| {
                ToggleChip::new(id, label, on).on_click(cx.listener(
                    move |picker: &mut Picker<Self>, _, window, cx| {
                        toggle(&mut picker.delegate.search);
                        picker.refresh(window, cx);
                    },
                ))
            };
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                .child(chip("search-case", "Aa", self.search.case_sensitive, |s| {
                    s.case_sensitive = !s.case_sensitive
                }))
                .child(chip("search-word", "W", self.search.whole_word, |s| {
                    s.whole_word = !s.whole_word
                }))
                .child(chip("search-regex", ".*", self.search.regex, |s| {
                    s.regex = !s.regex
                }))
                .into_any_element(),
        )
    }

    fn status(&self) -> Option<SharedString> {
        if self.mode != PopupMode::Search {
            return None;
        }
        // Errors and "no matches" are the centred empty text instead.
        if self.search.error.is_some()
            || self.search.summary.as_ref().is_some_and(|s| s.matches == 0)
        {
            return None;
        }
        let matches: usize = self.search.files.iter().map(|f| f.lines.len()).sum();
        let files = self.search.files.len();
        let locale = self.sources.locale;
        // "5 matches in 3 files": two counts, each in the form its number takes.
        let found = |matches: usize, files: usize| {
            format!(
                "{} {}",
                trn!(locale, matches, "{n} match", "{n} matches"),
                trn!(locale, files, "in {n} file", "in {n} files")
            )
        };
        match &self.search.summary {
            Some(summary) => {
                let mut status = format!(
                    "{} · {}",
                    found(summary.matches, summary.files_matched),
                    tr!(locale, "{ms} ms", ms = summary.elapsed.as_millis())
                );
                if summary.truncated {
                    status.push_str(" · ");
                    status.push_str(tr!(locale, "showing the first results"));
                }
                Some(status.into())
            }
            // The rows are still the last query's: their number is not this one's.
            None if self.search.awaiting => Some(tr!(locale, "searching…").into()),
            None if self.search.started.is_some() => {
                Some(format!("{} · {}", found(matches, files), tr!(locale, "searching…")).into())
            }
            None => None,
        }
    }

    fn render_preview(&self, _: &mut Window, cx: &mut Context<Picker<Self>>) -> Option<AnyElement> {
        let (path, _) = self.preview_target()?;
        let Preview {
            doc,
            line,
            hit,
            current,
        } = if self.preview_loading.as_ref() == Some(&path) {
            self.preview_shown.clone()?
        } else {
            self.preview()?
        };
        let t = glint_theme::theme(cx);
        let first = line.saturating_sub(2);
        let last = (first + 9).min(doc.line_count());
        let lines = (first..last)
            .map(|ix| {
                let (text, spans) = doc.display_line(ix, 4, t);
                let text: String = text.chars().take(240).collect();
                let mut spans: Vec<_> = spans
                    .into_iter()
                    .filter(|(r, _)| r.end <= text.len())
                    .collect();
                if ix == line && !hit.is_empty() {
                    let raw = doc.line(ix);
                    let expanded = |byte: usize| {
                        let byte = byte.min(raw.len());
                        let chars = raw.get(..byte).map_or(0, |s| s.chars().count());
                        doc.expanded_byte_of_char(ix, chars, 4).min(text.len())
                    };
                    let marks: Vec<Range<usize>> = hit
                        .iter()
                        .map(|r| expanded(r.start)..expanded(r.end))
                        .filter(|r| r.start < r.end)
                        .collect();
                    spans = mark_ranges(spans, &marks, text.len(), t.editor.find_match);
                }
                CodeLine {
                    number: ix + 1,
                    text: text.into(),
                    spans,
                }
            })
            .collect();
        let current = current.then_some(line + 1);
        Some(CodePreview::new(lines, current).into_any_element())
    }

    fn breadcrumbs(&self) -> Vec<SharedString> {
        match self.preview_target() {
            Some((path, _)) => self
                .rel_display(&path)
                .split('/')
                .filter(|s| !s.is_empty())
                .map(|s| SharedString::from(s.to_string()))
                .collect(),
            None => Vec::new(),
        }
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        let locale = self.sources.locale;
        let mode = KeyHint::new("tab", tr!(locale, "mode"));
        let open = || KeyHint::new("enter", tr!(locale, "open"));
        let mut hints = if !self.has_actionable_rows() {
            vec![mode, KeyHint::new("escape", tr!(locale, "close"))]
        } else {
            match self.mode {
                PopupMode::GoTo | PopupMode::All if self.sources.root.is_none() => {
                    vec![open(), mode]
                }
                PopupMode::GoTo | PopupMode::All | PopupMode::Search => vec![
                    open(),
                    KeyHint::new("secondary-enter", tr!(locale, "split")),
                    mode,
                ],
                PopupMode::Actions => vec![KeyHint::new("enter", tr!(locale, "run")), mode],
                PopupMode::Tools => vec![open(), mode],
            }
        };
        // One mode alone (the Agents window's palette): Tab changes nothing, so it is not
        // offered.
        if self.sources.only.is_some() {
            hints.retain(|hint| hint.keystroke.as_ref() != "tab");
        }
        hints
    }

    fn backspace_on_empty(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) -> bool {
        // Backspace in an empty input returns to All, the tab the popup opens on
        // (fleet-ux-spec §3.2); a popup of one mode stays in it.
        if self.mode == PopupMode::All || self.sources.only.is_some() {
            return false;
        }
        cx.defer_in(window, |picker, window, cx| {
            picker.set_mode(PopupMode::All.index(), window, cx)
        });
        true
    }

    fn empty_text(&self) -> SharedString {
        let locale = self.sources.locale;
        // Nothing yet is not nothing found.
        if self.awaiting_files || self.search.awaiting {
            return SharedString::default();
        }
        match self.mode {
            PopupMode::GoTo | PopupMode::All if self.sources.root.is_none() => {
                let keys = self.keys_of("workbench.action.files.openFileFolder", "secondary-o");
                let platform = self
                    .sources
                    .platform
                    .unwrap_or(glint_theme::Platform::native());
                let key = glint_ui::format_keystroke(&keys, platform);
                tr!(
                    locale,
                    "No recent workspaces · open a folder with {key}",
                    key = key
                )
                .into()
            }
            PopupMode::GoTo if self.sources.index.is_none() => {
                tr!(locale, "Open a folder to go to its files").into()
            }
            PopupMode::GoTo | PopupMode::All => tr!(locale, "No matches").into(),
            PopupMode::Actions => tr!(locale, "No actions match").into(),
            PopupMode::Tools => tr!(locale, "No tools match").into(),
            PopupMode::Search if self.search.error.is_some() => {
                self.search.error.clone().unwrap_or_default().into()
            }
            PopupMode::Search if self.search.started.is_some() && self.search.summary.is_some() => {
                PopupMode::Search
                    .none_match(&self.search.pattern, locale)
                    .into()
            }
            PopupMode::Search if self.sources.root.is_none() => {
                tr!(locale, "Open a folder to search it").into()
            }
            PopupMode::Search => tr!(locale, "Type to search the project").into(),
        }
    }
}

/// Overlays `marks` (sorted byte ranges) as a background on highlight runs,
/// splitting runs at the mark boundaries so the result stays sorted and
/// non-overlapping.
fn mark_ranges(
    spans: Vec<(Range<usize>, gpui_kit::HighlightStyle)>,
    marks: &[Range<usize>],
    len: usize,
    background: gpui_kit::Hsla,
) -> Vec<(Range<usize>, gpui_kit::HighlightStyle)> {
    // Boundaries of every run and mark; each segment between two takes the run's
    // style (if any) plus the background when inside a mark.
    let mut cuts: Vec<usize> = vec![0, len];
    for (r, _) in &spans {
        cuts.extend([r.start, r.end]);
    }
    for r in marks {
        cuts.extend([r.start, r.end]);
    }
    cuts.retain(|c| *c <= len);
    cuts.sort_unstable();
    cuts.dedup();
    let mut out = Vec::new();
    for pair in cuts.windows(2) {
        let segment = pair[0]..pair[1];
        let run = spans
            .iter()
            .find(|(r, _)| r.start <= segment.start && segment.end <= r.end)
            .map(|(_, style)| *style);
        let marked = marks
            .iter()
            .any(|m| m.start <= segment.start && segment.end <= m.end);
        match (run, marked) {
            (Some(mut style), true) => {
                style.background_color = Some(background);
                out.push((segment, style));
            }
            (Some(style), false) => out.push((segment, style)),
            (None, true) => out.push((
                segment,
                gpui_kit::HighlightStyle {
                    background_color: Some(background),
                    ..Default::default()
                },
            )),
            (None, false) => {}
        }
    }
    out
}

impl CommandPopup {
    fn last_search_query(&self) -> Option<String> {
        (!self.search.pattern.is_empty()).then(|| self.search.pattern.clone())
    }
}

/// Builds the picker entity for `sources`, opening in `mode` with `query`.
pub fn build(
    sources: PopupSources,
    mode: PopupMode,
    query: &str,
    animate: bool,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) -> gpui_kit::Entity<Picker<CommandPopup>> {
    let query = query.to_string();
    cx.new(|cx| {
        let picker = Picker::new(CommandPopup::new(sources, mode), window, cx);
        let mut picker = if animate {
            picker
        } else {
            picker.without_animation()
        };
        if !query.is_empty() {
            picker.set_query(query, window, cx);
        }
        picker
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(label: &str, alias: Option<&str>) -> CommandEntry {
        CommandEntry {
            id: label.to_string().into(),
            label: label.to_string().into(),
            alias: alias.map(|a| a.to_string().into()),
            key: None,
            available: true,
        }
    }

    /// A command is found by its Russian or its English words; the letters are marked in the label
    /// that matched; «е» finds «ё» and «ё» finds «е»; a Russian category lists its commands first.
    #[test]
    fn actions_match_russian_and_english() {
        let commands = vec![
            entry("Файл: Сохранить", Some("File: Save")),
            entry("Файл: Сохранить все", Some("File: Save All")),
            entry("Правка: Отменить", Some("Edit: Undo")),
            entry("Агент: Claude", Some("Agent: Claude")),
            entry("Агент: Codex", Some("Agent: Codex")),
            entry("Справка: Ещё раз", Some("Help: Once More")),
        ];
        let first = |query: &str| {
            let found = command_matches(&commands, query);
            let best = found.first().unwrap_or_else(|| panic!("{query}: nothing"));
            (
                commands[best.ix].label.to_string(),
                best.ranges.clone(),
                best.alias_ranges.clone(),
            )
        };
        // English words: the row is found, the letters are the English alias's.
        let (label, ranges, alias) = first("save");
        assert_eq!(label, "Файл: Сохранить");
        assert!(ranges.is_empty(), "{ranges:?}");
        assert!(!alias.is_empty());
        assert!(
            alias.iter().all(|r| "File: Save".get(r.clone()).is_some()),
            "{alias:?}"
        );
        // Russian words: the letters are the Russian label's.
        let (label, ranges, alias) = first("сохр");
        assert_eq!(label, "Файл: Сохранить");
        assert!(alias.is_empty(), "{alias:?}");
        assert_eq!(
            ranges
                .iter()
                .map(|r| &"Файл: Сохранить"[r.clone()])
                .collect::<String>()
                .to_lowercase(),
            "сохр"
        );
        assert_eq!(first("файл: сохр").0, "Файл: Сохранить");
        assert_eq!(first("file: save").0, "Файл: Сохранить");
        // «е» and «ё» are one letter, both ways.
        assert_eq!(first("еще").0, "Справка: Ещё раз");
        assert_eq!(first("всё").0, "Файл: Сохранить все");
        // A Russian category with its colon, as an English one.
        assert_eq!(
            starts_with_folded("Агент: Claude", "агент:"),
            Some(0.."Агент:".len())
        );
        assert_eq!(starts_with_folded("Agent: Claude", "Agent:"), Some(0..6));
        assert_eq!(starts_with_folded("Файл: Сохранить", "агент:"), None);
    }

    #[test]
    fn a_hit_in_a_long_line_opens_at_its_place_in_the_line() {
        let hit = |range: Option<_>| glint_project::LineMatch {
            line: 4,
            text: "ab needle".into(),
            text_start: 1000,
            ranges: range.into_iter().collect(),
        };
        assert_eq!(hit_position(&hit(Some(3..9))), (4, 1003));
        assert_eq!(hit_position(&hit(None)), (4, 0));
    }

    /// English matching keeps the fuzzy matcher's order, ties included (shorter labels first): the
    /// Russian interface changes nothing for English.
    #[test]
    fn english_order_is_the_matchers() {
        let labels = [
            "View: Toggle Terminal",
            "Terminal: Clear",
            "Terminal: Focus Terminal",
            "Terminal: New Terminal",
            "File: Close Editor",
        ];
        let commands: Vec<CommandEntry> = labels.iter().map(|l| entry(l, None)).collect();
        for query in ["term", "te", "close", "t"] {
            let ours: Vec<&str> = command_matches(&commands, query)
                .iter()
                .map(|m| labels[m.ix])
                .collect();
            let theirs: Vec<String> = fuzzy_match_paths(labels, query, 100)
                .into_iter()
                .map(|m| m.path.to_string())
                .collect();
            assert_eq!(ours, theirs, "{query}");
        }
    }
    #[test]
    fn marks_split_highlight_runs() {
        let style = gpui_kit::HighlightStyle {
            font_weight: Some(gpui_kit::FontWeight::BOLD),
            ..Default::default()
        };
        let bg = gpui_kit::Hsla::default();
        let marks = [4..9, 20..20];
        let out = super::mark_ranges(vec![(0..6, style)], &marks[..1], 10, bg);
        let ranges: Vec<_> = out.iter().map(|(r, _)| r.clone()).collect();
        assert_eq!(ranges, [0..4, 4..6, 6..9]);
        assert!(out[0].1.background_color.is_none());
        assert_eq!(out[1].1.background_color, Some(bg));
        assert_eq!(out[1].1.font_weight, style.font_weight);
        assert_eq!(out[2].1.font_weight, None);
    }

    #[test]
    fn goto_prefixes() {
        assert_eq!(parse_goto(":42"), GoToQuery::Line(Some((42, None))));
        assert_eq!(parse_goto(":42:9"), GoToQuery::Line(Some((42, Some(9)))));
        assert_eq!(parse_goto(":"), GoToQuery::Line(None));
        assert_eq!(parse_goto(":0"), GoToQuery::Line(Some((1, None))));
        assert_eq!(parse_goto("@ main"), GoToQuery::FileSymbols("main".into()));
        assert_eq!(
            parse_goto("#Buf"),
            GoToQuery::WorkspaceSymbols("Buf".into())
        );
        assert_eq!(parse_goto(">term"), GoToQuery::Actions("term".into()));
        assert_eq!(parse_goto(" lib "), GoToQuery::Files("lib".into()));
        assert_eq!(parse_goto(":-1"), GoToQuery::Line(Some((-1, None))));
        assert_eq!(parse_goto("?"), GoToQuery::Help);
        assert_eq!(
            parse_goto("other.rs:3"),
            GoToQuery::FileAt {
                name: "other.rs".into(),
                line: 3,
                column: None
            }
        );
        assert_eq!(
            parse_goto("src/a.rs:3:9"),
            GoToQuery::FileAt {
                name: "src/a.rs".into(),
                line: 3,
                column: Some(9)
            }
        );
        assert_eq!(
            parse_goto("a.ts(12,5)"),
            GoToQuery::FileAt {
                name: "a.ts".into(),
                line: 12,
                column: Some(5)
            }
        );
        assert_eq!(parse_goto("lib.rs:"), GoToQuery::Files("lib.rs:".into()));
        assert_eq!(resolve_line(-1, Some(3)), 3);
        assert_eq!(resolve_line(-10, Some(3)), 1);
        assert_eq!(resolve_line(7, Some(3)), 7);
    }

    /// `@` alone lists a file's symbols as the file has them.
    #[allow(clippy::single_range_in_vec_init)]
    #[test]
    fn symbol_filtering_keeps_order_for_empty_queries() {
        let names = ["run", "main", "parse_args"];
        let entries = names.map(|name| OutlineEntry {
            name: name.into(),
            kind: glint_ui::SymbolKind::Function,
            line: 0,
            column: 0,
            depth: 0,
        });
        let found = |query: &str| -> Vec<(String, Vec<Range<usize>>)> {
            let symbols = filter_symbols(&entries, query).into_iter();
            symbols
                .map(|(entry, marks)| (entry.name.to_string(), marks))
                .collect()
        };
        assert_eq!(found(""), names.map(|name| (name.to_string(), vec![])));
        assert_eq!(found("pars"), [("parse_args".to_string(), vec![0..4])]);
    }

    #[test]
    fn name_ranges_shift_into_the_file_name() {
        // "src/lib.rs": name starts at 4.
        let expected: Vec<Range<usize>> = std::iter::once(0..2).collect();
        assert_eq!(name_ranges(&[0..1, 4..6], 4), expected);
        assert_eq!(name_ranges(std::slice::from_ref(&(2..6)), 4), expected);
        assert!(name_ranges(std::slice::from_ref(&(0..3)), 4).is_empty());
    }
}
