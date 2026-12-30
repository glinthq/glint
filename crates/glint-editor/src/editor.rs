//! [`Editor`]: the GPUI view of a [`Document`].
//!
//! Each view keeps its own selections, folds, scroll position, find state and caret
//! animation; the text and its history live in the shared document. Rendering is done by
//! [`crate::element::EditorElement`]; this module holds the state and the public API.

pub(crate) mod annotations;
pub(crate) mod code_actions;
mod commands;
mod completion;
mod find;
mod hover;
pub(crate) mod inline_diagnostics;
mod input;
mod layers;
pub(crate) mod links;
mod mouse;
mod rename;
pub(crate) mod snippets;
mod tags;
mod wrap;

use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glint_platform::num::saturate;
use glint_syntax::Symbol;
use glint_text::{IndentStyle, LineEnding, RopeExt, Selection, SelectionSet};
use gpui_kit::{
    App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla, InteractiveElement,
    IntoElement, ParentElement, Pixels, Point, Render, SharedString, Styled, Subscription, Task,
    Window, div, point, prelude::FluentBuilder as _, px,
};

use crate::actions::KEY_CONTEXT;
use crate::display_map::DisplayMap;
use crate::document::{Document, DocumentEvent};
use crate::element::EditorElement;
use crate::io::SaveOptions;
use crate::layout::{LayoutCache, Metrics, NumberStrings, RowLayout};
use crate::motion::{Glide, ScrollAnimation};
use crate::options::{EditorOptions, SmoothCaret};

pub use annotations::{AnnotationCard, LineAnnotation};
pub use completion::{CompletionItem, Completions};
pub(crate) use find::FindState;
pub use hover::code_highlighter;
pub use inline_diagnostics::InlineNote;
pub use links::EditorLink;

/// Events of an [`Editor`] view (subscribe with `cx.subscribe`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorEvent {
    /// The document's text changed (from any view or externally).
    Edited,
    /// The document was saved.
    Saved,
    /// The document's dirty flag flipped.
    DirtyChanged(bool),
    /// This view's selections changed (cursor position, selection length).
    SelectionsChanged,
    /// The text area gained keyboard focus.
    Focused,
    /// The text area lost keyboard focus.
    Blurred,
    /// A right click (on macOS also a Control-click) in the text, at `position`
    /// in window coordinates: the host shows its context menu there. The caret
    /// has moved to the click unless it was inside a selection, which stays for
    /// the menu to act on.
    ContextMenu {
        /// Where the pointer was, in window coordinates.
        position: gpui_kit::Point<gpui_kit::Pixels>,
    },
    /// ⌘-click at a byte offset (go to definition is the app's business).
    CmdClick {
        /// Byte offset under the pointer.
        offset: usize,
    },
    /// ⌘-click on a link the host gave ([`Editor::set_links`]): the host opens it.
    FollowLink {
        /// The link's [`EditorLink::id`].
        id: u64,
    },
    /// ⌘ is held over a word that is no link: the host may answer with
    /// [`Editor::show_symbol_link`] when the symbol has a definition (asked once per
    /// word).
    DefinitionLinkRequested {
        /// The word's first byte.
        offset: usize,
    },
    /// This view's scroll offset changed (wheel, autoscroll, animation, a call).
    /// Reported once per frame, after the frame settled it.
    Scrolled,
    /// Text was typed at the caret(s) (not pasted, not a command): the host
    /// may ask a language server for completions.
    Typed {
        /// What was typed.
        text: SharedString,
    },
    /// "Trigger Suggest" (⌃Space): the host asks for completions at the
    /// caret and calls [`Editor::show_completions`].
    CompletionRequested,
    /// The selected completion changed: item `index` of the list given to
    /// [`Editor::show_completions`] (the host may resolve its documentation
    /// and call [`Editor::resolve_completion`]).
    CompletionSelected {
        /// The item.
        index: usize,
    },
    /// Completion item `index` was inserted.
    CompletionAccepted {
        /// The item.
        index: usize,
    },
    /// The pointer rested on the text at `offset`, or "Show Hover" ran: the
    /// host may answer with [`Editor::show_hover`].
    HoverRequested {
        /// Byte offset.
        offset: usize,
    },
    /// "Go to Definition" (F12) at the caret.
    DefinitionRequested {
        /// Byte offset of the caret.
        offset: usize,
    },
    /// "Go to References" (⇧F12) at the caret.
    ReferencesRequested {
        /// Byte offset of the caret.
        offset: usize,
    },
    /// "Rename Symbol" (F2) at the caret: the host says what would be
    /// renamed ([`Editor::show_rename`]).
    RenameRequested {
        /// Byte offset of the caret.
        offset: usize,
    },
    /// "Quick Fix" (⌘.) or the lightbulb: the host says what can be done
    /// ([`Editor::show_code_actions`]).
    CodeActionsRequested {
        /// The selection (or the caret), bytes.
        range: Range<usize>,
    },
    /// A row of the code action list was picked.
    CodeActionChosen {
        /// Its index in the items shown.
        index: usize,
    },
    /// The rename box was confirmed with a new name.
    RenameConfirmed {
        /// The symbol's first byte.
        offset: usize,
        /// The name typed.
        new_name: String,
    },
}

