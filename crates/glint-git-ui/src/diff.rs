//! The read-only diff view (DESIGN.md "Diff views").
//!
//! Inline by default, with a **single** line-number column holding the new
//! version's numbers (deleted lines show no number, a `−` marker and the
//! deleted tint); a side-by-side mode gives each pane its own numbers. Syntax
//! colors come from `glint_syntax`, modified lines get word-level highlights,
//! long unchanged runs fold, and every hunk has a header with stage / revert
//! (or unstage) buttons that emit events carrying a ready-to-apply patch.
//!
//! ```ignore
//! use glint_git_ui::diff::{DiffEvent, DiffView, HunkActions};
//! let diff = cx.new(|cx| {
//!     let mut view = DiffView::new(window, cx);
//!     view.set_texts(&index_text, &worktree_text, Some(path), cx);
//!     view.set_labels("Index", "Working Tree", cx);
//!     view.set_patch_path("crates/editor/src/element.rs");
//!     view.set_hunk_actions(HunkActions::StageRevert, cx);
//!     view
//! });
//! cx.subscribe(&diff, |_, _, event: &DiffEvent, cx| match event {
//!     DiffEvent::StageHunk { patch, .. } => { /* ops::stage_hunk(repo, path, patch) */ }
//!     DiffEvent::RevertHunk { patch, .. } => { /* ops::revert_hunk(repo, path, patch) */ }
//!     _ => {}
//! }).detach();
//! ```

pub mod comments;
pub mod findings;
mod model;
mod review;
mod split;

pub use model::{
    CONTEXT_LINES, DiffLine, DiffModel, Half, InlineRow, LineKind, SplitRow, word_diff,
};
pub use review::{CommentBar, send_target, set_send_target};

use glint_theme::Platform;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};

use glint_kit::button::Button;
use glint_syntax::{HighlightKind, Rope, SyntaxTree};
use glint_theme::Theme;
use glint_ui::{EmptyState, FileIcon, IconButton, IconName, SegmentedControl, icon};
use gpui_kit::{
    Action, AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, EventEmitter,
    FocusHandle, Focusable, HighlightStyle, Hsla, InteractiveElement, IntoElement, KeyBinding,
    ListAlignment, ListOffset, ListState, MouseButton, MouseMoveEvent, ParentElement, Pixels,
    Render, ScrollEvent, SharedString, StatefulInteractiveElement, Styled, StyledText,
    Subscription, Task, Window, div, list, prelude::FluentBuilder as _, px,
};

/// Key context of the diff view.
pub const KEY_CONTEXT: &str = "DiffView";
const TAB_WIDTH: usize = 4;

gpui_kit::actions!(
    glint_diff,
    [
        /// Go to the next hunk (`workbench.action.compareEditor.nextChange`).
        NextHunk,
        /// Go to the previous hunk (`workbench.action.compareEditor.previousChange`).
        PreviousHunk,
        /// Switch between inline and side-by-side (`toggle.diff.renderSideBySide`).
        ToggleSideBySide,
        /// Stage the current hunk (`git.stageSelectedRanges`).
        StageCurrentHunk,
        /// Revert the current hunk (`git.revertSelectedRanges`).
        RevertCurrentHunk,
        /// Expand every folded region (`diffEditor.showAllUnchanged`).
        ExpandAllUnchanged,
        /// Open the comment box on the current change's first changed line
        /// (`glint.review.addComment`).
        AddComment,
        /// Give the folder's comments to the chat (`glint.review.sendComments`).
        SendComments,
        /// Ask to discard the folder's comments (`glint.review.discardComments`).
        DiscardComments,
        /// Go to the next open finding (`glint.review.nextFinding`): round the file here, across
        /// the files in a Changes tab.
        NextFinding,
        /// Go to the previous open finding (`glint.review.previousFinding`).
        PreviousFinding,
    ]
);

/// Command ids handled by the diff view.
pub fn command_actions() -> Vec<(&'static str, Box<dyn Action>)> {
    vec![
        (
            "workbench.action.compareEditor.nextChange",
            Box::new(NextHunk),
        ),
        (
            "workbench.action.compareEditor.previousChange",
            Box::new(PreviousHunk),
        ),
        ("toggle.diff.renderSideBySide", Box::new(ToggleSideBySide)),
        ("git.stageSelectedRanges", Box::new(StageCurrentHunk)),
        ("git.revertSelectedRanges", Box::new(RevertCurrentHunk)),
        ("diffEditor.showAllUnchanged", Box::new(ExpandAllUnchanged)),
        ("glint.review.addComment", Box::new(AddComment)),
        ("glint.review.sendComments", Box::new(SendComments)),
        ("glint.review.discardComments", Box::new(DiscardComments)),
        ("glint.review.nextFinding", Box::new(NextFinding)),
        ("glint.review.previousFinding", Box::new(PreviousFinding)),
    ]
}

/// Default key bindings, on `platform`, of the diff view.
pub fn key_bindings(platform: Platform) -> Vec<KeyBinding> {
    let ctx = Some(KEY_CONTEXT);
    vec![
        KeyBinding::new("alt-f5", NextHunk, ctx),
        KeyBinding::new("shift-alt-f5", PreviousHunk, ctx),
        KeyBinding::new("f7", NextHunk, ctx),
        KeyBinding::new("shift-f7", PreviousHunk, ctx),
        KeyBinding::new(
            platform.pick("cmd-k alt-cmd-s", "ctrl-k ctrl-alt-s"),
            StageCurrentHunk,
            ctx,
        ),
        KeyBinding::new(
            platform.pick("cmd-k cmd-r", "ctrl-k ctrl-r"),
            RevertCurrentHunk,
            ctx,
        ),
        KeyBinding::new(platform.pick("cmd-enter", "ctrl-enter"), SendComments, ctx),
        // As VS Code's ⌥F8 goes to the next problem.
        KeyBinding::new("alt-f8", NextFinding, ctx),
        KeyBinding::new("shift-alt-f8", PreviousFinding, ctx),
    ]
}

