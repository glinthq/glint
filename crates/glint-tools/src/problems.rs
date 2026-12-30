//! The Problems tool: workspace diagnostics grouped by file, with severity
//! counters that double as filters, a text filter and keyboard navigation.
//!
//! ```ignore
//! use glint_tools::problems::{Diagnostic, ProblemsEvent, ProblemsTool, Severity};
//! let problems = cx.new(|cx| ProblemsTool::new(window, cx));
//! problems.update(cx, |p, cx| p.set_diagnostics(diagnostics, cx));
//! cx.subscribe(&problems, |_, _, ProblemsEvent::OpenAt { path, range, .. }, cx| {
//!     /* open and select */
//! }).detach();
//! ```

use glint_theme::Platform;
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

use glint_ui::Says as _;
use glint_ui::{EmptyState, FileIcon, IconName, icon};
use gpui_kit::base::input::{self as kit_input, InputEvent, InputState};
use gpui_kit::{
    Action, AnyElement, App, AppContext as _, ClickEvent, Context, Entity, EventEmitter,
    FocusHandle, Focusable, Hsla, InteractiveElement, IntoElement, KeyBinding, ParentElement,
    Render, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled, Subscription,
    UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px, uniform_list,
};

use crate::common::TextRange;
use crate::list::{self, PAGE};
use crate::ui::{row_action, tool_root};

/// Key context of the Problems tool.
pub const KEY_CONTEXT: &str = "Problems";
/// GPUI key-context predicate the default bindings use (not inside a text field).
pub const BINDING_CONTEXT: &str = "Problems && !Input";
const ROW: gpui_kit::Pixels = px(24.);

gpui_kit::actions!(
    glint_problems,
    [
        /// Collapse every file (`problems.action.collapseAll`).
        CollapseAllProblems,
        /// Expand every file (`problems.action.expandAll`).
        ExpandAllProblems,
        /// Focus the filter field (`problems.action.focusFilter`).
        FocusProblemsFilter,
        /// Copy the selected diagnostic message (`problems.action.copyMessage`).
        CopyMessage,
    ]
);

/// Command ids handled by the Problems tool (plus the shared `list.*` ids).
pub fn command_actions() -> Vec<(&'static str, Box<dyn Action>)> {
    let mut out: Vec<(&'static str, Box<dyn Action>)> = vec![
        ("problems.action.collapseAll", Box::new(CollapseAllProblems)),
        ("problems.action.expandAll", Box::new(ExpandAllProblems)),
        ("problems.action.focusFilter", Box::new(FocusProblemsFilter)),
        ("problems.action.copyMessage", Box::new(CopyMessage)),
    ];
    out.extend(list::command_actions());
    out
}

/// Default key bindings, on `platform`, of the Problems tool.
pub fn key_bindings(platform: Platform) -> Vec<KeyBinding> {
    let mut out = list::key_bindings(BINDING_CONTEXT, platform);
    out.push(KeyBinding::new(
        platform.pick("cmd-f", "ctrl-f"),
        FocusProblemsFilter,
        Some(KEY_CONTEXT),
    ));
    out.push(KeyBinding::new(
        platform.pick("cmd-c", "ctrl-c"),
        CopyMessage,
        Some(BINDING_CONTEXT),
    ));
    out
}

/// Diagnostic severity (LSP order).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Severity {
    /// An error.
    Error,
    /// A warning.
    Warning,
    /// Information.
    Info,
    /// A hint.
    Hint,
}

impl Severity {
    /// All severities, most severe first.
    pub const ALL: [Severity; 4] = [
        Severity::Error,
        Severity::Warning,
        Severity::Info,
        Severity::Hint,
    ];

    /// The Lucide icon.
    pub fn icon(self) -> IconName {
        match self {
            Severity::Error => IconName::CircleX,
            Severity::Warning => IconName::TriangleAlert,
            Severity::Info => IconName::Info,
            Severity::Hint => IconName::Lightbulb,
        }
    }

    /// The theme color.
    pub fn color(self, t: &glint_theme::Theme) -> Hsla {
        match self {
            Severity::Error => t.status.error,
            Severity::Warning => t.status.warning,
            Severity::Info => t.status.info,
            Severity::Hint => t.status.hint,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Severity::Error => "Errors",
            Severity::Warning => "Warnings",
            Severity::Info => "Infos",
            Severity::Hint => "Hints",
        }
    }
}

/// One diagnostic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// Absolute path of the file.
    pub path: PathBuf,
    /// Where (0-based line, byte columns).
    pub range: TextRange,
    /// How bad.
    pub severity: Severity,
    /// The message (first line is shown in the list).
    pub message: String,
    /// Producer, e.g. `rustc`, `rust-analyzer`, `clippy`.
    pub source: Option<String>,
    /// Code, e.g. `E0308`.
    pub code: Option<String>,
}