/// Rows painted with a background behind the text, full width (diff views mark
/// added and removed lines). An empty `rows` range draws a thin marker line at the
/// top of `rows.start`, where the other side has lines this one lacks.
#[derive(Clone, Debug, PartialEq)]
pub struct RowHighlight {
    /// Buffer rows.
    pub rows: Range<usize>,
    /// Fill (or marker line) color.
    pub color: Hsla,
}

/// How to bring the newest caret into view after a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Autoscroll {
    /// Minimal scroll (typing, arrow keys).
    Fit,
    /// Center the caret when it is outside the viewport (go to line, find).
    Center,
}

/// Scroll offset in content pixels (x from the text origin, y from the first display row).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ScrollState {
    pub x: f32,
    pub y: f32,
    pub animation: Option<ScrollAnimation>,
}

/// What the last frame looked like (for hit testing, IME and paging).
#[derive(Clone, Debug)]
pub(crate) struct Geometry {
    pub bounds: Bounds<Pixels>,
    /// Screen x of content x = 0 (scroll applied).
    pub text_left: Pixels,
    /// Screen y of display row 0 (scroll applied).
    pub text_top: Pixels,
    /// Left edge of the text area (right edge of the gutter).
    pub text_area_left: Pixels,
    pub line_height: Pixels,
    pub cell_width: Pixels,
    /// Visible rows: display row and layout.
    pub rows: Vec<(usize, RowLayout)>,
    pub display_rows: usize,
    pub viewport_rows: usize,
    /// x range of the fold chevrons.
    pub fold_zone: Range<Pixels>,
    /// x where line numbers end (clicks left of the fold zone select lines).
    pub scrollbar: Option<ScrollbarGeometry>,
}

#[derive(Clone, Debug)]
pub(crate) struct ScrollbarGeometry {
    pub track: Bounds<Pixels>,
    pub thumb: Bounds<Pixels>,
    pub max_scroll: f32,
}