/// Which buttons hunk headers show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HunkActions {
    /// None (e.g. comparing two commits).
    #[default]
    None,
    /// Stage and Revert (index ↔ working tree).
    StageRevert,
    /// Unstage (HEAD ↔ index).
    Unstage,
}

/// Events emitted by [`DiffView`]. `patch` is a unified diff of the hunk alone,
/// ready for `git apply` (see [`crate::git::ops::apply_patch`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffEvent {
    /// Stage hunk `index` (`git apply --cached`).
    StageHunk {
        /// Hunk index.
        index: usize,
        /// The patch.
        patch: String,
    },
    /// Unstage hunk `index` (`git apply --cached --reverse`).
    UnstageHunk {
        /// Hunk index.
        index: usize,
        /// The patch.
        patch: String,
    },
    /// Revert hunk `index` in the working tree (`git apply --reverse`).
    RevertHunk {
        /// Hunk index.
        index: usize,
        /// The patch.
        patch: String,
    },
    /// The layout changed (persist `diffEditor.renderSideBySide`).
    ModeChanged {
        /// Side by side now.
        side_by_side: bool,
    },
    /// Give the folder's comments on changed lines to the agent's chat (the bar's Send, ⌘↵). The
    /// host picks the chat and makes the message.
    SendComments {
        /// The comments' folder.
        folder: PathBuf,
    },
    /// Find Issues in the diff's bar: the host asks the chat that Send would reach with the
    /// comments to review the folder's changes.
    FindIssues {
        /// The folder whose changes are reviewed.
        folder: PathBuf,
    },
    /// A finding card's Fix: the host gives the findings to a chat.
    FixFindings {
        /// The findings' folder.
        folder: PathBuf,
        /// The findings, by id.
        ids: Vec<u64>,
    },
}

/// Highlighting state of one side.
struct Side {
    text: String,
    line_starts: Vec<usize>,
    syntax: Option<(SyntaxTree, Rope)>,
    cache: HashMap<u32, Vec<(Range<usize>, HighlightKind)>>,
}

/// Parses `text` for syntax colors (run on the background executor).
fn parse_side(text: &str, language: glint_syntax::LanguageId) -> Option<(SyntaxTree, Rope)> {
    let rope = Rope::from_str(text);
    SyntaxTree::parse(language, &rope)
        .ok()
        .map(|tree| (tree, rope))
}

impl Side {
    /// A side without syntax colors yet (they arrive from a background parse).
    fn new(text: &str) -> Self {
        let mut line_starts = vec![0];
        line_starts.extend(text.match_indices('\n').map(|(ix, _)| ix + 1));
        Self {
            text: text.to_string(),
            line_starts,
            syntax: None,
            cache: HashMap::new(),
        }
    }

    fn set_syntax(&mut self, syntax: Option<(SyntaxTree, Rope)>) {
        self.syntax = syntax;
        self.cache.clear();
    }

    /// Syntax spans of `row`, relative to the line.
    fn spans(&mut self, row: u32, line_len: usize) -> Vec<(Range<usize>, HighlightKind)> {
        if let Some(spans) = self.cache.get(&row) {
            return spans.clone();
        }
        let Some((tree, rope)) = &self.syntax else {
            return Vec::new();
        };
        let Some(&start) = self.line_starts.get(row as usize) else {
            return Vec::new();
        };
        let end = (start + line_len).min(self.text.len());
        let spans: Vec<(Range<usize>, HighlightKind)> = tree
            .highlights(rope, start..end)
            .into_iter()
            .filter(|s| s.kind != HighlightKind::Text)
            .map(|s| {
                (
                    s.range.start.saturating_sub(start).min(line_len)
                        ..s.range.end.saturating_sub(start).min(line_len),
                    s.kind,
                )
            })
            .filter(|(r, _)| r.start < r.end)
            .collect();
        self.cache.insert(row, spans.clone());
        spans
    }
}

/// The theme color of a highlight kind.
pub fn syntax_color(kind: HighlightKind, t: &Theme) -> Hsla {
    let s = &t.syntax;
    match kind {
        HighlightKind::Text => s.text,
        HighlightKind::Comment => s.comment,
        HighlightKind::DocComment => s.doc_comment,
        HighlightKind::Keyword => s.keyword,
        HighlightKind::Control => s.control,
        HighlightKind::Function => s.function,
        HighlightKind::Method => s.method,
        HighlightKind::Macro => s.macro_,
        HighlightKind::Type => s.r#type,
        HighlightKind::BuiltinType => s.builtin_type,
        HighlightKind::Constructor => s.constructor,
        HighlightKind::Variable => s.variable,
        HighlightKind::VariableBuiltin => s.variable_builtin,
        HighlightKind::Parameter => s.parameter,
        HighlightKind::Property => s.property,
        HighlightKind::Constant => s.constant,
        HighlightKind::Number => s.number,
        HighlightKind::Boolean => s.boolean,
        HighlightKind::String => s.string,
        HighlightKind::StringEscape => s.string_escape,
        HighlightKind::StringSpecial => s.string_special,
        HighlightKind::Character => s.character,
        HighlightKind::Operator => s.operator,
        HighlightKind::Punctuation => s.punctuation,
        HighlightKind::PunctuationBracket => s.punctuation_bracket,
        HighlightKind::Attribute => s.attribute,
        HighlightKind::Namespace => s.namespace,
        HighlightKind::Label => s.label,
        HighlightKind::Tag => s.tag,
        HighlightKind::Link => s.link,
        HighlightKind::Emphasis => s.emphasis,
        HighlightKind::Title => s.title,
    }
}

