//! The Search tool: project-wide text search with results grouped by file,
//! streamed while the search runs and cancellable, plus replace-in-files with an
//! inline preview and a confirmation.
//!
//! ```ignore
//! use glint_tools::search::{SearchTool, SearchToolEvent};
//! let search = cx.new(|cx| SearchTool::new(window, cx));
//! search.update(cx, |s, cx| s.set_root(Some(project.root().into()), project.options().clone(), cx));
//! cx.subscribe(&search, |_, _, event: &SearchToolEvent, cx| match event {
//!     SearchToolEvent::OpenAt { path, range, preview } => { /* open and select */ }
//!     SearchToolEvent::FilesReplaced { paths, .. } => { /* reload these buffers */ }
//!     _ => {}
//! }).detach();
//! ```
//!
//! Replace All rewrites files on disk (atomically, one failure does not stop the
//! others). Files that have unsaved buffers (see [`SearchTool::set_buffers`])
//! are skipped and named in the error banner: save them first.
//!
//! Typing searches after a short pause (↵ searches at once); ↑ ↓ in the query move
//! through results and ↵ opens the selected match. Toggles: match case (⌥⌘C),
//! whole word (⌥⌘W), regular expression (⌥⌘R).

use glint_platform::num::saturate;
use glint_theme::Platform;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glint_kit::input::Input;
use glint_project::{
    FileMatches, LineMatch, ProjectOptions, SearchEvent, SearchHandle, SearchQuery, SearchSummary,
};
use glint_ui::picker::ToggleChip;
use glint_ui::{EmptyState, FileIcon, IconName, icon};
use gpui_kit::base::input::{self as kit_input, InputEvent, InputState};
use gpui_kit::{
    Action, AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle,
    Focusable, HighlightStyle, InteractiveElement, IntoElement, KeyBinding, ParentElement, Render,
    ScrollStrategy, SharedString, StatefulInteractiveElement, StrikethroughStyle, Styled,
    StyledText, Subscription, Task, TestSupportExt as _, UniformListScrollHandle, Window, div,
    prelude::FluentBuilder as _, px, uniform_list,
};

use crate::common::{TextPosition, TextRange};
use crate::dialog::ConfirmDialog;
use crate::list::{self, PAGE};
use crate::ui::{ErrorBanner, row_action, tool_root};

/// Key context of the Search tool.
pub const KEY_CONTEXT: &str = "Search";
/// GPUI key-context predicate the default bindings use (not inside a text field).
pub const BINDING_CONTEXT: &str = "Search && !Input";
const ROW: gpui_kit::Pixels = px(24.);
const DEBOUNCE: Duration = Duration::from_millis(180);
const BATCH_WINDOW: Duration = Duration::from_millis(16);
/// Characters of context kept before the first match on long lines.
const PREVIEW_LEAD: usize = 24;

gpui_kit::actions!(
    glint_search,
    [
        /// Toggle "match case" (`toggleSearchCaseSensitive`).
        ToggleCaseSensitive,
        /// Toggle "match whole word" (`toggleSearchWholeWord`).
        ToggleWholeWord,
        /// Toggle regular expressions (`toggleSearchRegex`).
        ToggleRegex,
        /// Show or hide the replace field (`workbench.action.replaceInFiles`).
        ToggleReplace,
        /// Replace every match, after confirmation (`search.action.replaceAll`).
        ReplaceAll,
        /// Stop the running search (`search.action.cancel`).
        CancelSearch,
        /// Clear query and results (`search.action.clearSearchResults`).
        ClearResults,
        /// Collapse every file group (`search.action.collapseSearchResults`).
        CollapseAllResults,
        /// Expand every file group (`search.action.expandSearchResults`).
        ExpandAllResults,
    ]
);

/// VS Code command ids handled by the Search tool (plus the shared `list.*` ids).
pub fn command_actions() -> Vec<(&'static str, Box<dyn Action>)> {
    let mut out: Vec<(&'static str, Box<dyn Action>)> = vec![
        ("toggleSearchCaseSensitive", Box::new(ToggleCaseSensitive)),
        ("toggleSearchWholeWord", Box::new(ToggleWholeWord)),
        ("toggleSearchRegex", Box::new(ToggleRegex)),
        ("workbench.action.replaceInFiles", Box::new(ToggleReplace)),
        ("search.action.replaceAll", Box::new(ReplaceAll)),
        ("search.action.cancel", Box::new(CancelSearch)),
        ("search.action.clearSearchResults", Box::new(ClearResults)),
        (
            "search.action.collapseSearchResults",
            Box::new(CollapseAllResults),
        ),
        (
            "search.action.expandSearchResults",
            Box::new(ExpandAllResults),
        ),
    ];
    out.extend(list::command_actions());
    out
}