/// An in-progress mouse drag.
#[derive(Clone, Debug)]
pub(crate) enum Drag {
    /// Selecting text: by character, word or line, from `origin`.
    Select {
        mode: DragMode,
        origin: Range<usize>,
        /// Other selections kept while ⌥-dragging a new one.
        keep: Option<SelectionSet>,
    },
    /// Dragging the scrollbar thumb: pointer y and scroll y at the start.
    Scrollbar { start_y: Pixels, start_scroll: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DragMode {
    Char,
    Word,
    Line,
}

/// Pointer state for hover effects.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Hover {
    pub in_gutter: bool,
    pub over_scrollbar: bool,
}

/// The code editor view. Create it over a [`Document`] entity:
///
/// ```ignore
/// let doc = cx.new(|cx| Document::open(path, cx));
/// let editor = cx.new(|cx| Editor::new(doc, window, cx));
/// editor.update(cx, |e, cx| e.set_options(options, cx));
/// ```
pub struct Editor {
    pub(crate) document: Entity<Document>,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) selections: SelectionSet,
    pub(crate) options: EditorOptions,
    /// Inlays, folds, soft wrap and blocks. Soft wrap is inactive while `options.soft_wrap` is off;
    /// the frame re-wraps.
    pub(crate) display: DisplayMap,
    /// The document version `display.wraps` describes.
    pub(crate) wraps_version: u64,
    /// The last frame found `wraps` behind the text (its edit not delivered yet).
    pub(crate) wraps_stale: bool,
    /// Caret heads drawn at the end of the screen row before their wrap boundary, with
    /// the selections they were recorded for (see `wrap.rs`).
    pub(crate) upstream: Option<(SelectionSet, Vec<usize>)>,
    pub(crate) scroll: ScrollState,
    pub(crate) autoscroll: Option<Autoscroll>,
    /// The caret was last revealed and the user has not scrolled since: a resize of
    /// the viewport (a panel opened) reveals it again, like VS Code.
    pub(crate) keep_revealed: bool,
    /// Viewport height of the last frame (resize detection).
    pub(crate) last_viewport_height: f32,
    pub(crate) glide: Glide,
    /// Time of the last input or caret move (blink pause).
    pub(crate) last_input: Instant,
    /// A typing command is running (selection history is not recorded).
    pub(crate) typing: bool,
    /// The last selection change came from typing (no glide in `Explicit` mode).
    pub(crate) last_change_typing: bool,
    pub(crate) blink_task: Option<Task<()>>,
    pub(crate) blink_wake: Option<Instant>,
    pub(crate) find: FindState,
    pub(crate) drag: Option<Drag>,
    pub(crate) drag_position: Option<gpui_kit::Point<Pixels>>,
    pub(crate) autoscrolling: bool,
    pub(crate) hover: Hover,
    /// IME composition range (byte offsets).
    /// IME composition, one range per caret (sorted).
    pub(crate) marked: Vec<Range<usize>>,
    /// Which of `marked` belongs to the newest caret (the one the platform sees).
    pub(crate) marked_newest: usize,
    pub(crate) cache: LayoutCache,
    pub(crate) numbers: NumberStrings,
    pub(crate) metrics: Option<Metrics>,
    pub(crate) geometry: Option<Geometry>,
    /// Whole-row backgrounds (diff views), sorted by first row.
    pub(crate) row_highlights: Vec<RowHighlight>,
    /// Byte ranges painted under the text (diff word changes), sorted.
    pub(crate) text_highlights: Vec<(Range<usize>, Hsla)>,
    /// The open completion list.
    pub(crate) completion: Option<completion::CompletionMenu>,
    /// The hover card.
    pub(crate) card: hover::HoverState,
    /// The rename box, while it is open.
    pub(crate) rename: Option<rename::RenameBox>,
    /// The code action list, while it is open.
    pub(crate) code_actions: Option<code_actions::CodeActionMenu>,
    /// The host has code actions for this file (the lightbulb shows).
    pub(crate) code_actions_offered: bool,
    /// The scroll offset last reported with [`EditorEvent::Scrolled`].
    pub(crate) reported_scroll: (f32, f32),
    /// Previous selections for `cursorUndo`.
    pub(crate) selection_history: Vec<SelectionSet>,
    /// Selections before each structural expand (popped by shrink).
    pub(crate) expand_stack: Vec<SelectionSet>,
    pub(crate) focused: bool,
    pub(crate) window_active: bool,
    /// Duration of the last prepaint + paint (for perf reporting).
    pub(crate) last_frame_time: Duration,
    /// Fold placeholder chips of the last frame (click to unfold).
    pub(crate) chip_bounds: Vec<(Bounds<Pixels>, usize)>,
    /// The host's notes after the end of lines.
    pub(crate) annotations: Vec<annotations::LineAnnotation>,
    /// Where the last frame drew them: row and bounds.
    pub(crate) annotation_bounds: Vec<(usize, Bounds<Pixels>)>,
    /// A row's problem after its text.
    pub(crate) inline: inline_diagnostics::InlineState,
    /// What the last frame drew of each note (cut ones end with "…"), for tests.
    pub(crate) drawn_notes: Vec<gpui_kit::SharedString>,
    /// Widest line seen since the last edit (horizontal scroll extent).
    pub(crate) widest_line: f32,
    /// Maximum scroll offsets of the last frame.
    pub(crate) max_scroll: (f32, f32),
    /// Scrollbar markers of the last frame and what they were computed from.
    pub(crate) markers: Option<(crate::element::MarkerKey, Arc<Vec<crate::element::Marker>>)>,
    /// The tag pair at the caret.
    pub(crate) tags: tags::TagState,
    /// Links in the text and the one under the pointer.
    pub(crate) links: links::LinkState,
    /// The radius of the background's bottom corners: an editor that fills an island's
    /// body down to its rounded bottom keeps its fill inside the island's corners.
    pub(crate) bottom_corner_radius: Pixels,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<EditorEvent> for Editor {}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

const SELECTION_HISTORY: usize = 64;

impl Editor {
    /// A view over `document`.
    pub fn new(document: Entity<Document>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let subscriptions = vec![
            cx.subscribe(&document, Self::on_document_event),
            cx.observe(&document, |_, _, cx| cx.notify()),
            cx.on_focus(&focus_handle, window, |this, _, cx| {
                this.focused = true;
                this.last_input = Instant::now();
                cx.emit(EditorEvent::Focused);
                cx.notify();
            }),
            cx.on_blur(&focus_handle, window, |this, _, cx| {
                this.focused = false;
                this.blink_task = None;
                this.completion = None;
                this.hide_hover(cx);
                this.deactivate_link(cx);
                cx.emit(EditorEvent::Blurred);
                cx.notify();
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                this.window_active = window.is_window_active();
                cx.notify();
            }),
        ];
        let options = EditorOptions::default();
        let editor = Self {
            document,
            focus_handle,
            selections: SelectionSet::cursor(0),
            options,
            display: DisplayMap::new(),
            wraps_version: 0,
            wraps_stale: false,
            upstream: None,
            scroll: ScrollState::default(),
            autoscroll: None,
            keep_revealed: false,
            last_viewport_height: 0.0,
            glide: Glide::default(),
            last_input: Instant::now(),
            typing: false,
            last_change_typing: false,
            blink_task: None,
            blink_wake: None,
            find: FindState::default(),
            drag: None,
            drag_position: None,
            autoscrolling: false,
            hover: Hover::default(),
            marked: Vec::new(),
            marked_newest: 0,
            cache: LayoutCache::default(),
            numbers: NumberStrings::default(),
            metrics: None,
            geometry: None,
            row_highlights: Vec::new(),
            text_highlights: Vec::new(),
            completion: None,
            card: hover::HoverState::default(),
            rename: None,
            code_actions: None,
            code_actions_offered: false,
            reported_scroll: (0.0, 0.0),
            selection_history: Vec::new(),
            expand_stack: Vec::new(),
            focused: false,
            window_active: true,
            last_frame_time: Duration::ZERO,
            chip_bounds: Vec::new(),
            annotations: Vec::new(),
            annotation_bounds: Vec::new(),
            inline: inline_diagnostics::InlineState::default(),
            drawn_notes: Vec::new(),
            widest_line: 0.0,
            max_scroll: (f32::MAX, f32::MAX),
            markers: None,
            tags: tags::TagState::default(),
            links: links::LinkState::default(),
            bottom_corner_radius: Pixels::ZERO,
            _subscriptions: subscriptions,
        };
        // The document keeps its own editing config until `set_options` is called, so a
        // second view (split) does not reset it.
        editor
    }