/// Events emitted by [`ProblemsTool`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProblemsEvent {
    /// Open the file and select the diagnostic range.
    OpenAt {
        /// The file.
        path: PathBuf,
        /// The diagnostic range.
        range: TextRange,
        /// Open as a preview tab (single click).
        preview: bool,
    },
}

struct FileGroup {
    path: PathBuf,
    /// Indices into `diagnostics`, sorted by position.
    items: Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    File(usize),
    Item(usize, usize),
}

/// A row identity that survives `set_diagnostics`.
enum RowKey {
    File(PathBuf),
    Item(PathBuf, TextRange, String),
}

/// The Problems tool view. See the [module docs](self).
pub struct ProblemsTool {
    focus_handle: FocusHandle,
    root: Option<PathBuf>,
    diagnostics: Vec<Diagnostic>,
    groups: Vec<FileGroup>,
    rows: Vec<Row>,
    hidden: HashSet<Severity>,
    collapsed: HashSet<PathBuf>,
    filter: Entity<InputState>,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ProblemsEvent> for ProblemsTool {}

impl Focusable for ProblemsTool {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ProblemsTool {
    /// An empty Problems tool.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(glint_l10n::tr!(glint_ui::locale(cx), "Filter problems"))
        });
        let subscription =
            cx.subscribe_in(&filter, window, |this, _, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    this.rebuild(cx);
                }
            });
        Self {
            focus_handle: cx.focus_handle(),
            root: None,
            diagnostics: Vec::new(),
            groups: Vec::new(),
            rows: Vec::new(),
            hidden: HashSet::new(),
            collapsed: HashSet::new(),
            filter,
            selected: None,
            scroll: UniformListScrollHandle::new(),
            _subscriptions: vec![subscription],
        }
    }

    /// The project root; file paths below it are shown relative to it.
    pub fn set_root(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        self.root = root;
        cx.notify();
    }

    /// Replaces every diagnostic. The selected row stays selected when the same
    /// file or diagnostic is still there (servers republish often).
    pub fn set_diagnostics(&mut self, diagnostics: Vec<Diagnostic>, cx: &mut Context<Self>) {
        let selected = self.selected_key();
        self.diagnostics = diagnostics;
        self.selected = None;
        self.rebuild(cx);
        self.selected = selected.and_then(|key| self.find_key(&key));
        if let Some(ix) = self.selected {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        }
    }

    /// The message of the selected diagnostic, if a diagnostic row is selected.
    pub fn selected_message(&self) -> Option<String> {
        match *self.rows.get(self.selected?)? {
            Row::Item(_, d) => self.diagnostics.get(d).map(|d| d.message.clone()),
            Row::File(_) => None,
        }
    }

    fn selected_key(&self) -> Option<RowKey> {
        Some(match *self.rows.get(self.selected?)? {
            Row::File(g) => RowKey::File(self.groups.get(g)?.path.clone()),
            Row::Item(_, d) => {
                let d = self.diagnostics.get(d)?;
                RowKey::Item(d.path.clone(), d.range.clone(), d.message.clone())
            }
        })
    }

    fn find_key(&self, key: &RowKey) -> Option<usize> {
        self.rows.iter().position(|row| match (*row, key) {
            (Row::File(g), RowKey::File(path)) => {
                self.groups.get(g).is_some_and(|g| &g.path == path)
            }
            (Row::Item(_, d), RowKey::Item(path, range, message)) => self
                .diagnostics
                .get(d)
                .is_some_and(|d| &d.path == path && &d.range == range && &d.message == message),
            _ => false,
        })
    }

    /// Shows or hides one severity.
    pub fn set_severity_visible(
        &mut self,
        severity: Severity,
        visible: bool,
        cx: &mut Context<Self>,
    ) {
        if visible {
            self.hidden.remove(&severity);
        } else {
            self.hidden.insert(severity);
        }
        self.rebuild(cx);
    }

    /// Number of diagnostics of `severity`.
    pub fn count(&self, severity: Severity) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == severity)
            .count()
    }

    /// The visible (file, diagnostic message) rows in order (tests, debugging).
    pub fn visible_rows(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|row| match *row {
                Row::File(g) => format!("{}", self.groups[g].path.display()),
                Row::Item(_, d) => format!("  {}", self.diagnostics[d].message),
            })
            .collect()
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let query = self.filter.read(cx).value().trim().to_lowercase();
        let mut groups: Vec<FileGroup> = Vec::new();
        let mut order: Vec<usize> = (0..self.diagnostics.len())
            .filter(|&ix| {
                let d = &self.diagnostics[ix];
                !self.hidden.contains(&d.severity)
                    && (query.is_empty()
                        || d.message.to_lowercase().contains(&query)
                        || d.path.to_string_lossy().to_lowercase().contains(&query)
                        || d.source
                            .as_deref()
                            .is_some_and(|s| s.to_lowercase().contains(&query))
                        || d.code
                            .as_deref()
                            .is_some_and(|c| c.to_lowercase().contains(&query)))
            })
            .collect();
        order.sort_by(|&a, &b| {
            let (a, b) = (&self.diagnostics[a], &self.diagnostics[b]);
            a.path
                .cmp(&b.path)
                .then(a.severity.cmp(&b.severity))
                .then(a.range.start.cmp(&b.range.start))
        });
        for ix in order {
            let path = &self.diagnostics[ix].path;
            match groups.last_mut() {
                Some(group) if &group.path == path => group.items.push(ix),
                _ => groups.push(FileGroup {
                    path: path.clone(),
                    items: vec![ix],
                }),
            }
        }
        // Files with errors first, then by path.
        groups.sort_by(|a, b| {
            let worst = |g: &FileGroup| {
                g.items
                    .iter()
                    .map(|&i| self.diagnostics[i].severity)
                    .min()
                    .unwrap_or(Severity::Hint)
            };
            worst(a).cmp(&worst(b)).then(a.path.cmp(&b.path))
        });
        self.groups = groups;
        self.rows.clear();
        for (g, group) in self.groups.iter().enumerate() {
            self.rows.push(Row::File(g));
            if !self.collapsed.contains(&group.path) {
                self.rows
                    .extend(group.items.iter().map(|&d| Row::Item(g, d)));
            }
        }
        if self.selected.is_some_and(|ix| ix >= self.rows.len()) {
            self.selected = None;
        }
        cx.notify();
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(ix) = list::step(self.selected, delta, self.rows.len()) {
            self.selected = Some(ix);
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn toggle_group(&mut self, g: usize, cx: &mut Context<Self>) {
        let Some(path) = self.groups.get(g).map(|g| g.path.clone()) else {
            return;
        };
        if !self.collapsed.remove(&path) {
            self.collapsed.insert(path.clone());
        }
        self.rebuild(cx);
        self.selected = self.rows.iter().position(|r| *r == Row::File(g));
    }

    fn activate(&mut self, ix: usize, preview: bool, cx: &mut Context<Self>) {
        match self.rows.get(ix).copied() {
            Some(Row::File(g)) => self.toggle_group(g, cx),
            Some(Row::Item(_, d)) => {
                if let Some(diag) = self.diagnostics.get(d) {
                    cx.emit(ProblemsEvent::OpenAt {
                        path: diag.path.clone(),
                        range: diag.range.clone(),
                        preview,
                    });
                }
            }
            None => {}
        }
    }

    fn display_path(&self, path: &Path) -> PathBuf {
        self.root
            .as_ref()
            .and_then(|root| path.strip_prefix(root).ok())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| path.to_path_buf())
    }

    fn render_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let selected = self.selected == Some(ix);
        let hover = t.surface.hover;
        let base = div()
            .id(("problems-row", ix))
            .flex()
            .items_center()
            .gap(px(8.))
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
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.selected = Some(ix);
                this.activate(ix, event.click_count() < 2, cx);
                cx.notify();
            }));
        match self.rows.get(ix).copied() {
            Some(Row::File(g)) => {
                let group = &self.groups[g];
                let rel = self.display_path(&group.path);
                let name = rel
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let dir = rel
                    .parent()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                let collapsed = self.collapsed.contains(&group.path);
                base.child(icon(
                    if collapsed {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    },
                    px(12.),
                    t.text.faint,
                ))
                .child(FileIcon::for_path(&name))
                .child(div().flex_none().text_color(t.text.primary).child(name))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.faint)
                        .child(dir),
                )
                .child(glint_ui::count_tag(group.items.len()))
                .into_any_element()
            }
            Some(Row::Item(_, d)) => {
                let diag = &self.diagnostics[d];
                let message = diag.message.lines().next().unwrap_or_default().to_string();
                let detail: Option<SharedString> = match (&diag.source, &diag.code) {
                    (Some(s), Some(c)) => Some(format!("{s}({c})").into()),
                    (Some(s), None) => Some(s.clone().into()),
                    (None, Some(c)) => Some(c.clone().into()),
                    (None, None) => None,
                };
                base.pl(px(28.))
                    .child(icon(diag.severity.icon(), px(14.), diag.severity.color(&t)))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(if selected {
                                t.text.primary
                            } else {
                                t.text.secondary
                            })
                            .child(message),
                    )
                    .when_some(detail, |this, detail| {
                        this.child(
                            div()
                                .flex_none()
                                .text_size(t.font.ui_size_sm)
                                .text_color(t.text.faint)
                                .child(detail),
                        )
                    })
                    .child(
                        div()
                            .flex_none()
                            .ml_auto()
                            .pl(px(8.))
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.faint)
                            .child(format!(
                                "{}:{}",
                                diag.range.start.line + 1,
                                diag.range.start.column + 1
                            )),
                    )
                    .into_any_element()
            }
            None => div().into_any_element(),
        }
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let counters = Severity::ALL
            .into_iter()
            .filter(|&s| s != Severity::Hint || self.count(s) > 0)
            .map(|severity| {
                let count = self.count(severity);
                let on = !self.hidden.contains(&severity);
                let color = severity.color(&t);
                // A filter switched off is dimmed, as VS Code's Problems counters.
                glint_kit::button::Button::new(SharedString::from(format!(
                    "problems-sev-{severity:?}"
                )))
                .ghost()
                .xsmall()
                .flex_none()
                .when(!on, |this| this.opacity(0.45))
                .child(icon(severity.icon(), px(13.), color))
                .child(count.to_string())
                .says(format!(
                    "{} {}",
                    if on { "Hide" } else { "Show" },
                    severity.label()
                ))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let visible = this.hidden.contains(&severity);
                    this.set_severity_visible(severity, visible, cx);
                }))
            });
        glint_ui::ToolHeader::top("problems-header")
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    // Over the marks of the rows: the button's own padding is before its icon.
                    .ml(px(-8.))
                    .children(counters),
            )
            .search(&self.filter)
            .action(row_action(
                "problems-collapse",
                IconName::ChevronsDownUp,
                "Collapse All",
                cx.listener(|this, _, _, cx| {
                    this.collapsed = this.groups.iter().map(|g| g.path.clone()).collect();
                    this.selected = None;
                    this.rebuild(cx);
                }),
            ))
            .into_any_element()
    }
}