/// Default key bindings, on `platform`, of the Search tool.
pub fn key_bindings(platform: Platform) -> Vec<KeyBinding> {
    let ctx = Some(KEY_CONTEXT);
    let mut out = list::key_bindings(BINDING_CONTEXT, platform);
    out.extend([
        KeyBinding::new(
            platform.pick("alt-cmd-c", "alt-c"),
            ToggleCaseSensitive,
            ctx,
        ),
        KeyBinding::new(platform.pick("alt-cmd-w", "alt-w"), ToggleWholeWord, ctx),
        KeyBinding::new(platform.pick("alt-cmd-r", "alt-r"), ToggleRegex, ctx),
        KeyBinding::new(
            platform.pick("alt-cmd-enter", "ctrl-alt-enter"),
            ReplaceAll,
            ctx,
        ),
        KeyBinding::new(platform.pick("cmd-.", "ctrl-."), CancelSearch, ctx),
    ]);
    out
}

/// Events emitted by [`SearchTool`]. Paths are absolute.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchToolEvent {
    /// Open `path` and select `range` (a single click asks for a preview tab).
    OpenAt {
        /// The file.
        path: PathBuf,
        /// The match.
        range: TextRange,
        /// Open as a preview tab.
        preview: bool,
    },
    /// Replace-in-files rewrote these files on disk (reload their buffers).
    FilesReplaced {
        /// The rewritten files.
        paths: Vec<PathBuf>,
        /// Number of replaced matches.
        replacements: usize,
    },
    /// An operation failed (also shown in the tool).
    Error {
        /// What went wrong.
        message: String,
    },
}

/// Search toggles and filters, independent of the query text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchOptions {
    /// Match case.
    pub case_sensitive: bool,
    /// Whole words only.
    pub whole_word: bool,
    /// Regular expression.
    pub regex: bool,
}

/// Results of one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileResult {
    /// Root-relative path.
    pub path: PathBuf,
    /// Matching lines in order.
    pub lines: Vec<LineMatch>,
    /// Folded in the list.
    pub collapsed: bool,
}