    // ------------------------------------------------------------------------------------
    // Public API

    /// Paints whole rows behind the text (see [`RowHighlight`]); replaces the
    /// previous set.
    pub fn set_row_highlights(
        &mut self,
        mut highlights: Vec<RowHighlight>,
        cx: &mut Context<Self>,
    ) {
        highlights.sort_by_key(|h| h.rows.start);
        if highlights != self.row_highlights {
            self.row_highlights = highlights;
            cx.notify();
        }
    }

    /// Paints byte ranges under the text, like find matches (diff word changes);
    /// replaces the previous set.
    pub fn set_text_highlights(
        &mut self,
        mut highlights: Vec<(Range<usize>, Hsla)>,
        cx: &mut Context<Self>,
    ) {
        highlights.sort_by_key(|(range, _)| range.start);
        if highlights != self.text_highlights {
            self.text_highlights = highlights;
            cx.notify();
        }
    }

    /// Content y (pixels from the top of the scrolled content) of the top of buffer
    /// row `row`, folds and soft wrap counted. Subtract the scroll offset for the
    /// on-screen y.
    pub fn row_top(&self, row: usize) -> f32 {
        f32::from(crate::element::TOP_PAD) + self.display_of(row) as f32 * self.line_height()
    }

    /// Height in pixels of buffer row `row` on screen: one row height, times its screen
    /// rows when it soft-wraps.
    pub fn row_span(&self, row: usize) -> f32 {
        (1 + self.display.wraps.row_extra(row)) as f32 * self.line_height()
    }

    /// The buffer row at content y, with the fraction of its [`Self::row_span`] above y
    /// (the inverse of [`Self::row_top`]).
    pub fn row_at(&self, y: f32) -> f32 {
        let display = ((y - f32::from(crate::element::TOP_PAD)) / self.line_height()).max(0.);
        let (row, seg) = self.buffer_at(saturate::<usize>(display.floor()));
        let rows = (1 + self.display.wraps.row_extra(row)) as f32;
        let seg = (seg as f32).min(rows - 1.);
        row as f32 + (seg + display.fract()) / rows
    }

    /// The document.
    pub fn document(&self) -> &Entity<Document> {
        &self.document
    }

    /// Rounds the background's bottom corners by `radius`, for an editor that fills an
    /// island's body down to the island's rounded bottom: a square fill would cover the
    /// island's corners.
    pub fn set_bottom_corner_radius(&mut self, radius: Pixels) {
        self.bottom_corner_radius = radius;
    }

    /// The options.
    pub fn options(&self) -> &EditorOptions {
        &self.options
    }

    /// Replaces the options (also the document's editing config and syntax size limit).
    pub fn set_options(&mut self, options: EditorOptions, cx: &mut Context<Self>) {
        if self.options == options {
            return;
        }
        self.options = options;
        self.metrics = None;
        if !self.options.links {
            let version = self.document.read(cx).version();
            self.set_links(Vec::new(), version, cx);
        }
        self.sync_document_options(cx);
        cx.notify();
    }

    fn sync_document_options(&mut self, cx: &mut Context<Self>) {
        let options = self.options.clone();
        self.document
            .update(cx, |doc, cx| doc.set_edit_options(&options, cx));
    }

    /// Tab title: the file name or "Untitled".
    pub fn title(&self, cx: &App) -> SharedString {
        self.document.read(cx).title()
    }