impl Render for ProblemsTool {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let root = tool_root(&t)
            .id("problems-tool")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle);
        if self.diagnostics.is_empty() {
            return root
                .child(
                    EmptyState::new("No problems")
                        .icon(IconName::CircleCheck)
                        .description("Diagnostics from language servers and builds appear here."),
                )
                .into_any_element();
        }
        let count = self.rows.len();
        let body = if count == 0 {
            div()
                .px(px(18.))
                .py(px(8.))
                .text_color(t.text.faint)
                .child("No problems match the filter")
                .into_any_element()
        } else {
            uniform_list(
                "problems-rows",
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
                if let Some(ix) = this.selected {
                    this.activate(ix, false, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &list::PreviewSelected, _, cx| {
                if let Some(ix) = this.selected {
                    this.activate(ix, true, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &list::CollapseSelected, _, cx| {
                match this.selected.and_then(|ix| this.rows.get(ix).copied()) {
                    Some(Row::File(g)) => {
                        if !this.collapsed.contains(&this.groups[g].path) {
                            this.toggle_group(g, cx);
                        }
                    }
                    Some(Row::Item(g, _)) => {
                        this.selected = this.rows.iter().position(|r| *r == Row::File(g));
                        cx.notify();
                    }
                    None => {}
                }
            }))
            .on_action(cx.listener(|this, _: &list::ExpandSelected, _, cx| {
                if let Some(Row::File(g)) = this.selected.and_then(|ix| this.rows.get(ix).copied())
                    && this.collapsed.contains(&this.groups[g].path)
                {
                    this.toggle_group(g, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CollapseAllProblems, _, cx| {
                this.collapsed = this.groups.iter().map(|g| g.path.clone()).collect();
                this.selected = None;
                this.rebuild(cx);
            }))
            .on_action(cx.listener(|this, _: &ExpandAllProblems, _, cx| {
                this.collapsed.clear();
                this.rebuild(cx);
            }))
            .on_action(cx.listener(|this, _: &FocusProblemsFilter, window, cx| {
                this.filter.update(cx, |state, cx| state.focus(window, cx));
            }))
            .on_action(cx.listener(|this, _: &CopyMessage, _, cx| {
                if let Some(Row::Item(_, d)) =
                    this.selected.and_then(|ix| this.rows.get(ix).copied())
                {
                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                        this.diagnostics[d].message.clone(),
                    ));
                }
            }))
            .capture_action(cx.listener(|this, _: &kit_input::MoveDown, _, cx| {
                this.move_selection(1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &kit_input::MoveUp, _, cx| {
                this.move_selection(-1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &kit_input::Enter, _, cx| {
                if let Some(ix) = this.selected {
                    this.activate(ix, false, cx);
                }
                cx.stop_propagation();
            }))
            // esc in the filter clears it first.
            .capture_action(cx.listener(|this, _: &kit_input::Escape, window, cx| {
                if !this.filter.read(cx).value().is_empty() {
                    this.filter
                        .update(cx, |state, cx| state.set_value("", window, cx));
                    this.rebuild(cx);
                    cx.stop_propagation();
                }
            }))
            .child(self.render_toolbar(cx))
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }
}