impl FileResult {
    /// Number of matched ranges.
    pub fn match_count(&self) -> usize {
        self.lines.iter().map(|l| l.ranges.len()).sum()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    File(usize),
    Line(usize, usize),
}

struct ReplacePlan {
    files: usize,
    matches: usize,
    replacement: String,
}

/// The Search tool view. See the [module docs](self).
pub struct SearchTool {
    focus_handle: FocusHandle,
    root: Option<PathBuf>,
    project_options: ProjectOptions,
    buffers: HashMap<PathBuf, Arc<str>>,
    query_input: Entity<InputState>,
    replace_input: Entity<InputState>,
    include_input: Entity<InputState>,
    exclude_input: Entity<InputState>,
    options: SearchOptions,
    show_replace: bool,
    show_filters: bool,
    results: Vec<FileResult>,
    rows: Vec<Row>,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
    running: bool,
    summary: Option<SearchSummary>,
    started: Option<Instant>,
    error: Option<SharedString>,
    confirm: Option<ReplacePlan>,
    generation: u64,
    handle: Option<SearchHandle>,
    search_task: Option<Task<()>>,
    debounce_task: Option<Task<()>>,
    replace_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SearchToolEvent> for SearchTool {}

impl Focusable for SearchTool {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SearchTool {
    /// A Search tool without a root (shows "Open a folder").
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(glint_l10n::tr!(glint_ui::locale(cx), "Search"))
        });
        let replace_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(glint_l10n::tr!(glint_ui::locale(cx), "Replace"))
        });
        let include_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(glint_l10n::tr!(
                glint_ui::locale(cx),
                "Files to include, e.g. src/**"
            ))
        });
        let exclude_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(glint_l10n::tr!(
                glint_ui::locale(cx),
                "Files to exclude, e.g. *.lock"
            ))
        });
        let mut subscriptions = Vec::new();
        for (input, live) in [
            (&query_input, true),
            (&include_input, true),
            (&exclude_input, true),
            (&replace_input, false),
        ] {
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                move |this, _, event: &InputEvent, _window, cx| match event {
                    InputEvent::Change if live => this.schedule_search(cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ));
        }
        Self {
            focus_handle: cx.focus_handle(),
            root: None,
            project_options: ProjectOptions::default(),
            buffers: HashMap::new(),
            query_input,
            replace_input,
            include_input,
            exclude_input,
            options: SearchOptions::default(),
            show_replace: false,
            show_filters: false,
            results: Vec::new(),
            rows: Vec::new(),
            selected: None,
            scroll: UniformListScrollHandle::new(),
            running: false,
            summary: None,
            started: None,
            error: None,
            confirm: None,
            generation: 0,
            handle: None,
            search_task: None,
            debounce_task: None,
            replace_task: None,
            _subscriptions: subscriptions,
        }
    }

    /// The folder to search (and its filtering options), or `None` to show the
    /// "open a folder" state.
    pub fn set_root(
        &mut self,
        root: Option<PathBuf>,
        options: ProjectOptions,
        cx: &mut Context<Self>,
    ) {
        self.root = root;
        self.project_options = options;
        self.clear_results(cx);
        self.search_now(cx);
    }

    /// Unsaved buffer contents searched instead of the files on disk.
    pub fn set_buffers(&mut self, buffers: HashMap<PathBuf, Arc<str>>) {
        self.buffers = buffers;
    }

    /// Replaces the query text and searches.
    pub fn set_query(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.query_input
            .update(cx, |state, cx| state.set_value(text, window, cx));
        self.search_now(cx);
    }

    /// Replaces the replacement text (and shows the replace field).
    pub fn set_replacement(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.show_replace = true;
        self.replace_input
            .update(cx, |state, cx| state.set_value(text, window, cx));
        cx.notify();
    }

    /// Replaces the toggles and searches.
    pub fn set_options(&mut self, options: SearchOptions, cx: &mut Context<Self>) {
        self.options = options;
        self.search_now(cx);
    }

    /// The toggles.
    pub fn options(&self) -> &SearchOptions {
        &self.options
    }

    /// Focuses the query field and selects its text (⇧⌘F).
    pub fn focus_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query_input.update(cx, |state, cx| {
            state.select_all(window, cx);
            state.focus(window, cx);
        });
    }

    /// Results so far, sorted by path.
    pub fn results(&self) -> &[FileResult] {
        &self.results
    }

    /// Whether a search is running.
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// The summary of the last finished search.
    pub fn summary(&self) -> Option<&SearchSummary> {
        self.summary.as_ref()
    }

    /// The error shown (an invalid pattern or glob, a failed replace).
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Total matched ranges so far.
    pub fn match_count(&self) -> usize {
        self.results.iter().map(FileResult::match_count).sum()
    }

    // ----- searching -----

    fn query(&self, cx: &App) -> Option<SearchQuery> {
        let pattern = self.query_input.read(cx).value().to_string();
        if pattern.is_empty() {
            return None;
        }
        let globs = |input: &Entity<InputState>| -> Vec<String> {
            input
                .read(cx)
                .value()
                .split(',')
                .map(str::trim)
                .filter(|g| !g.is_empty())
                .map(str::to_owned)
                .collect()
        };
        let mut query = SearchQuery::new(pattern);
        query.case_sensitive = self.options.case_sensitive;
        query.whole_word = self.options.whole_word;
        query.regex = self.options.regex;
        query.include = globs(&self.include_input);
        query.exclude = globs(&self.exclude_input);
        query.buffers = self.buffers.clone();
        Some(query)
    }

    fn schedule_search(&mut self, cx: &mut Context<Self>) {
        let generation = self.generation;
        self.debounce_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.search_now(cx);
                }
            })
            .ok();
        }));
    }

    /// Cancels the running search (if any) and starts a new one with the current
    /// query, toggles and filters. Results stream into the list.
    pub fn search_now(&mut self, cx: &mut Context<Self>) {
        self.debounce_task = None;
        self.cancel(cx);
        self.generation += 1;
        self.clear_results(cx);
        let (Some(root), Some(query)) = (self.root.clone(), self.query(cx)) else {
            return;
        };
        let handle = match glint_project::search(&root, &self.project_options, query) {
            Ok(handle) => handle,
            Err(err) => {
                self.error = Some(err.to_string().into());
                cx.notify();
                return;
            }
        };
        let events = handle.events().clone();
        self.handle = Some(handle);
        self.running = true;
        self.started = Some(Instant::now());
        let generation = self.generation;
        self.search_task = Some(cx.spawn(async move |this, cx| {
            loop {
                let rx = events.clone();
                let batch: Vec<SearchEvent> = cx
                    .background_spawn(async move {
                        let mut batch = Vec::new();
                        let Ok(first) = rx.recv() else {
                            return batch;
                        };
                        batch.push(first);
                        let deadline = Instant::now() + BATCH_WINDOW;
                        while batch.len() < 512 {
                            match rx.recv_deadline(deadline) {
                                Ok(event) => batch.push(event),
                                Err(_) => break,
                            }
                        }
                        batch
                    })
                    .await;
                let done = batch.is_empty()
                    || batch
                        .iter()
                        .any(|event| matches!(event, SearchEvent::Finished(_)));
                let alive = this
                    .update(cx, |this, cx| this.apply_batch(generation, batch, cx))
                    .is_ok();
                if done || !alive {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn apply_batch(&mut self, generation: u64, batch: Vec<SearchEvent>, cx: &mut Context<Self>) {
        if generation != self.generation {
            return;
        }
        let selected_key = self.selected.and_then(|ix| self.rows.get(ix).copied());
        let selected_path = selected_key.and_then(|row| match row {
            Row::File(f) | Row::Line(f, _) => self.results.get(f).map(|r| r.path.clone()),
        });
        let mut finished = None;
        for event in batch {
            match event {
                SearchEvent::File(file) => self.insert_file(file),
                SearchEvent::Finished(summary) => finished = Some(summary),
            }
        }
        if let Some(summary) = finished {
            self.running = false;
            self.handle = None;
            self.summary = Some(summary);
        } else if self.handle.is_none() {
            self.running = false;
        }
        self.rebuild_rows();
        // Keep the selected row selected while results are inserted above it.
        if let (Some(path), Some(old)) = (selected_path, selected_key) {
            let file_ix = self.results.iter().position(|r| r.path == path);
            self.selected = file_ix.and_then(|f| {
                let row = match old {
                    Row::File(_) => Row::File(f),
                    Row::Line(_, l) => Row::Line(f, l),
                };
                self.rows.iter().position(|r| *r == row)
            });
        }
        cx.notify();
    }

    fn insert_file(&mut self, file: FileMatches) {
        let at = self
            .results
            .binary_search_by(|r| r.path.cmp(&file.path))
            .unwrap_or_else(|ix| ix);
        self.results.insert(
            at,
            FileResult {
                path: file.path,
                lines: file.lines,
                collapsed: false,
            },
        );
    }

    /// Stops the running search; results found so far stay.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.handle.take() {
            handle.cancel();
        }
        if self.running {
            self.running = false;
            self.generation += 1;
            self.search_task = None;
            if let Some(summary) = self.summary.as_mut() {
                summary.cancelled = true;
            } else {
                self.summary = Some(SearchSummary {
                    files_matched: self.results.len(),
                    matches: self.match_count(),
                    cancelled: true,
                    ..Default::default()
                });
            }
            cx.notify();
        }
    }

    fn clear_results(&mut self, cx: &mut Context<Self>) {
        self.results.clear();
        self.rows.clear();
        self.selected = None;
        self.summary = None;
        self.error = None;
        self.confirm = None;
        cx.notify();
    }

    fn rebuild_rows(&mut self) {
        self.rows.clear();
        for (f, file) in self.results.iter().enumerate() {
            self.rows.push(Row::File(f));
            if !file.collapsed {
                self.rows
                    .extend((0..file.lines.len()).map(|l| Row::Line(f, l)));
            }
        }
    }

    fn set_all_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        for file in &mut self.results {
            file.collapsed = collapsed;
        }
        self.selected = None;
        self.rebuild_rows();
        cx.notify();
    }

    fn toggle_file(&mut self, f: usize, cx: &mut Context<Self>) {
        if let Some(file) = self.results.get_mut(f) {
            file.collapsed = !file.collapsed;
        }
        self.rebuild_rows();
        self.selected = self.rows.iter().position(|r| *r == Row::File(f));
        cx.notify();
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(ix) = list::step(self.selected, delta, self.rows.len()) {
            self.selected = Some(ix);
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn activate(&mut self, ix: usize, preview: bool, cx: &mut Context<Self>) {
        match self.rows.get(ix).copied() {
            Some(Row::File(f)) => self.toggle_file(f, cx),
            Some(Row::Line(f, l)) => {
                let (Some(root), Some(file)) = (self.root.as_ref(), self.results.get(f)) else {
                    return;
                };
                let Some(line) = file.lines.get(l) else {
                    return;
                };
                let range = line.ranges.first().cloned().unwrap_or(0..0);
                let start = saturate::<u32>(line.text_start + range.start);
                let end = saturate::<u32>(line.text_start + range.end);
                cx.emit(SearchToolEvent::OpenAt {
                    path: root.join(&file.path),
                    range: TextPosition::new(line.line, start)..TextPosition::new(line.line, end),
                    preview,
                });
            }
            None => {}
        }
    }

    // ----- replace -----

    fn replacement(&self, cx: &App) -> String {
        self.replace_input.read(cx).value().to_string()
    }

    /// Asks to replace every match (shows the confirmation).
    pub fn request_replace_all(&mut self, cx: &mut Context<Self>) {
        if self.results.is_empty() || self.running {
            return;
        }
        self.show_replace = true;
        self.confirm = Some(ReplacePlan {
            files: self.results.len(),
            matches: self.match_count(),
            replacement: self.replacement(cx),
        });
        cx.notify();
    }

    /// Replaces every match of the current query in the files of the results, on a
    /// background thread, then searches again.
    pub fn replace_all(&mut self, cx: &mut Context<Self>) {
        self.confirm = None;
        let (Some(root), Some(query)) = (self.root.clone(), self.query(cx)) else {
            return;
        };
        let replacement = self.replacement(cx);
        // Files with unsaved changes are searched in their buffer, not on disk:
        // rewriting the disk file would clobber (or be clobbered by) the buffer.
        let unsaved = |rel: &Path| {
            self.buffers
                .keys()
                .any(|p| p == rel || p.strip_prefix(&root).is_ok_and(|p| p == rel))
        };
        let (dirty, clean): (Vec<&FileResult>, Vec<&FileResult>) =
            self.results.iter().partition(|r| unsaved(&r.path));
        let skipped: Vec<String> = dirty.iter().map(|r| r.path.display().to_string()).collect();
        let paths: Vec<PathBuf> = clean.iter().map(|r| root.join(&r.path)).collect();
        self.replace_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { replace_in_files(&query, &replacement, &paths) })
                .await;
            this.update(cx, |this, cx| {
                let mut problems = Vec::new();
                match result {
                    Ok(report) => {
                        if !report.paths.is_empty() {
                            cx.emit(SearchToolEvent::FilesReplaced {
                                paths: report.paths,
                                replacements: report.replacements,
                            });
                        }
                        problems.extend(report.failures);
                    }
                    Err(error) => problems.push(error.to_string()),
                }
                if !skipped.is_empty() {
                    problems.push(format!(
                        "Not replaced in {} (unsaved changes; save first)",
                        skipped.join(", ")
                    ));
                }
                // `search_now` clears the error, so set it afterwards.
                this.search_now(cx);
                if !problems.is_empty() {
                    let message = problems.join("\n");
                    this.error = Some(message.clone().into());
                    cx.emit(SearchToolEvent::Error { message });
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    // ----- rendering -----

    fn status_text(&self) -> String {
        let matches = self.match_count();
        let files = self.results.len();
        let plural = |n: usize, one: &str, many: &str| {
            if n == 1 {
                format!("{n} {one}")
            } else {
                format!("{n} {many}")
            }
        };
        if self.running {
            return format!(
                "Searching… {} in {}",
                plural(matches, "result", "results"),
                plural(files, "file", "files")
            );
        }
        match &self.summary {
            None => String::new(),
            Some(_) if matches == 0 => "No results".to_string(),
            Some(summary) => {
                let mut text = format!(
                    "{} in {}",
                    plural(matches, "result", "results"),
                    plural(files, "file", "files")
                );
                if summary.cancelled {
                    text.push_str(" · stopped");
                } else if summary.truncated {
                    text.push_str(" · limit reached");
                }
                text
            }
        }
    }

    fn render_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let selected = self.selected == Some(ix);
        let hover = t.surface.hover;
        let base = div()
            .id(("search-row", ix))
            .test_support()
            .flex()
            .items_center()
            .gap(px(6.))
            .h(ROW)
            .w_full()
            .px(px(8.))
            .rounded(t.radius.sm)
            .whitespace_nowrap()
            .overflow_hidden()
            .cursor_pointer()
            .map(|this| {
                if selected {
                    crate::ui::selected_row(this, &t)
                } else {
                    this.hover(move |s| s.bg(hover))
                }
            })
            .on_click(
                cx.listener(move |this, event: &gpui_kit::ClickEvent, _, cx| {
                    this.selected = Some(ix);
                    let preview = event.click_count() < 2;
                    this.activate(ix, preview, cx);
                    cx.notify();
                }),
            );
        let row = match self.rows.get(ix).copied() {
            Some(Row::File(f)) => {
                let Some(file) = self.results.get(f) else {
                    return div().into_any_element();
                };
                let name = file
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let dir = file
                    .path
                    .parent()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                base.child(icon(
                    if file.collapsed {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    },
                    px(12.),
                    t.text.faint,
                ))
                .child(FileIcon::for_path(&name))
                // The name, then its folder, which gives way first; a name
                // wider than the panel ends in "…" before the count.
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap(px(6.))
                        .overflow_hidden()
                        .child(
                            div()
                                .debug_selector(|| "search-file-name".into())
                                .flex_none()
                                .max_w_full()
                                .truncate()
                                .text_color(t.text.primary)
                                .child(name),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(t.font.ui_size_sm)
                                .text_color(t.text.faint)
                                .child(dir),
                        ),
                )
                .child(glint_ui::count_tag(file.match_count()))
            }
            Some(Row::Line(f, l)) => {
                let Some(line) = self.results.get(f).and_then(|r| r.lines.get(l)) else {
                    return div().into_any_element();
                };
                let replacement = (self.show_replace && !self.replacement(cx).is_empty())
                    .then(|| self.replacement(cx));
                base.pl(px(30.))
                    .child(
                        div()
                            .flex_none()
                            .min_w(px(24.))
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.faint)
                            .child((line.line + 1).to_string()),
                    )
                    // Ends in "…" inside the panel, never cut mid-letter.
                    .child(
                        div()
                            .debug_selector(|| "search-line".into())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(t.text.secondary)
                            .child(match_preview(line, replacement.as_deref(), &t)),
                    )
            }
            None => return div().into_any_element(),
        };
        row.into_any_element()
    }

    fn render_inputs(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let toggles = div()
            .flex()
            .items_center()
            .gap(px(1.))
            .child(
                ToggleChip::new("search-case", "Aa", self.options.case_sensitive).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.options.case_sensitive = !this.options.case_sensitive;
                        this.search_now(cx);
                    }),
                ),
            )
            .child(
                ToggleChip::new("search-word", "W", self.options.whole_word).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.options.whole_word = !this.options.whole_word;
                        this.search_now(cx);
                    },
                )),
            )
            .child(
                ToggleChip::new("search-regex", ".*", self.options.regex).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.options.regex = !this.options.regex;
                        this.search_now(cx);
                    },
                )),
            );
        let can_replace = !self.results.is_empty() && !self.running;
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(6.))
            .px(px(10.))
            .pt(px(2.))
            .pb(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        glint_ui::IconButton::new(
                            "search-toggle-replace",
                            if self.show_replace {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            },
                        )
                        .size(glint_ui::IconButtonSize::Small)
                        .tooltip("Toggle Replace")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_replace = !this.show_replace;
                            cx.notify();
                        })),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.query_input)
                                .prefix(icon(IconName::Search, px(14.), t.text.faint))
                                .suffix(toggles),
                        ),
                    ),
            )
            .when(self.show_replace, |this| {
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .pl(px(24.))
                        .child(div().flex_1().min_w_0().child(
                            Input::new(&self.replace_input).prefix(icon(
                                IconName::Replace,
                                px(14.),
                                t.text.faint,
                            )),
                        ))
                        .child(
                            row_action(
                                "search-replace-all",
                                IconName::ReplaceAll,
                                "Replace All",
                                cx.listener(|this, _, _, cx| this.request_replace_all(cx)),
                            )
                            .disabled(!can_replace),
                        ),
                )
            })
            .when(self.show_filters, |this| {
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .pl(px(24.))
                        .child(Input::new(&self.include_input))
                        .child(Input::new(&self.exclude_input)),
                )
            })
            .into_any_element()
    }

    fn render_status(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let text = self.status_text();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .h(px(26.))
            .pl(px(14.))
            .pr(px(8.))
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.faint)
            .child(div().flex_1().min_w_0().truncate().child(text))
            .when(self.running, |this| {
                this.child(row_action(
                    "search-stop",
                    IconName::Square,
                    "Stop Search",
                    cx.listener(|this, _, _, cx| this.cancel(cx)),
                ))
            })
            .child(
                row_action(
                    "search-filters",
                    IconName::Ellipsis,
                    "Toggle Search Details",
                    cx.listener(|this, _, _, cx| {
                        this.show_filters = !this.show_filters;
                        cx.notify();
                    }),
                )
                .toggled(self.show_filters),
            )
            .when(!self.results.is_empty(), |this| {
                this.child(row_action(
                    "search-collapse",
                    IconName::ChevronsDownUp,
                    "Collapse All",
                    cx.listener(|this, _, _, cx| this.set_all_collapsed(true, cx)),
                ))
                .child(row_action(
                    "search-clear",
                    IconName::X,
                    "Clear Search Results",
                    cx.listener(|this, _, window, cx| {
                        this.query_input
                            .update(cx, |state, cx| state.set_value("", window, cx));
                        this.search_now(cx);
                    }),
                ))
            })
            .into_any_element()
    }
}