    /// The file path.
    pub fn path<'a>(&self, cx: &'a App) -> Option<&'a std::path::Path> {
        self.document.read(cx).path()
    }

    /// Unsaved changes.
    pub fn is_dirty(&self, cx: &App) -> bool {
        self.document.read(cx).is_dirty()
    }

    /// Saves the document with the save transforms from the options.
    pub fn save(&mut self, cx: &mut Context<Self>) -> Task<std::io::Result<()>> {
        let options: SaveOptions = self.options.save_options();
        self.document.update(cx, |doc, cx| doc.save(options, cx))
    }

    /// Moves keyboard focus to the text area.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus_handle, cx);
    }

    /// The selections.
    pub fn selections(&self) -> &SelectionSet {
        &self.selections
    }

    /// Replaces the selections (clipped to the text) and scrolls the newest into view.
    pub fn set_selections(&mut self, selections: SelectionSet, cx: &mut Context<Self>) {
        let mut selections = selections;
        selections.clip(self.document.read(cx).text());
        self.change_selections(selections, Some(Autoscroll::Fit), cx);
    }

    /// Selects `range` and scrolls it into view (centered when it was off screen).
    pub fn select_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let mut set = SelectionSet::single(Selection::new(range.start, range.end));
        set.clip(self.document.read(cx).text());
        self.change_selections(set, Some(Autoscroll::Center), cx);
    }

    /// Places the caret at 1-based `line` and `column` (display column: tabs count as
    /// their width) and centers it when it was off screen.
    pub fn go_to(&mut self, line: usize, column: usize, cx: &mut Context<Self>) {
        let doc = self.document.read(cx);
        let rope = doc.text();
        let row = line.saturating_sub(1).min(rope.line_count() - 1);
        let offset = rope.offset_for_display_column(row, column.saturating_sub(1), doc.tab_size());
        self.change_selections(SelectionSet::cursor(offset), Some(Autoscroll::Center), cx);
    }

    /// Scrolls `range` into view (centered when off screen) without moving the caret.
    pub fn reveal_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let rope = self.document.read(cx).text().clone();
        let row = rope.row_of(range.start.min(rope.len()));
        if self.display.folds.reveal_row(row) {
            self.cache = LayoutCache::default();
        }
        let display = self.display_of_offset(&rope, range.start.min(rope.len()), false);
        let lh = self.line_height();
        let viewport = self.viewport_height();
        let top = display as f32 * lh;
        if top < self.scroll.y || top + lh > self.scroll.y + viewport {
            let target = (top - viewport / 2.0 + lh / 2.0).max(0.0);
            self.scroll_to(self.scroll.x, target, true, cx);
        }
        cx.notify();
    }

    /// 1-based line and column of the primary caret (column in display cells, like the
    /// VS Code status bar).
    pub fn cursor_position(&self, cx: &App) -> (usize, usize) {
        let doc = self.document.read(cx);
        let rope = doc.text();
        let head = self.selections.primary().head;
        let row = rope.row_of(head);
        (row + 1, rope.display_column(head, doc.tab_size()) + 1)
    }

    /// Number of selected characters over all selections (0 for carets).
    pub fn selection_length(&self, cx: &App) -> usize {
        let rope = self.document.read(cx).text();
        self.selections
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| rope.offset_to_char_index(s.end()) - rope.offset_to_char_index(s.start()))
            .sum()
    }

    /// Number of selections (carets).
    pub fn selection_count(&self) -> usize {
        self.selections.len()
    }

    /// Language name for the info bar ("Rust", "Plain Text").
    pub fn language_name(&self, cx: &App) -> SharedString {
        let doc = self.document.read(cx);
        match doc.language() {
            // Above the syntax size limit there is no highlighting, folding or outline:
            // the info bar says so instead of silently showing plain text.
            Some(language) if doc.exceeds_syntax_limit() => {
                format!("{} (large file: no highlighting)", language.name()).into()
            }
            Some(language) => language.name().into(),
            None => "Plain Text".into(),
        }
    }

    /// Encoding label ("UTF-8", "UTF-8 with BOM", "UTF-8 (lossy)").
    pub fn encoding_label(&self, cx: &App) -> SharedString {
        let doc = self.document.read(cx);
        let name = doc.encoding().name();
        if doc.is_lossy() {
            format!("{name} (lossy)").into()
        } else {
            name.into()
        }
    }

    /// Line ending label ("LF", "CRLF", "CR").
    pub fn line_ending_label(&self, cx: &App) -> SharedString {
        match self.document.read(cx).line_ending() {
            LineEnding::Lf => "LF".into(),
            LineEnding::CrLf => "CRLF".into(),
            LineEnding::Cr => "CR".into(),
        }
    }

    /// Indentation label for the info bar ("4 spaces", "Tabs: 4").
    pub fn indentation_label(&self, cx: &App) -> SharedString {
        let doc = self.document.read(cx);
        match doc.indent_style() {
            IndentStyle::Spaces(n) => format!("{n} spaces").into(),
            IndentStyle::Tabs => format!("Tabs: {}", doc.tab_size()).into(),
        }
    }

    /// The outline symbols enclosing the primary caret, outermost first (breadcrumbs).
    pub fn symbol_path_at_cursor(&mut self, cx: &mut Context<Self>) -> Vec<Symbol> {
        let head = self.selections.primary().head;
        self.document.read(cx).symbol_path_at(head)
    }

    /// Whether the find bar is open.
    pub fn is_find_open(&self) -> bool {
        self.find.open
    }

    /// Number of find matches (and whether the count is capped).
    pub fn find_match_count(&self) -> usize {
        self.find.matches.len()
    }

    /// Duration of the last frame's prepaint + paint.
    pub fn last_frame_time(&self) -> Duration {
        self.last_frame_time
    }

    /// Cache counters of the last frame: (rows reused, shapes reused, rows shaped).
    pub fn last_frame_cache_stats(&self) -> (usize, usize, usize) {
        let s = self.cache.stats;
        (s.row_hits, s.shape_hits, s.shaped)
    }

    /// Scroll offset in pixels `(x, y)`.
    pub fn scroll_position(&self) -> (f32, f32) {
        (self.scroll.x, self.scroll.y)
    }

    /// Scrolls to a pixel offset (clamped at the next frame).
    pub fn set_scroll_position(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        self.scroll_to(x, y, false, cx);
    }

    /// The buffer row at the top of the view, with the fraction of its height scrolled
    /// past (`12.5`: half of row 12 is above the view). Folds and soft wrap counted.
    pub fn top_row(&self) -> f32 {
        self.row_at(self.scroll.y)
    }

    /// Scrolls so that `row` is at the top of the view, `row`'s fraction being how
    /// much of it is scrolled past (the inverse of [`Self::top_row`]). Clamped at the
    /// next frame, as any scroll.
    pub fn scroll_to_row(&mut self, row: f32, cx: &mut Context<Self>) {
        let y = if row <= 0. {
            0.
        } else {
            let whole = saturate::<usize>(row.floor());
            self.row_top(whole) + row.fract() * self.row_span(whole)
        };
        self.scroll_to(self.scroll.x, y, false, cx);
    }

    /// Folded regions of this view as `(header row, last hidden row)`.
    pub fn folded_rows(&self) -> Vec<(usize, usize)> {
        self.display
            .folds
            .folds()
            .iter()
            .map(|f| (f.start_row, f.end_row))
            .collect()
    }

    /// Folds `start_row + 1 ..= end_row` behind `start_row`.
    pub fn fold_rows(&mut self, start_row: usize, end_row: usize, cx: &mut Context<Self>) -> bool {
        let rope = self.document.read(cx).text().clone();
        let changed = self.display.folds.fold(start_row, end_row, &rope);
        if changed {
            self.after_fold_change(cx);
        }
        changed
    }

    /// Window position of the top-left corner of the caret slot at `offset` (for popups
    /// such as completion or hover), when its row was visible in the last frame. With
    /// soft wrap, a wrap boundary is the start of the next screen row, unless a caret
    /// there is drawn at the end of the row before (after End, for one).
    pub fn position_for_offset(&self, offset: usize, cx: &App) -> Option<Point<Pixels>> {
        let g = self.geometry.as_ref()?;
        let rope = self.document.read(cx).text();
        let row = rope.row_of(offset.min(rope.len()));
        let (display, layout) = g.rows.iter().find(|(_, l)| l.row == row)?;
        let (seg, x) = layout.position(offset, self.is_upstream(offset), g.cell_width);
        Some(point(
            g.text_left + x,
            g.text_top + g.line_height * (*display + seg) as f32,
        ))
    }

    /// Row height in pixels.
    pub fn row_height(&self) -> Pixels {
        px(self.line_height())
    }

    // ------------------------------------------------------------------------------------
    // Internal plumbing

    /// Height of one row in pixels.
    pub fn line_height(&self) -> f32 {
        self.options.line_height_px()
    }

    /// Height of the view in the last frame (600 before the first).
    pub fn viewport_height(&self) -> f32 {
        self.geometry
            .as_ref()
            .map_or(600.0, |g| f32::from(g.bounds.size.height))
    }

    pub(crate) fn viewport_rows(&self) -> usize {
        self.geometry
            .as_ref()
            .map_or(20, |g| g.viewport_rows.max(1))
    }

    pub(crate) fn can_edit(&self, cx: &App) -> bool {
        !self.options.read_only && self.document.read(cx).is_editable()
    }

    /// Installs new selections: history, folds, autoscroll, events.
    pub(crate) fn change_selections(
        &mut self,
        selections: SelectionSet,
        autoscroll: Option<Autoscroll>,
        cx: &mut Context<Self>,
    ) {
        // Commands that leave a caret upstream record it after this.
        self.upstream = None;
        if selections == self.selections {
            if autoscroll.is_some() {
                self.autoscroll = autoscroll;
                cx.notify();
            }
            return;
        }
        let previous = std::mem::replace(&mut self.selections, selections);
        self.linked_follow_caret(&previous, cx);
        if !self.typing {
            self.selection_history.push(previous);
            if self.selection_history.len() > SELECTION_HISTORY {
                self.selection_history.remove(0);
            }
        }
        self.after_selection_change(autoscroll, cx);
    }

    pub(crate) fn after_selection_change(
        &mut self,
        autoscroll: Option<Autoscroll>,
        cx: &mut Context<Self>,
    ) {
        // A caret moved into a folded region reveals it.
        if !self.display.folds.is_empty() {
            let rope = self.document.read(cx).text().clone();
            let mut changed = false;
            for sel in self.selections.iter() {
                changed |= self.display.folds.reveal_row(rope.row_of(sel.head));
            }
            if changed {
                self.cache = LayoutCache::default();
            }
        }
        if autoscroll.is_some() {
            self.autoscroll = autoscroll;
        }
        self.last_change_typing = self.typing;
        self.last_input = Instant::now();
        self.find.sync_active(&self.selections);
        self.completion_follow_caret(cx);
        self.hover_follow_caret(cx);
        cx.emit(EditorEvent::SelectionsChanged);
        cx.notify();
    }

    pub(crate) fn after_fold_change(&mut self, cx: &mut Context<Self>) {
        // Carets in hidden rows move to the end of their fold's header.
        let rope = self.document.read(cx).text().clone();
        let folds = &self.display.folds;
        let mut next = self.selections.clone();
        next.map_each(|sel| {
            let row = rope.row_of(sel.head);
            if folds.is_hidden(row) {
                let header = folds.to_buffer(folds.to_display(row));
                Selection::cursor(rope.line_end(header))
            } else {
                sel
            }
        });
        if next != self.selections {
            self.selections = next;
            cx.emit(EditorEvent::SelectionsChanged);
        }
        self.autoscroll = Some(Autoscroll::Fit);
        cx.notify();
    }

    fn on_document_event(
        &mut self,
        document: Entity<Document>,
        event: &DocumentEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            DocumentEvent::Edited {
                origin,
                caret_side,
                changes,
                version,
            } => {
                let (rope, current) = {
                    let doc = document.read(cx);
                    (doc.text().clone(), doc.version())
                };
                if self.display.follow(changes, &rope) {
                    self.cache = LayoutCache::default();
                }
                self.follow_edit(changes, *version, &rope, current);
                self.upstream = None;
                self.completion_edited(changes, *origin == Some(cx.entity_id()), cx);
                self.hide_hover(cx);
                self.links_edited(changes, cx);
                self.inline_edited(changes, cx);
                if *origin != Some(cx.entity_id()) {
                    let mut sels = self.selections.clone();
                    for change in changes.iter() {
                        sels.map_through_to_side(change, *caret_side);
                    }
                    sels.clip(&rope);
                    if sels != self.selections {
                        self.selections = sels;
                        cx.emit(EditorEvent::SelectionsChanged);
                    }
                    if !self.marked.is_empty() {
                        for range in &mut self.marked {
                            for change in changes.iter() {
                                *range = change.map_range(range.clone());
                            }
                        }
                        if self.marked.iter().all(Range::is_empty) {
                            self.marked.clear();
                        }
                    }
                    self.expand_stack.clear();
                    self.selection_history.clear();
                }
                self.widest_line = 0.0;
                self.find.invalidate();
                if self.find.open {
                    self.refresh_find_matches(cx);
                }
                cx.emit(EditorEvent::Edited);
                cx.notify();
            }
            DocumentEvent::DiagnosticsChanged => {
                self.inline_diagnostics_arrived(cx);
                cx.notify();
            }
            DocumentEvent::DirtyChanged(dirty) => cx.emit(EditorEvent::DirtyChanged(*dirty)),
            DocumentEvent::Saved => cx.emit(EditorEvent::Saved),
            DocumentEvent::Loaded | DocumentEvent::Reloaded | DocumentEvent::PathChanged => {
                let rope = document.read(cx).text().clone();
                self.selections.clip(&rope);
                if !matches!(event, DocumentEvent::PathChanged) {
                    // A text replaced wholesale: the owners of inlays send them again, and
                    // blocks stay on their rows (clamped into the new text).
                    self.display.inlays.clear();
                    self.display.blocks.settle(&rope);
                }
                if matches!(event, DocumentEvent::Loaded) {
                    self.display.folds.clear();
                    self.display.blocks.clear();
                    self.scroll = ScrollState::default();
                    self.sync_document_options(cx);
                }
                if !matches!(event, DocumentEvent::PathChanged) {
                    self.display.wraps.rebuild(&rope, &self.display.inlays);
                    self.wraps_version = document.read(cx).version();
                    self.wraps_stale = false;
                }
                self.upstream = None;
                self.cache = LayoutCache::default();
                cx.notify();
            }
            _ => cx.notify(),
        }
    }

    /// Whether the caret should glide for the latest change.
    pub(crate) fn glide_enabled(&self, cx: &App) -> bool {
        let animations = cx
            .try_global::<glint_theme::Theme>()
            .is_none_or(|t| t.motion.animations)
            && !cx.reduce_motion();
        animations
            && match self.options.smooth_caret {
                SmoothCaret::Off => false,
                SmoothCaret::Explicit => !self.last_change_typing,
                SmoothCaret::On => true,
            }
    }

    pub(crate) fn animations_enabled(&self, cx: &App) -> bool {
        cx.try_global::<glint_theme::Theme>()
            .is_none_or(|t| t.motion.animations)
            && !cx.reduce_motion()
    }

    /// Scrolls to `(x, y)`, animated when smooth scrolling is on and `animate` is set.
    pub(crate) fn scroll_to(&mut self, x: f32, y: f32, animate: bool, cx: &mut Context<Self>) {
        self.keep_revealed = false;
        let (x, y) = (
            x.clamp(0.0, self.max_scroll.0.max(0.0)),
            y.clamp(0.0, self.max_scroll.1.max(0.0)),
        );
        let duration = cx
            .try_global::<glint_theme::Theme>()
            .map_or(Duration::from_millis(130), |t| t.motion.smooth_scroll);
        if animate && self.options.smooth_scrolling && self.animations_enabled(cx) {
            let now = Instant::now();
            let from = match &self.scroll.animation {
                Some(a) => a.sample(now).0,
                None => (self.scroll.x, self.scroll.y),
            };
            self.scroll.animation = Some(ScrollAnimation {
                from,
                to: (x, y),
                start: now,
                duration,
            });
        } else {
            self.scroll.animation = None;
            self.scroll.x = x;
            self.scroll.y = y;
        }
        cx.notify();
    }

    /// The scroll target (end of a running animation, or the current offset).
    pub(crate) fn scroll_target(&self) -> (f32, f32) {
        match &self.scroll.animation {
            Some(a) => a.to,
            None => (self.scroll.x, self.scroll.y),
        }
    }

    /// Restarts the blink timer so the caret is solid right after input.
    pub(crate) fn pause_blink(&mut self) {
        self.last_input = Instant::now();
        self.blink_task = None;
        self.blink_wake = None;
    }

    /// Schedules a repaint after `delay` (one pending timer at a time).
    pub(crate) fn schedule_wake(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let at = Instant::now() + delay;
        if let Some(existing) = self.blink_wake
            && existing <= at
            && self.blink_task.is_some()
        {
            return;
        }
        self.blink_wake = Some(at);
        self.blink_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update(cx, |this, cx| {
                this.blink_wake = None;
                this.blink_task = None;
                cx.notify();
            })
            .ok();
        }));
    }

    pub(crate) fn diagnostics_arc(&self, cx: &App) -> Arc<[crate::Diagnostic]> {
        self.document.read(cx).diagnostics().clone()
    }

    /// The key context of the editor root: [`KEY_CONTEXT`] plus the VS Code `when`
    /// keys the keymap's clauses test (`editorHasSelection`,
    /// `editorHasMultipleSelections`, `findWidgetVisible`, `editorReadonly`,
    /// `foldingEnabled`, `editorLangId=<id>`, while a snippet's tabstops
    /// are visited `inSnippetMode`, `hasNextTabstop`, `hasPrevTabstop`, and while
    /// Escape would end linked editing of a tag pair `LinkedEditingInputVisible`).
    pub fn key_context(&self, cx: &App) -> gpui_kit::KeyContext {
        use glint_settings_keys as keys;
        let mut context = gpui_kit::KeyContext::default();
        context.add(KEY_CONTEXT);
        if self.selections.iter().any(|s| !s.is_empty()) {
            context.add(keys::EDITOR_HAS_SELECTION);
        }
        if self.selections.len() > 1 {
            context.add(keys::EDITOR_HAS_MULTIPLE_SELECTIONS);
        }
        if self.find.open {
            context.add(keys::FIND_WIDGET_VISIBLE);
        }
        if self.completion.is_some() {
            context.add(keys::SUGGEST_WIDGET_VISIBLE);
        }
        if !self.can_edit(cx) {
            context.add(keys::EDITOR_READONLY);
        }
        if self.options.folding && self.document.read(cx).syntax_tree().is_some() {
            context.add(keys::FOLDING_ENABLED);
        }
        let language = self
            .document
            .read(cx)
            .language()
            .map_or("plaintext", |l| l.as_str());
        context.set(keys::EDITOR_LANG_ID, language);
        let text = self.document.read(cx).text_editor();
        if text.in_snippet() {
            context.add(keys::IN_SNIPPET_MODE);
            if text.has_next_tabstop() {
                context.add(keys::HAS_NEXT_TABSTOP);
            }
            if text.has_prev_tabstop() {
                context.add(keys::HAS_PREV_TABSTOP);
            }
        }
        if self.linked_editing_visible(cx) {
            context.add(keys::LINKED_EDITING_INPUT_VISIBLE);
        }
        context
    }
}