/// Expands tabs to [`TAB_WIDTH`] columns; returns the text and a map from old
/// byte offsets (index) to new byte offsets.
pub fn expand_tabs(text: &str) -> (String, Vec<usize>) {
    if !text.contains('\t') {
        return (text.to_string(), (0..=text.len()).collect());
    }
    let mut out = String::with_capacity(text.len() + 8);
    let mut map = Vec::with_capacity(text.len() + 1);
    let mut column = 0;
    for ch in text.chars() {
        for _ in 0..ch.len_utf8() {
            map.push(out.len());
        }
        if ch == '\t' {
            let spaces = TAB_WIDTH - column % TAB_WIDTH;
            out.extend(std::iter::repeat_n(' ', spaces));
            column += spaces;
        } else {
            out.push(ch);
            column += 1;
        }
    }
    map.push(out.len());
    (out, map)
}

/// Splits syntax spans and word-change ranges into non-overlapping styled runs.
fn styled_runs(
    len: usize,
    syntax: &[(Range<usize>, HighlightKind)],
    words: &[Range<usize>],
    word_bg: Option<Hsla>,
    t: &Theme,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut cuts: Vec<usize> = vec![0, len];
    for (r, _) in syntax {
        cuts.push(r.start.min(len));
        cuts.push(r.end.min(len));
    }
    if word_bg.is_some() {
        for r in words {
            cuts.push(r.start.min(len));
            cuts.push(r.end.min(len));
        }
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut out = Vec::new();
    for pair in cuts.windows(2) {
        let range = pair[0]..pair[1];
        if range.is_empty() {
            continue;
        }
        let color = syntax
            .iter()
            .find(|(r, _)| r.start <= range.start && range.end <= r.end)
            .map(|(_, kind)| syntax_color(*kind, t));
        let bg = word_bg.filter(|_| {
            words
                .iter()
                .any(|r| r.start <= range.start && range.end <= r.end)
        });
        if color.is_some() || bg.is_some() {
            out.push((
                range,
                HighlightStyle {
                    color,
                    background_color: bg,
                    ..Default::default()
                },
            ));
        }
    }
    out
}

/// The diff view. See the [module docs](self).
pub struct DiffView {
    focus_handle: FocusHandle,
    model: DiffModel,
    title: SharedString,
    path: Option<PathBuf>,
    patch_path: String,
    old_label: SharedString,
    new_label: SharedString,
    side_by_side: bool,
    /// A narrow panel's toolbar: no file name (a list beside it names the
    /// file), no change count, and "Inline | Split".
    compact: bool,
    /// How far an inline diff's code is scrolled sideways (its line numbers
    /// stay put); the width the code is shown in; the code font's character
    /// width; the longest line in characters (tabs expanded).
    h_scroll: Pixels,
    code_width: std::rc::Rc<std::cell::Cell<Pixels>>,
    char_width: Pixels,
    longest: usize,
    hunk_actions: HunkActions,
    expanded: HashSet<usize>,
    inline_rows: Vec<InlineRow>,
    split_rows: Vec<SplitRow>,
    current_hunk: Option<usize>,
    old_side: Side,
    new_side: Side,
    generation: u64,
    parse_task: Option<Task<()>>,
    /// The rows: lines of one height, a comment's card or box under its line.
    list: ListState,
    /// A line's height (rows not yet measured are taken to be one line tall).
    line_height: Pixels,
    /// The side-by-side layout's two editors (built when it shows).
    split: Option<split::Split>,
    /// The user's document as the new side (a working-tree diff): the right editor
    /// edits it.
    document: Option<Entity<glint_editor::Document>>,
    /// The document has unsaved edits: the new side is not the file on disk.
    unsaved: bool,
    /// The box just opened: once a frame has measured its row, the row is revealed again.
    reveal_box_later: bool,
    /// The field of a box closed under the person's hands (the layout or the file changed):
    /// if the keyboard is still there, the next frame gives it to the diff.
    refocus_from: Option<gpui_kit::FocusHandle>,
    /// The agent whose chat a Send would reach, as the last frame saw it.
    send_to: Option<SharedString>,
    _document_events: Option<Subscription>,
    /// Editor options from the app (font, size…).
    editor_options: Option<glint_editor::EditorOptions>,
    /// The comments on its lines, where the new side is the working tree.
    review: Option<review::Review>,
    /// What its old side is (the index, or a Changes tab's base): comments on removed
    /// lines show only where it is the one they were written on.
    review_base: Option<comments::Base>,
    /// The open comment box.
    composer: Option<review::Composer>,
    /// The row under the pointer: its "+" shows.
    hovered: Option<usize>,
    /// The card under the pointer: its ✎ and × show.
    hovered_card: Option<u64>,
    /// Rows picked with a drag along the "+" column: (where it started, where it is).
    picking: Option<(usize, usize)>,
    /// The diff draws the bar of its folder's comments above its rows (a Changes tab
    /// draws its own).
    comment_bar: bool,
    /// Where each side's rows are among the inline rows.
    row_index: review::RowIndex,
    /// The window it is drawn in: which chat a Send reaches depends on it.
    window: Option<AnyWindowHandle>,
    /// The finding ⌥F8 went to last.
    current_finding: Option<u64>,
}

impl EventEmitter<DiffEvent> for DiffView {}

impl Focusable for DiffView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        // Side by side, the keyboard belongs to the right editor.
        match &self.split {
            Some(split) => split.right.read(cx).focus_handle(cx),
            None => self.focus_handle.clone(),
        }
    }
}