/// How a span of a match preview is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewSpan {
    /// A match.
    Match,
    /// A match that the replacement removes (struck out, deleted tint).
    Removed,
    /// The replacement text (added tint).
    Inserted,
}

/// The text of a match row: leading whitespace trimmed, long prefixes cut (with
/// `…`) to keep the first match visible, and the highlighted spans. With a
/// `replacement`, each match is followed by the replacement text.
pub fn preview_text(
    line: &LineMatch,
    replacement: Option<&str>,
) -> (String, Vec<(Range<usize>, PreviewSpan)>) {
    let text = line.text.as_str();
    let first = line.ranges.first().map_or(0, |r| r.start.min(text.len()));
    let first = (0..=first)
        .rev()
        .find(|&ix| text.is_char_boundary(ix))
        .unwrap_or(0);
    let trimmed = text.len() - text.trim_start().len();
    let mut start = trimmed.min(first);
    let mut out = String::new();
    if text[start..first].chars().count() > PREVIEW_LEAD {
        start = text[..first]
            .char_indices()
            .rev()
            .nth(PREVIEW_LEAD - 1)
            .map_or(start, |(ix, _)| ix);
        out.push('…');
    }
    let mut spans = Vec::new();
    let mut cursor = start;
    for range in &line.ranges {
        let range = range.start.max(start).min(text.len())..range.end.min(text.len());
        if range.start < cursor
            || range.start >= range.end
            || !text.is_char_boundary(range.start)
            || !text.is_char_boundary(range.end)
        {
            continue;
        }
        out.push_str(&text[cursor..range.start]);
        let at = out.len();
        out.push_str(&text[range.clone()]);
        match replacement {
            Some(new) => {
                spans.push((at..out.len(), PreviewSpan::Removed));
                if !new.is_empty() {
                    let at = out.len();
                    out.push_str(new);
                    spans.push((at..out.len(), PreviewSpan::Inserted));
                }
            }
            None => spans.push((at..out.len(), PreviewSpan::Match)),
        }
        cursor = range.end;
    }
    out.push_str(&text[cursor.min(text.len())..]);
    (out, spans)
}