/// The `when` clause keys of VS Code that the editor sets (same names as
/// `glint_settings::commands::context_keys`, which this crate does not depend on).
mod glint_settings_keys {
    pub const EDITOR_HAS_SELECTION: &str = "editorHasSelection";
    pub const EDITOR_HAS_MULTIPLE_SELECTIONS: &str = "editorHasMultipleSelections";
    pub const FIND_WIDGET_VISIBLE: &str = "findWidgetVisible";
    pub const SUGGEST_WIDGET_VISIBLE: &str = "suggestWidgetVisible";
    pub const EDITOR_READONLY: &str = "editorReadonly";
    pub const FOLDING_ENABLED: &str = "foldingEnabled";
    pub const EDITOR_LANG_ID: &str = "editorLangId";
    pub const IN_SNIPPET_MODE: &str = "inSnippetMode";
    pub const HAS_NEXT_TABSTOP: &str = "hasNextTabstop";
    pub const HAS_PREV_TABSTOP: &str = "hasPrevTabstop";
    pub const LINKED_EDITING_INPUT_VISIBLE: &str = "LinkedEditingInputVisible";
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let overlay = self.render_overlays(cx);
        let completion = self.render_completion(window, cx);
        // The word scrolled out of sight: the list goes (its keys with it).
        if completion.is_none() && self.completion.is_some() && self.geometry.is_some() {
            self.completion = None;
        }
        let hover = self.render_hover(cx);
        let rename = self.render_rename(cx);
        let code_actions = self.render_code_actions(window, cx);
        let lightbulb = self.render_lightbulb(cx);
        let text_area = div()
            .id("glint-editor-text")
            .track_focus(&self.focus_handle)
            .when(completion.is_some(), |area| {
                area.key_context(crate::actions::SUGGEST_CONTEXT)
            })
            .when(completion.is_none() && self.code_actions_open(), |area| {
                area.key_context(crate::actions::CODE_ACTION_CONTEXT)
            })
            .size_full();
        let text_area = commands::register(text_area, cx)
            .child(EditorElement::new(cx.entity(), self.focus_handle.clone()));
        let root = div()
            .id("glint-editor")
            .key_context(self.key_context(cx))
            // ⌘ pressed or released while the pointer rests on a link; any other key with it takes
            // the link away.
            .on_modifiers_changed(cx.listener(
                |this, event: &gpui_kit::ModifiersChangedEvent, _, cx| {
                    this.link_modifiers(&event.modifiers, cx)
                },
            ))
            .capture_key_down(
                cx.listener(|this, _: &gpui_kit::KeyDownEvent, _, cx| this.link_key_down(cx)),
            )
            .relative()
            .size_full()
            .overflow_hidden();
        commands::register_find(root, cx)
            .child(text_area)
            .child(
                div()
                    .absolute()
                    .top(px(3.))
                    .right(px(11.))
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(6.))
                    .children(overlay),
            )
            .children(self.render_annotation_cards())
            .children(completion)
            .children(hover)
            .children(rename)
            .children(code_actions)
            .children(lightbulb)
    }
}