impl DiffView {
    /// An empty diff.
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            model: DiffModel::default(),
            title: "Diff".into(),
            path: None,
            patch_path: String::new(),
            old_label: "HEAD".into(),
            new_label: "Working Tree".into(),
            side_by_side: false,
            compact: false,
            h_scroll: px(0.),
            code_width: std::rc::Rc::default(),
            char_width: px(8.),
            longest: 0,
            hunk_actions: HunkActions::None,
            expanded: HashSet::new(),
            inline_rows: Vec::new(),
            split_rows: Vec::new(),
            current_hunk: None,
            old_side: Side::new(""),
            new_side: Side::new(""),
            generation: 0,
            parse_task: None,
            list: ListState::new(0, ListAlignment::Top, px(300.)),
            line_height: glint_theme::theme(cx).font.code_line_height,
            split: None,
            document: None,
            unsaved: false,
            reveal_box_later: false,
            refocus_from: None,
            send_to: None,
            _document_events: None,
            editor_options: None,
            review: None,
            review_base: None,
            composer: None,
            hovered: None,
            hovered_card: None,
            current_finding: None,
            picking: None,
            comment_bar: true,
            row_index: review::RowIndex::default(),
            window: None,
        }
    }

    /// The user's document as the new side: side by side, the right editor edits it
    /// (typing, undo, ⌘S as in its tab) and the diff follows. `None` keeps a
    /// read-only new side.
    pub fn set_document(
        &mut self,
        document: Option<Entity<glint_editor::Document>>,
        cx: &mut Context<Self>,
    ) {
        if self.document.as_ref().map(Entity::entity_id) != document.as_ref().map(Entity::entity_id)
        {
            // Comments are on the file as saved: whether the document has unsaved edits
            // says whether this diff can show them.
            self._document_events = document.as_ref().map(|document| {
                cx.subscribe(
                    document,
                    |this, _, event: &glint_editor::DocumentEvent, cx| {
                        if let glint_editor::DocumentEvent::DirtyChanged(dirty) = event {
                            this.set_unsaved(*dirty, cx);
                        }
                    },
                )
            });
            let unsaved = document
                .as_ref()
                .is_some_and(|document| document.read(cx).is_dirty());
            self.document = document;
            self.split = None;
            self.set_unsaved(unsaved, cx);
            cx.notify();
        }
    }

    /// Options of the side-by-side editors (the left one stays read-only).
    pub fn set_editor_options(
        &mut self,
        options: glint_editor::EditorOptions,
        cx: &mut Context<Self>,
    ) {
        if let Some(split) = &self.split {
            split.set_options(options.clone(), cx);
        }
        self.editor_options = Some(options);
    }

    /// The side-by-side editors (left: old, right: new), once shown.
    pub fn editors(&self) -> Option<(Entity<glint_editor::Editor>, Entity<glint_editor::Editor>)> {
        self.split
            .as_ref()
            .map(|s| (s.left.clone(), s.right.clone()))
    }

    /// Diffs `old` against `new`. `path` names the file (title, language for
    /// syntax colors, default patch path).
    pub fn set_texts(&mut self, old: &str, new: &str, path: Option<&Path>, cx: &mut Context<Self>) {
        let language = path.and_then(glint_syntax::detect);
        // Re-diffing the same file (after staging or reverting a hunk) keeps the
        // position: the hunk at the same index (the next one) stays current.
        let same_file = path.is_some() && self.path.as_deref() == path;
        let previous = self.current_hunk.filter(|_| same_file);
        self.model = DiffModel::new(old, new);
        self.longest = old
            .lines()
            .chain(new.lines())
            .map(|line| expand_tabs(line).0.chars().count())
            .max()
            .unwrap_or(0);
        if !same_file {
            self.h_scroll = px(0.);
        }
        self.old_side = Side::new(old);
        self.new_side = Side::new(new);
        self.generation += 1;
        self.parse_task = language.map(|language| {
            let generation = self.generation;
            let (old, new) = (old.to_string(), new.to_string());
            cx.spawn(async move |this, cx| {
                let parsed = cx
                    .background_spawn(async move {
                        (parse_side(&old, language), parse_side(&new, language))
                    })
                    .await;
                this.update(cx, |this, cx| {
                    if this.generation == generation {
                        this.old_side.set_syntax(parsed.0);
                        this.new_side.set_syntax(parsed.1);
                        cx.notify();
                    }
                })
                .ok();
            })
        });
        self.path = path.map(Path::to_path_buf);
        if let Some(path) = path {
            self.title = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string())
                .into();
            if self.patch_path.is_empty() {
                self.patch_path = path.to_string_lossy().replace('\\', "/");
            }
        }
        self.expanded.clear();
        let count = self.model.hunks().len();
        self.current_hunk = match (previous, count) {
            (_, 0) => None,
            (Some(ix), n) => Some(ix.min(n - 1)),
            (None, _) => Some(0),
        };
        // A diff made again after a save shows the file as saved: the comments are back.
        if self.unsaved && self.shows_saved_file(cx) {
            self.unsaved = false;
        }
        // Comments on the file look for their lines in the texts as they are now.
        self.follow_comments(cx);
        // The scroll position is kept too (a live re-diff must not jump).
        self.rebuild(cx);
        if let Some(split) = self.split.as_mut() {
            split.set_texts(old, new, language, cx);
        }
        if let Some(split) = &self.split {
            split.paint_model(&self.model, cx);
        }
        cx.notify();
    }

    /// Labels of the two sides ("HEAD", "Index", "Working Tree", a commit…).
    pub fn set_labels(
        &mut self,
        old: impl Into<SharedString>,
        new: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.old_label = old.into();
        self.new_label = new.into();
        cx.notify();
    }

    /// The repository-relative path used in hunk patches.
    pub fn set_patch_path(&mut self, path: impl Into<String>) {
        self.patch_path = path.into();
    }

    /// Which buttons hunk headers show.
    pub fn set_hunk_actions(&mut self, actions: HunkActions, cx: &mut Context<Self>) {
        self.hunk_actions = actions;
        cx.notify();
    }

    /// Inline or side by side (`diffEditor.renderSideBySide`).
    pub fn set_side_by_side(&mut self, side_by_side: bool, cx: &mut Context<Self>) {
        if self.side_by_side != side_by_side {
            if side_by_side {
                // Side by side draws no box: its text stays its lines' draft.
                self.put_box_away(cx);
            }
            self.side_by_side = side_by_side;
            if !side_by_side {
                self.split = None;
            }
            self.picking = None;
            self.sync_list();
            cx.emit(DiffEvent::ModeChanged { side_by_side });
            self.scroll_to_current();
            cx.notify();
        }
    }

    /// A toolbar for a narrow panel whose own list names the file (see the
    /// field).
    pub fn set_compact(&mut self, compact: bool, cx: &mut Context<Self>) {
        self.compact = compact;
        cx.notify();
    }

    /// Whether the side-by-side layout is on.
    pub fn is_side_by_side(&self) -> bool {
        self.side_by_side
    }

    /// The diff model.
    pub fn model(&self) -> &DiffModel {
        &self.model
    }

    /// The current hunk (navigation target).
    pub fn current_hunk(&self) -> Option<usize> {
        self.current_hunk
    }

    /// Number of rows of the active layout.
    pub fn row_count(&self) -> usize {
        if self.side_by_side {
            self.split_rows.len()
        } else {
            self.inline_rows.len()
        }
    }

    fn rebuild(&mut self, cx: &App) {
        // A fold never hides a comment's line, nor the box's.
        let with_comments = self.folds_with_comments(cx);
        let expanded = &self.expanded;
        let open = |id: usize| expanded.contains(&id) || with_comments.contains(&id);
        self.inline_rows = self.model.inline_rows(open);
        self.split_rows = self.model.split_rows(open);
        self.row_index = review::RowIndex::of(&self.inline_rows);
        self.sync_list();
    }

    /// Gives the list the rows' count, where it is scrolled to staying put, and has the
    /// rows measured again (a card or a box changes a row's height).
    fn sync_list(&mut self) {
        let top = self.list.logical_scroll_top();
        self.list
            .reset_with_uniform_height(self.row_count(), self.line_height);
        self.list.scroll_to(top);
    }

    /// Moves to the next (`forward`) or previous hunk, wrapping, and scrolls to it.
    pub fn go_to_hunk(&mut self, forward: bool, cx: &mut Context<Self>) {
        let count = self.model.hunks().len();
        if count == 0 {
            return;
        }
        self.current_hunk = Some(match self.current_hunk {
            None => 0,
            Some(ix) if forward => (ix + 1) % count,
            Some(ix) => (ix + count - 1) % count,
        });
        self.scroll_to_current();
        if let (Some(split), Some(ix)) = (&self.split, self.current_hunk) {
            split.reveal_hunk(&self.model, ix, cx);
        }
        cx.notify();
    }

    fn scroll_to_current(&self) {
        let Some(hunk) = self.current_hunk else {
            return;
        };
        let row = if self.side_by_side {
            self.split_rows
                .iter()
                .position(|r| *r == SplitRow::HunkHeader(hunk))
        } else {
            self.inline_rows
                .iter()
                .position(|r| *r == InlineRow::HunkHeader(hunk))
        };
        if let Some(row) = row {
            self.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            });
        }
    }

    fn emit_hunk(&mut self, index: usize, kind: HunkActionKind, cx: &mut Context<Self>) {
        let Some(patch) = self.model.hunk_patch(index, &self.patch_path) else {
            return;
        };
        self.current_hunk = Some(index);
        cx.emit(match kind {
            HunkActionKind::Stage => DiffEvent::StageHunk { index, patch },
            HunkActionKind::Unstage => DiffEvent::UnstageHunk { index, patch },
            HunkActionKind::Revert => DiffEvent::RevertHunk { index, patch },
        });
    }

    fn gutter_width(&self) -> Pixels {
        let lines = self
            .model
            .old_lines()
            .len()
            .max(self.model.new_lines().len());
        let digits = lines.max(1).to_string().len().max(3);
        px(digits as f32 * 7.8 + 18.)
    }

    // ----- rendering -----

    fn code(
        &mut self,
        old: bool,
        row: u32,
        words: &[Range<usize>],
        bg: Option<Hsla>,
        t: &Theme,
    ) -> StyledText {
        let line = if old {
            self.model.old_lines().get(row as usize)
        } else {
            self.model.new_lines().get(row as usize)
        }
        .cloned()
        .unwrap_or_default();
        let side = if old {
            &mut self.old_side
        } else {
            &mut self.new_side
        };
        let spans = side.spans(row, line.len());
        let (text, map) = expand_tabs(&line);
        let remap = |r: &Range<usize>| {
            map.get(r.start).copied().unwrap_or(text.len())
                ..map.get(r.end).copied().unwrap_or(text.len())
        };
        let spans: Vec<(Range<usize>, HighlightKind)> =
            spans.iter().map(|(r, k)| (remap(r), *k)).collect();
        let words: Vec<Range<usize>> = words.iter().map(remap).collect();
        let runs = styled_runs(text.len(), &spans, &words, bg, t);
        StyledText::new(text).with_highlights(runs)
    }

    fn line_row(
        &mut self,
        number: Option<u32>,
        marker: &'static str,
        kind: LineKind,
        code: StyledText,
        t: &Theme,
    ) -> gpui_kit::Div {
        let (bg, marker_color) = match kind {
            LineKind::Added => (Some(t.editor.diff_added), t.git.added),
            LineKind::Deleted => (Some(t.editor.diff_deleted), t.git.deleted),
            LineKind::Context => (None, t.text.faint),
        };
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .h(t.font.code_line_height)
            .when_some(bg, |this, bg| this.bg(bg))
            .child(
                div()
                    .flex_none()
                    .w(self.gutter_width())
                    .pr(px(10.))
                    .text_right()
                    .text_size(px(12.))
                    .text_color(t.editor.line_number)
                    .children(number.map(|n| (n + 1).to_string())),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(16.))
                    .text_color(marker_color)
                    .child(marker),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(t.syntax.text)
                    // Scrolled sideways: the code moves, its number does not.
                    .child(div().flex_none().ml(-self.h_scroll).child(code)),
            )
    }

    /// How far the inline diff's code is scrolled sideways.
    pub fn sideways_scroll(&self) -> Pixels {
        self.h_scroll
    }

    /// How far the code can scroll sideways: until its longest line ends in view.
    fn max_h_scroll(&self) -> Pixels {
        let content = self.char_width * self.longest as f32 + px(24.);
        (content - self.code_width.get()).max(px(0.))
    }

    /// A sideways scroll of the inline diff (a trackpad's, Shift with a wheel).
    fn scroll_sideways(
        &mut self,
        event: &ScrollEvent,
        line_height: Pixels,
        cx: &mut Context<Self>,
    ) {
        let delta = event.delta.pixel_delta(line_height);
        if delta.x == px(0.) {
            return;
        }
        let next = (self.h_scroll - delta.x).clamp(px(0.), self.max_h_scroll());
        if next != self.h_scroll {
            self.h_scroll = next;
            cx.notify();
        }
    }

    fn hunk_header(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let current = self.current_hunk == Some(ix);
        let label = self.model.hunk_label(ix);
        let actions = self.hunk_actions;
        div()
            .id(("diff-hunk", ix))
            .flex()
            .items_center()
            .gap(px(6.))
            .h(t.font.code_line_height)
            .w_full()
            .pl(self.gutter_width() + px(16.) + self.comment_column_width())
            .pr(px(8.))
            .bg(t.surface.selected_inactive)
            .text_size(px(11.5))
            .text_color(if current { t.text.muted } else { t.text.faint })
            .child(div().flex_1().child(label))
            .when(actions == HunkActions::StageRevert, |this| {
                this.child(
                    Button::new(("diff-revert", ix))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Undo2)
                        .label("Revert")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.emit_hunk(ix, HunkActionKind::Revert, cx)
                        })),
                )
                .child(
                    Button::new(("diff-stage", ix))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Plus)
                        .label("Stage")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.emit_hunk(ix, HunkActionKind::Stage, cx)
                        })),
                )
            })
            .when(actions == HunkActions::Unstage, |this| {
                this.child(
                    Button::new(("diff-unstage", ix))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Minus)
                        .label("Unstage")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.emit_hunk(ix, HunkActionKind::Unstage, cx)
                        })),
                )
            })
            .into_any_element()
    }

    fn fold_row(&self, id: usize, lines: u32, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let hover = t.surface.hover;
        div()
            .id(("diff-fold", id))
            .flex()
            .items_center()
            .gap(px(8.))
            .h(t.font.code_line_height)
            .w_full()
            .pl(self.gutter_width() + px(16.) + self.comment_column_width())
            .bg(t.surface.selected_inactive)
            .text_size(px(11.5))
            .text_color(t.text.faint)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(icon(IconName::ChevronsUpDown, px(12.), t.text.faint))
            .child(format!(
                "{lines} unchanged {}",
                if lines == 1 { "line" } else { "lines" }
            ))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.expanded.insert(id);
                this.rebuild(cx);
                cx.notify();
            }))
            .into_any_element()
    }

    fn render_inline_row(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        match self.inline_rows.get(ix).cloned() {
            Some(InlineRow::HunkHeader(h)) => self.hunk_header(h, cx),
            Some(InlineRow::Fold { id, lines }) => self.fold_row(id, lines, cx),
            Some(InlineRow::Line(line)) => {
                let (old, row, marker) = match line.kind {
                    LineKind::Deleted => (true, line.old_row.unwrap_or(0), "−"),
                    LineKind::Added => (false, line.new_row.unwrap_or(0), "+"),
                    LineKind::Context => (false, line.new_row.unwrap_or(0), ""),
                };
                let word_bg = match line.kind {
                    LineKind::Deleted => Some(t.editor.diff_deleted_word),
                    LineKind::Added => Some(t.editor.diff_added_word),
                    LineKind::Context => None,
                };
                let code = self.code(old, row, &line.words, word_bg, &t);
                // One number column: the new version's numbers only.
                let number = line.new_row;
                let kind = line.kind;
                let line_row = self.line_row(number, marker, kind, code, &t);
                if !self.comments_shown() {
                    return div().flex().w_full().child(line_row).into_any_element();
                }
                // The comment column ("+") comes first; the line's comments and the open
                // box sit under it, as tall as they need.
                let tint = match kind {
                    LineKind::Added => Some(t.editor.diff_added),
                    LineKind::Deleted => Some(t.editor.diff_deleted),
                    LineKind::Context => None,
                };
                let column = self.comment_column(ix, tint, cx);
                let under = self.under_row(ix, cx);
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .child(
                        div()
                            .id(("diff-line", ix))
                            .debug_selector(move || format!("diff-line-{ix}"))
                            .flex()
                            .w_full()
                            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                this.hover_row(ix, *hovered, cx)
                            }))
                            .on_mouse_move(cx.listener(
                                move |this, event: &MouseMoveEvent, _, cx| {
                                    this.pointer_over_row(ix, event, cx)
                                },
                            ))
                            .child(column)
                            .child(line_row),
                    )
                    .children(under)
                    .into_any_element()
            }
            None => div().into_any_element(),
        }
    }

    fn render_split_row(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        match self.split_rows.get(ix).cloned() {
            Some(SplitRow::HunkHeader(h)) => self.hunk_header(h, cx),
            Some(SplitRow::Fold { id, lines }) => self.fold_row(id, lines, cx),
            Some(SplitRow::Pair { left, right, .. }) => {
                let half = |this: &mut Self, half: Option<Half>, old: bool| match half {
                    Some(half) => {
                        let word_bg = match half.kind {
                            LineKind::Deleted => Some(t.editor.diff_deleted_word),
                            LineKind::Added => Some(t.editor.diff_added_word),
                            LineKind::Context => None,
                        };
                        let marker = match half.kind {
                            LineKind::Deleted => "−",
                            LineKind::Added => "+",
                            LineKind::Context => "",
                        };
                        let code = this.code(old, half.row, &half.words, word_bg, &t);
                        this.line_row(Some(half.row), marker, half.kind, code, &t)
                            .into_any_element()
                    }
                    None => div()
                        .flex_1()
                        .min_w_0()
                        .h(t.font.code_line_height)
                        .bg(t.surface.selected_inactive)
                        .into_any_element(),
                };
                let left = half(self, left, true);
                let right = half(self, right, false);
                div()
                    .flex()
                    .w_full()
                    .child(left)
                    .child(glint_ui::vertical_separator())
                    .child(right)
                    .into_any_element()
            }
            None => div().into_any_element(),
        }
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let (added, removed) = self.model.stats();
        let hunks = self.model.hunks().len();
        let position = match (self.current_hunk, hunks) {
            (_, 0) => String::new(),
            (Some(ix), n) => format!("{} of {n}", ix + 1),
            (None, n) => format!("{n} changes"),
        };
        let stats = div()
            .flex_none()
            .flex()
            .gap(px(6.))
            .text_size(t.font.ui_size_sm)
            .child(div().text_color(t.git.added).child(format!("+{added}")))
            .child(div().text_color(t.git.deleted).child(format!("−{removed}")));
        // Side by side has no hunk headers: the current change's actions live here.
        let ix = self.current_hunk.unwrap_or(0);
        let hunk_actions: Vec<IconButton> = if self.split.is_some() && self.current_hunk.is_some() {
            let button = |id: &'static str, name: IconName, tip: &'static str| {
                IconButton::new(id, name).tooltip(tip)
            };
            match self.hunk_actions {
                HunkActions::StageRevert => vec![
                    button("diff-stage", IconName::Plus, "Stage Change").on_click(cx.listener(
                        move |this, _, _, cx| this.emit_hunk(ix, HunkActionKind::Stage, cx),
                    )),
                    button("diff-revert", IconName::Undo2, "Revert Change").on_click(cx.listener(
                        move |this, _, _, cx| this.emit_hunk(ix, HunkActionKind::Revert, cx),
                    )),
                ],
                HunkActions::Unstage => vec![
                    button("diff-unstage", IconName::Minus, "Unstage Change").on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.emit_hunk(ix, HunkActionKind::Unstage, cx)
                        }),
                    ),
                ],
                HunkActions::None => Vec::new(),
            }
        } else {
            Vec::new()
        };
        let mut header = glint_ui::ToolHeader::new("diff-toolbar").divider(true);
        if !self.compact {
            header = header
                .child(FileIcon::for_path(&self.title))
                // The name gives way (…) before the controls do.
                .title(self.title.clone())
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.faint)
                        .child(format!("{} ↔ {}", self.old_label, self.new_label)),
                )
                .trailing(
                    div()
                        .flex_none()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.faint)
                        .child(position),
                );
        }
        header = header.child(stats);
        for button in hunk_actions {
            header = header.action(button);
        }
        // Find Issues, where the diff draws its own bars (the Git tool's diff of the working tree):
        // dimmed, with what it waits for, while a chat finds issues.
        if let Some((label, dimmed)) = self.find_issues_button(cx) {
            header = header.action(
                div().debug_selector(|| "diff-find-issues".into()).child(
                    IconButton::new("diff-find-issues", IconName::Bug)
                        .tooltip(label)
                        .disabled(dimmed)
                        .on_click(cx.listener(|this, _, _, cx| this.find_issues(cx))),
                ),
            );
        }
        header
            .action(
                IconButton::new("diff-prev", IconName::ChevronUp)
                    .tooltip("Previous Change")
                    .disabled(hunks == 0)
                    .on_click(cx.listener(|this, _, _, cx| this.go_to_hunk(false, cx))),
            )
            .action(
                IconButton::new("diff-next", IconName::ChevronDown)
                    .tooltip("Next Change")
                    .disabled(hunks == 0)
                    .on_click(cx.listener(|this, _, _, cx| this.go_to_hunk(true, cx))),
            )
            .action(
                // A little apart from the arrows: words, not an icon.
                div().pl(px(4.)).child(
                    SegmentedControl::new(
                        "diff-mode",
                        if self.compact {
                            ["Inline", "Split"]
                        } else {
                            ["Inline", "Side by side"]
                        },
                    )
                    .selected(usize::from(self.side_by_side))
                    .on_select({
                        let this = cx.entity().downgrade();
                        move |ix, _, cx| {
                            this.update(cx, |this, cx| this.set_side_by_side(ix == 1, cx))
                                .ok();
                        }
                    }),
                ),
            )
            .into_any_element()
    }
}