fn match_preview(
    line: &LineMatch,
    replacement: Option<&str>,
    t: &glint_theme::Theme,
) -> StyledText {
    let (text, spans) = preview_text(line, replacement);
    let style = |span: PreviewSpan| match span {
        // Same amber as the editor's find matches (never an emerald fill).
        PreviewSpan::Match => HighlightStyle {
            color: Some(t.text.primary),
            background_color: Some(t.editor.find_match),
            ..Default::default()
        },
        PreviewSpan::Removed => HighlightStyle {
            color: Some(t.text.muted),
            background_color: Some(t.editor.diff_deleted_word),
            strikethrough: Some(StrikethroughStyle {
                thickness: px(1.),
                color: Some(t.text.muted),
            }),
            ..Default::default()
        },
        PreviewSpan::Inserted => HighlightStyle {
            color: Some(t.text.primary),
            background_color: Some(t.editor.diff_added_word),
            ..Default::default()
        },
    };
    StyledText::new(text).with_highlights(spans.into_iter().map(|(r, s)| (r, style(s))))
}

/// What [`replace_in_files`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReplaceReport {
    /// The rewritten files.
    pub paths: Vec<PathBuf>,
    /// Number of replaced matches.
    pub replacements: usize,
    /// One message per file that could not be read or written (the others are
    /// still rewritten, and reported in `paths`).
    pub failures: Vec<String>,
}