#[derive(Clone, Copy)]
enum HunkActionKind {
    Stage,
    Unstage,
    Revert,
}

impl Render for DiffView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        self.window = Some(window.window_handle());
        self.send_to = self
            .review
            .as_ref()
            .and_then(|review| send_target(self.window, review.store.read(cx).folder(), cx));
        self.line_height = t.font.code_line_height;
        self.ensure_split(window, cx);
        if std::mem::take(&mut self.reveal_box_later) {
            // This frame measures the open box's row: the next one shows it whole.
            cx.on_next_frame(window, |this, _, cx| this.reveal_box(cx));
        }
        if let Some(field) = self.refocus_from.take()
            && field.is_focused(window)
        {
            window.focus(&self.focus_handle, cx);
        }
        let root = div()
            .id("diff-view")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size)
            .text_color(t.text.secondary)
            .on_action(cx.listener(|this, _: &NextHunk, _, cx| this.go_to_hunk(true, cx)))
            .on_action(cx.listener(|this, _: &PreviousHunk, _, cx| this.go_to_hunk(false, cx)))
            .on_action(cx.listener(|this, _: &ToggleSideBySide, _, cx| {
                let next = !this.side_by_side;
                this.set_side_by_side(next, cx)
            }))
            .on_action(cx.listener(|this, _: &StageCurrentHunk, _, cx| {
                if let Some(ix) = this.current_hunk {
                    let kind = if this.hunk_actions == HunkActions::Unstage {
                        HunkActionKind::Unstage
                    } else {
                        HunkActionKind::Stage
                    };
                    this.emit_hunk(ix, kind, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &RevertCurrentHunk, _, cx| {
                if let (Some(ix), HunkActions::StageRevert) = (this.current_hunk, this.hunk_actions)
                {
                    this.emit_hunk(ix, HunkActionKind::Revert, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ExpandAllUnchanged, _, cx| {
                this.expanded = (0..this.model.fold_count()).collect();
                this.rebuild(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &AddComment, window, cx| {
                this.comment_on_current_change(window, cx)
            }))
            .on_action(cx.listener(|this, _: &SendComments, window, cx| {
                // ⌘↵ in the box comes here too (the field passes it on): the box's comment
                // is saved first, then every comment goes.
                if this.composer.is_some() && this.comments_shown() {
                    this.save_comment(true, window, cx);
                } else {
                    this.send_comments(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &DiscardComments, _, cx| this.discard_comments(cx)))
            // A Changes tab goes across its files: it takes these from its diff.
            .on_action(cx.listener(|this, _: &NextFinding, _, cx| {
                if this.comment_bar {
                    this.go_to_finding(true, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &PreviousFinding, _, cx| {
                if this.comment_bar {
                    this.go_to_finding(false, cx);
                } else {
                    cx.propagate();
                }
            }))
            .child(self.render_toolbar(cx))
            .children(self.render_comment_bar(cx));
        // Sides that agree show the file as it is; only two empty sides (a file
        // in neither, such as an untracked file's index diff) say so instead.
        let nothing = self.model.old_lines().iter().all(|l| l.is_empty())
            && self.model.new_lines().iter().all(|l| l.is_empty());
        if self.model.hunks().is_empty() && nothing {
            return root
                .child(
                    EmptyState::new("No changes")
                        .icon(IconName::FileDiff)
                        .description(format!(
                            "{} and {} are identical.",
                            self.old_label, self.new_label
                        )),
                )
                .into_any_element();
        }
        // Side by side: two real editors and the strip between them.
        if let Some(split) = &self.split {
            let body = div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(div().flex_1().min_w_0().h_full().child(split.left.clone()))
                .child(split.strip(&self.model, cx))
                .child(div().flex_1().min_w_0().h_full().child(split.right.clone()));
            return root.child(body).into_any_element();
        }
        let side_by_side = self.side_by_side;
        // The code font's character width, for how far long lines scroll.
        let font = gpui_kit::font(t.font.code_family.clone());
        let font_id = window.text_system().resolve_font(&font);
        if let Ok(width) = window.text_system().em_advance(font_id, t.font.code_size) {
            self.char_width = width;
        }
        self.h_scroll = self.h_scroll.min(self.max_h_scroll());
        let gutter = self.gutter_width() + px(16.) + self.comment_column_width();
        let measured = self.code_width.clone();
        let line_height = t.font.code_line_height;
        // Rows of their own heights: a line is one line tall, a line with comments or the
        // box under it taller.
        let rows = list(
            self.list.clone(),
            cx.processor(move |this, ix: usize, _window, cx| {
                if side_by_side {
                    this.render_split_row(ix, cx)
                } else {
                    this.render_inline_row(ix, cx)
                }
            }),
        )
        .py(px(6.))
        .size_full();
        root.child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .font_family(t.font.code_family.clone())
                .text_size(t.font.code_size)
                .line_height(t.font.code_line_height)
                .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                    this.scroll_sideways(event, line_height, cx)
                }))
                // A pick dragged along the "+" column ends wherever the button goes up.
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.finish_pick(window, cx)),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.finish_pick(window, cx)),
                )
                .child(rows)
                // How wide the code shows (the line numbers aside).
                .child(
                    gpui_kit::canvas(
                        move |bounds, _, _| measured.set((bounds.size.width - gutter).max(px(0.))),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                ),
        )
        .into_any_element()
    }
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    #[test]
    fn tabs_expand_with_an_offset_map() {
        let (text, map) = expand_tabs("\tx\ty");
        assert_eq!(text, "    x   y");
        assert_eq!(map[1], 4);
        assert_eq!(map[3], 8);
        assert_eq!(map.len(), 5);
        let (plain, map) = expand_tabs("ab");
        assert_eq!(plain, "ab");
        assert_eq!(map, vec![0, 1, 2]);
    }

    #[test]
    fn runs_split_overlaps() {
        let t = Theme::dark();
        let runs = styled_runs(
            10,
            &[(0..4, HighlightKind::Keyword)],
            &[2..6],
            Some(t.editor.diff_added_word),
            &t,
        );
        let ranges: Vec<_> = runs.iter().map(|(r, _)| r.clone()).collect();
        assert_eq!(ranges, vec![0..2, 2..4, 4..6]);
        assert!(runs[1].1.color.is_some() && runs[1].1.background_color.is_some());
        assert!(runs[2].1.color.is_none() && runs[2].1.background_color.is_some());
    }
}