/// Rewrites `paths` with every match of `query` replaced (`$1` expands captures
/// in regex mode). Files are written atomically; a file that fails does not
/// stop the others. Fails only for an invalid pattern.
pub fn replace_in_files(
    query: &SearchQuery,
    replacement: &str,
    paths: &[PathBuf],
) -> anyhow::Result<ReplaceReport> {
    let regex = query.compile()?;
    let mut report = ReplaceReport::default();
    for path in paths {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) => {
                report.failures.push(format!("{}: {e}", path.display()));
                continue;
            }
        };
        let count = regex.find_iter(&bytes).count();
        if count == 0 {
            continue;
        }
        let new = if query.regex {
            regex.replace_all(&bytes, replacement.as_bytes())
        } else {
            regex.replace_all(&bytes, regex::bytes::NoExpand(replacement.as_bytes()))
        };
        // Shared with the rest of the project layer: follows a symlinked result to its
        // target and never opens a pre-existing (planted) temporary file.
        match glint_project::fs_ops::write_atomic(path, &new) {
            Ok(()) => {
                report.paths.push(path.clone());
                report.replacements += count;
            }
            Err(e) => report.failures.push(format!("{}: {e}", path.display())),
        }
    }
    Ok(report)
}

impl Render for SearchTool {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let root = tool_root(&t)
            .id("search-tool")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle);
        if self.root.is_none() {
            return root
                .child(
                    EmptyState::new("No folder open")
                        .icon(IconName::Search)
                        .description("Open a folder to search its files."),
                )
                .into_any_element();
        }
        let query_empty = self.query_input.read(cx).value().is_empty();
        let count = self.rows.len();
        let body = if query_empty {
            EmptyState::new("Search in files")
                .description("Results stream in as you type.")
                .hint(
                    "Match case",
                    &crate::ui::command_keys_or("toggleSearchCaseSensitive", "alt-secondary-c", cx),
                )
                .hint(
                    "Whole word",
                    &crate::ui::command_keys_or("toggleSearchWholeWord", "alt-secondary-w", cx),
                )
                .hint(
                    "Regular expression",
                    &crate::ui::command_keys_or("toggleSearchRegex", "alt-secondary-r", cx),
                )
                .into_any_element()
        } else {
            uniform_list(
                "search-rows",
                count,
                cx.processor(|this, range: Range<usize>, _window, cx| {
                    range
                        .map(|ix| div().w_full().px(px(6.)).child(this.render_row(ix, cx)))
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .pb(px(8.))
            .size_full()
            .into_any_element()
        };
        let keyboard = crate::dialog::keyboard_while_asking(
            self.confirm.is_some(),
            &self.focus_handle,
            window,
            cx,
        );
        let confirm = self.confirm.as_ref().map(|plan| {
            let with = if plan.replacement.is_empty() {
                "nothing (delete them)".to_string()
            } else {
                format!("'{}'", plan.replacement)
            };
            ConfirmDialog::new(
                &keyboard,
                format!(
                    "Replace {} {} in {} {}?",
                    plan.matches,
                    if plan.matches == 1 {
                        "match"
                    } else {
                        "matches"
                    },
                    plan.files,
                    if plan.files == 1 { "file" } else { "files" }
                ),
                "Replace All",
            )
            .detail(format!(
                "Matches are replaced with {with} and saved to disk."
            ))
            .on_confirm(cx.listener(|this, _, _, cx| this.replace_all(cx)))
            .on_cancel(cx.listener(|this, _, _, cx| {
                this.confirm = None;
                cx.notify();
            }))
        });

        root.on_action(cx.listener(|this, _: &list::SelectNext, _, cx| this.move_selection(1, cx)))
            .on_action(
                cx.listener(|this, _: &list::SelectPrevious, _, cx| this.move_selection(-1, cx)),
            )
            .on_action(
                cx.listener(|this, _: &list::SelectPageDown, _, cx| this.move_selection(PAGE, cx)),
            )
            .on_action(
                cx.listener(|this, _: &list::SelectPageUp, _, cx| this.move_selection(-PAGE, cx)),
            )
            .on_action(cx.listener(|this, _: &list::SelectFirst, _, cx| {
                this.selected = None;
                this.move_selection(1, cx)
            }))
            .on_action(cx.listener(|this, _: &list::SelectLast, _, cx| {
                this.selected = None;
                this.move_selection(-1, cx)
            }))
            .on_action(cx.listener(|this, _: &list::OpenSelected, _, cx| {
                if this.confirm.is_some() {
                    this.replace_all(cx);
                } else if let Some(ix) = this.selected {
                    this.activate(ix, false, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &list::PreviewSelected, _, cx| {
                if let Some(ix) = this.selected {
                    this.activate(ix, true, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &list::ExpandSelected, _, cx| {
                if let Some(Row::File(f)) = this.selected.and_then(|ix| this.rows.get(ix).copied())
                    && this.results.get(f).is_some_and(|r| r.collapsed)
                {
                    this.toggle_file(f, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &list::CollapseSelected, _, cx| {
                match this.selected.and_then(|ix| this.rows.get(ix).copied()) {
                    Some(Row::File(f)) if !this.results.get(f).is_some_and(|r| r.collapsed) => {
                        this.toggle_file(f, cx)
                    }
                    Some(Row::Line(f, _)) => {
                        this.selected = this.rows.iter().position(|r| *r == Row::File(f));
                        cx.notify();
                    }
                    _ => {}
                }
            }))
            .on_action(cx.listener(|this, _: &list::Cancel, _, cx| {
                if this.confirm.take().is_some() {
                    cx.notify();
                } else if this.is_running() {
                    this.cancel(cx);
                } else {
                    // Nothing to cancel: Esc goes on to the shell (back to the editor).
                    cx.propagate();
                }
            }))
            // While the query (or another field) has focus, ↑ ↓ ↵ drive the results.
            .capture_action(cx.listener(|this, _: &kit_input::MoveDown, _, cx| {
                if !this.rows.is_empty() {
                    this.move_selection(1, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &kit_input::MoveUp, _, cx| {
                if !this.rows.is_empty() {
                    this.move_selection(-1, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, action: &kit_input::Enter, _, cx| {
                if this.confirm.is_some() {
                    this.replace_all(cx);
                } else if let Some(ix) = this.selected {
                    this.activate(ix, !action.secondary, cx);
                } else {
                    this.search_now(cx);
                }
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &kit_input::Escape, _, cx| {
                if this.confirm.take().is_some() || this.running {
                    this.cancel(cx);
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleCaseSensitive, _, cx| {
                this.options.case_sensitive = !this.options.case_sensitive;
                this.search_now(cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleWholeWord, _, cx| {
                this.options.whole_word = !this.options.whole_word;
                this.search_now(cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleRegex, _, cx| {
                this.options.regex = !this.options.regex;
                this.search_now(cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleReplace, _, cx| {
                this.show_replace = !this.show_replace;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ReplaceAll, _, cx| this.request_replace_all(cx)))
            .on_action(cx.listener(|this, _: &CancelSearch, _, cx| this.cancel(cx)))
            .on_action(cx.listener(|this, _: &ClearResults, window, cx| {
                this.query_input
                    .update(cx, |state, cx| state.set_value("", window, cx));
                this.search_now(cx);
            }))
            .on_action(
                cx.listener(|this, _: &CollapseAllResults, _, cx| this.set_all_collapsed(true, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ExpandAllResults, _, cx| this.set_all_collapsed(false, cx)),
            )
            .child(self.render_inputs(cx))
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    ErrorBanner::new(error).on_dismiss(cx.listener(|this, _, _, cx| {
                        this.error = None;
                        cx.notify();
                    })),
                )
            })
            .when(!query_empty, |this| this.child(self.render_status(cx)))
            .child(div().flex_1().min_h_0().child(body))
            .children(confirm)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line as the search finds it, its matches between « and ».
    fn found(marked: &str) -> LineMatch {
        let mut line = LineMatch {
            line: 0,
            text: String::new(),
            text_start: 0,
            ranges: Vec::new(),
        };
        for part in marked.split_inclusive(['«', '»']) {
            let start = line.text.len();
            line.text.push_str(part.trim_end_matches(['«', '»']));
            if part.ends_with('»') {
                line.ranges.push(start..line.text.len());
            }
        }
        line
    }

    /// What the list shows of it: a match in «», what goes in [], what comes in {}.
    fn shown(line: &LineMatch, replacement: Option<&str>) -> String {
        let (mut text, spans) = preview_text(line, replacement);
        for (range, span) in spans.into_iter().rev() {
            let (open, close) = match span {
                PreviewSpan::Match => ('«', '»'),
                PreviewSpan::Removed => ('[', ']'),
                PreviewSpan::Inserted => ('{', '}'),
            };
            text.insert(range.end, close);
            text.insert(range.start, open);
        }
        text
    }

    /// The match is in sight: a line starts after its indent, a long one a little before its
    /// first match. What replaces it stands beside it.
    #[test]
    fn a_match_row_shows_the_match_and_its_replacement() {
        for (line, replacement, row) in [
            ("    let «needle» = 1;", None, "let «needle» = 1;"),
            ("a «foo» b «foo»", Some("bar"), "a [foo]{bar} b [foo]{bar}"),
            ("a «foo»", Some(""), "a [foo]"),
            (
                "let abcdefghijklmnopqrstuvwxyz = «needle» tail",
                None,
                "…fghijklmnopqrstuvwxyz = «needle» tail",
            ),
        ] {
            assert_eq!(shown(&found(line), replacement), row);
        }
        // Ranges of a text that has changed since: past its end, inside a letter, backwards.
        let mut stale = found("héllo");
        #[allow(clippy::reversed_empty_ranges)]
        stale.ranges.extend([2..3, 9..12, 3..1]);
        assert_eq!(shown(&stale, None), "héllo");
    }
}
