//! [`Document`]: the shared model behind one or more [`crate::Editor`] views.
//!
//! A document owns the text (a `glint_text::Editor`: buffer, undo history and editing
//! config), the syntax tree, the language, the file path and its disk state, the git
//! gutter hunks and the diagnostics. Views keep their own selections, folds and scroll
//! position; an edit made through one view is broadcast as [`DocumentEvent::Edited`] so the
//! others map their selections and folds through it.

use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use glint_platform::num::signed_diff;
use glint_syntax::textmate;
use glint_syntax::{FoldRange, LanguageId, PairScope, Symbol, SyntaxTree};
use glint_text::{
    Applied, AutoPair, Bias, Buffer, ChangeSet, Edit, EditConfig, IndentStyle, LineEnding, Rope,
    RopeExt, SelectionSet,
};
use gpui_kit::{App, AppContext as _, Context, Entity, EntityId, EventEmitter, SharedString, Task};

use crate::encoding::Encoding;
use crate::io::{
    self as file_io, DiskState, LoadLimits, LoadRefusal, LoadedFile, SaveConflict, SaveOptions,
};
use crate::options::{DEFAULT_SYNTAX_SIZE_LIMIT, EditorOptions};
use crate::syntax_state::{INLINE_REPARSE_BUDGET, SyntaxState, to_syntax_edit};

/// Documents up to this size are parsed on the UI thread when created from text.
const INLINE_PARSE_LIMIT: usize = 256 * 1024;

/// Severity of a [`Diagnostic`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Severity {
    /// An error (red squiggle).
    Error,
    /// A warning (amber squiggle).
    Warning,
    /// Information (sky squiggle).
    Info,
    /// A hint (faint dotted squiggle).
    Hint,
}

/// A problem reported for a range of the document (by a language server or a build).
/// Ranges are byte offsets in the current text; they follow edits until replaced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// Byte range (an empty range marks the character after it).
    pub range: Range<usize>,
    /// Severity.
    pub severity: Severity,
    /// Message shown in hovers and the Problems tool.
    pub message: SharedString,
    /// How the hover card draws the message, when the host read it into lines and code and gave who
    /// says it apart. `message` stays whole for everything else (the status bar, tests).
    pub detail: Option<std::sync::Arc<crate::DiagnosticDetail>>,
}

impl Diagnostic {
    /// A diagnostic.
    pub fn new(range: Range<usize>, severity: Severity, message: impl Into<SharedString>) -> Self {
        Self {
            range,
            severity,
            message: message.into(),
            detail: None,
        }
    }

    /// The diagnostic, drawn in the hover card as `detail` says.
    pub fn with_detail(mut self, detail: crate::DiagnosticDetail) -> Self {
        self.detail = Some(std::sync::Arc::new(detail));
        self
    }
}

/// Kind of a git change shown as a 3px bar in the gutter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HunkKind {
    /// Lines added since the base version (accent bar).
    Added,
    /// Lines modified (amber bar).
    Modified,
    /// Lines deleted (a red marker between `rows.start - 1` and `rows.start`).
    Deleted,
}

/// A git change in buffer rows (`glint_project::git::DiffHunk::rows` maps directly).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct GutterHunk {
    /// What changed.
    pub kind: HunkKind,
    /// Affected rows of the current text (empty for deletions: the deletion sits above
    /// `rows.start`).
    pub rows: Range<usize>,
}

impl GutterHunk {
    /// A hunk.
    pub fn new(kind: HunkKind, rows: Range<usize>) -> Self {
        Self { kind, rows }
    }
}

/// Events of a [`Document`].
#[derive(Clone, Debug)]
pub enum DocumentEvent {
    /// The text changed. `changes` are the change sets in the order they were applied
    /// (each in the coordinates left by the previous one). `origin` is the view that made
    /// the edit (`None` for external edits: reload, LSP, save transforms).
    Edited {
        /// The view that edited, if any.
        origin: Option<EntityId>,
        /// The side of text inserted at a caret where the caret of every other view stays.
        caret_side: Bias,
        /// The applied change sets.
        changes: Arc<[ChangeSet]>,
        /// The buffer version right after these changes (views that already read a
        /// newer text skip them).
        version: u64,
    },
    /// The dirty flag flipped.
    DirtyChanged(bool),
    /// The file was saved.
    Saved,
    /// Saving failed (message for a notification).
    SaveFailed(SharedString),
    /// An asynchronous load finished.
    Loaded,
    /// An asynchronous load failed.
    LoadFailed(SharedString),
    /// The text was reloaded from disk.
    Reloaded,
    /// The file changed on disk while the document had unsaved changes (`true`), or the
    /// conflict was resolved (`false`).
    ConflictChanged(bool),
    /// A reparse finished (highlighting, folding ranges and outline may differ).
    SyntaxChanged,
    /// Diagnostics were replaced.
    DiagnosticsChanged,
    /// Git hunks were replaced.
    HunksChanged,
    /// The path or language changed.
    PathChanged,
    /// The file disappeared from disk (`true`: deleted or moved away outside the
    /// editor; saving writes it again), or is back (`false`).
    DeletedOnDisk(bool),
}

/// Loading state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadState {
    /// Reading the file in the background.
    Loading,
    /// The text is available.
    Ready,
    /// Reading failed; the document is empty and read-only.
    Failed(SharedString),
}

/// The shared model of an open file. Create it with [`Document::new`] (from text) or
/// [`Document::open`] (asynchronous load), as a GPUI entity:
///
/// ```ignore
/// let doc = cx.new(|cx| Document::open("src/main.rs", cx));
/// let editor = cx.new(|cx| Editor::new(doc.clone(), window, cx));
/// let split = cx.new(|cx| Editor::new(doc, window, cx)); // second view, same text
/// ```
pub struct Document {
    text: glint_text::Editor,
    language: Option<LanguageId>,
    grammar: Option<Arc<textmate::Language>>,
    /// Dropping the last strong reference cancels the worker at the next line.
    tokenizing: Option<Arc<()>>,
    syntax: SyntaxState,
    syntax_limit: usize,
    path: Option<PathBuf>,
    /// The file as last loaded, saved or adopted (Keep Mine). Shared with background
    /// saves: a queued save compares against what the previous one left on disk.
    disk: Arc<Mutex<DiskState>>,
    /// Serializes this document's writes; holds the file written last and the version of
    /// the snapshot it got, so an older snapshot that finishes later never lands over it.
    write_gate: Arc<Mutex<Option<(PathBuf, u64)>>>,
    /// The new name a [`Document::save_as`] is writing now. It becomes the path once the
    /// file is there; until then every save goes to it.
    renaming: Option<PathBuf>,
    state: LoadState,
    conflict: bool,
    lossy: bool,
    /// The encoding the file is read and written in. UTF-8's two forms are one
    /// here: the buffer has the byte-order mark (see [`Document::encoding`]).
    encoding: Encoding,
    /// The encoding as last read or written: another one makes the document dirty.
    saved_encoding: Encoding,
    /// The encoding the person reopened the file with; reloads read it the same way.
    load_encoding: Option<Encoding>,
    /// The indentation chosen for this document (the info bar's menu), over the
    /// settings and what was detected; and its tab width.
    indent_choice: Option<IndentStyle>,
    tab_choice: Option<usize>,
    read_only: bool,
    /// Saves in flight.
    saves: usize,
    /// The file was deleted on disk after it was loaded.
    deleted: bool,
    /// Keep Mine is adopting the current disk state (no conflict check meanwhile).
    keeping: bool,
    /// What loading agrees to open (raised by [`Document::open_anyway`]).
    limits: LoadLimits,
    /// Why the last load refused the file (too large, binary, not a file).
    refusal: Option<LoadRefusal>,
    hunks: Arc<[GutterHunk]>,
    diagnostics: Arc<[Diagnostic]>,
    edit_options: EditorOptions,
    last_dirty: bool,
    reparse_task: Option<Task<()>>,
    io_task: Option<Task<()>>,
}

impl EventEmitter<DocumentEvent> for Document {}

impl Document {
    /// An in-memory document (untitled unless [`Document::set_path`] is called).
    pub fn new(text: &str, language: Option<LanguageId>, cx: &mut Context<Self>) -> Self {
        let buffer = Buffer::from_str(text);
        let mut doc = Self::with_buffer(buffer, language, None, cx);
        doc.state = LoadState::Ready;
        doc.reset_syntax(cx);
        doc
    }

    /// Starts loading `path` on the background executor. Until [`DocumentEvent::Loaded`]
    /// the document is empty and read-only. Files above
    /// [`DEFAULT_SYNTAX_SIZE_LIMIT`] are not highlighted.
    pub fn open(path: impl Into<PathBuf>, cx: &mut Context<Self>) -> Self {
        Self::open_with_limit(path, DEFAULT_SYNTAX_SIZE_LIMIT, cx)
    }

    /// [`Document::open`] with a custom syntax size limit.
    pub fn open_with_limit(
        path: impl Into<PathBuf>,
        syntax_limit: usize,
        cx: &mut Context<Self>,
    ) -> Self {
        let path = path.into();
        let mut doc = Self::with_buffer(Buffer::new(), None, Some(path), cx);
        doc.syntax_limit = syntax_limit;
        doc.start_load(cx);
        doc
    }

    fn start_load(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let (syntax_limit, limits) = (self.syntax_limit, self.limits);
        let encoding = self.load_encoding;
        self.state = LoadState::Loading;
        self.refusal = None;
        self.io_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { file_io::load_file_as(&path, syntax_limit, limits, encoding) })
                .await;
            this.update(cx, |doc, cx| doc.finish_load(result, cx)).ok();
        }));
    }

    /// Why the file was not opened (too large, binary, not a regular file), after a
    /// failed load.
    pub fn load_refusal(&self) -> Option<&LoadRefusal> {
        self.refusal.as_ref()
    }

    /// Opens a file that was refused for its size or binary content anyway (the
    /// placeholder's "Open Anyway"); binary files open lossily and read-only.
    pub fn open_anyway(&mut self, cx: &mut Context<Self>) {
        if matches!(self.refusal, Some(LoadRefusal::NotAFile)) {
            return;
        }
        self.limits = LoadLimits::unlimited();
        self.start_load(cx);
        cx.notify();
    }

    fn with_buffer(
        buffer: Buffer,
        language: Option<LanguageId>,
        path: Option<PathBuf>,
        _cx: &mut Context<Self>,
    ) -> Self {
        let mut doc = Self {
            text: glint_text::Editor::new(buffer, EditConfig::default()),
            language,
            grammar: None,
            tokenizing: None,
            syntax: SyntaxState::new(None),
            syntax_limit: DEFAULT_SYNTAX_SIZE_LIMIT,
            path,
            disk: Arc::default(),
            write_gate: Arc::default(),
            renaming: None,
            state: LoadState::Ready,
            conflict: false,
            lossy: false,
            encoding: Encoding::UTF8,
            saved_encoding: Encoding::UTF8,
            load_encoding: None,
            indent_choice: None,
            tab_choice: None,
            read_only: false,
            saves: 0,
            deleted: false,
            keeping: false,
            limits: LoadLimits::default(),
            refusal: None,
            hunks: Arc::from(Vec::new()),
            diagnostics: Arc::from(Vec::new()),
            edit_options: EditorOptions::default(),
            last_dirty: false,
            reparse_task: None,
            io_task: None,
        };
        doc.apply_edit_config();
        doc
    }

    fn finish_load(&mut self, result: io::Result<LoadedFile>, cx: &mut Context<Self>) {
        self.io_task = None;
        match result {
            Ok(file) => {
                self.text = glint_text::Editor::new(file.buffer, EditConfig::default());
                self.grammar = None;
                self.tokenizing = None;
                self.reparse_task = None;
                self.language = file.language;
                self.syntax.cancel_background();
                let parsed = file.syntax.is_some();
                self.syntax.set_tree(file.syntax);
                self.set_disk(file.disk);
                self.lossy = file.lossy;
                self.took_encoding(file.encoding);
                self.state = LoadState::Ready;
                self.last_dirty = false;
                self.apply_edit_config();
                if !parsed {
                    // Loaded without a tree (a reload that recovers from a failed open, or
                    // a parse that failed): parse now when the size limit allows it.
                    self.reset_syntax(cx);
                }
                cx.emit(DocumentEvent::Loaded);
            }
            Err(e) => {
                let message: SharedString = e.to_string().into();
                log::warn!("loading {:?} failed: {message}", self.path);
                self.refusal = file_io::load_refusal(&e).cloned();
                self.state = LoadState::Failed(message.clone());
                cx.emit(DocumentEvent::LoadFailed(message));
            }
        }
        cx.notify();
    }

    // ------------------------------------------------------------------------------------
    // Accessors

    /// The text (LF line endings).
    pub fn text(&self) -> &Rope {
        self.text.rope()
    }

    /// The buffer (versions, line ending, BOM, history).
    pub fn buffer(&self) -> &Buffer {
        self.text.buffer()
    }

    /// The `glint_text` editor holding buffer, history and config. Its selections are
    /// those of the view that edited last; views keep their own.
    pub fn text_editor(&self) -> &glint_text::Editor {
        &self.text
    }

    /// Length in bytes.
    pub fn len(&self) -> usize {
        self.text.rope().len()
    }

    /// Whether the text is empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Number of lines (≥ 1).
    pub fn line_count(&self) -> usize {
        self.text.rope().line_count()
    }

    /// Buffer version (bumped on every change).
    pub fn version(&self) -> u64 {
        self.text.buffer().version()
    }

    /// Unsaved changes.
    pub fn is_dirty(&self) -> bool {
        self.text.buffer().is_dirty() || self.encoding != self.saved_encoding
    }

    /// The file changed on disk while the document was dirty.
    pub fn has_conflict(&self) -> bool {
        self.conflict
    }

    /// The file was deleted (or moved away) on disk since it was loaded.
    pub fn is_deleted_on_disk(&self) -> bool {
        self.deleted
    }

    fn set_deleted(&mut self, deleted: bool, cx: &mut Context<Self>) {
        if self.deleted != deleted {
            self.deleted = deleted;
            cx.emit(DocumentEvent::DeletedOnDisk(deleted));
            cx.notify();
        }
    }

    /// Loading state.
    pub fn load_state(&self) -> &LoadState {
        &self.state
    }

    /// Whether the file is still loading.
    pub fn is_loading(&self) -> bool {
        self.state == LoadState::Loading
    }

    /// Whether edits are accepted (loaded, not lossy, not read-only).
    pub fn is_editable(&self) -> bool {
        self.state == LoadState::Ready && !self.lossy && !self.read_only
    }

    /// Makes the document read-only (or editable again).
    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        self.read_only = read_only;
        cx.notify();
    }

    /// The file was not valid text in its encoding and is shown lossily (read-only).
    /// Reopening it with the encoding it is in ([`Document::reopen_with_encoding`])
    /// shows it right.
    pub fn is_lossy(&self) -> bool {
        self.lossy
    }

    /// The encoding the file was read in and is written in.
    pub fn encoding(&self) -> Encoding {
        match (self.encoding.is_utf8(), self.has_bom()) {
            (true, true) => Encoding::UTF8_BOM,
            (true, false) => Encoding::UTF8,
            (false, _) => self.encoding,
        }
    }

    /// Writes the file in `encoding` from the next save on ("Save with Encoding";
    /// marks the document dirty). The text does not change.
    pub fn set_encoding(&mut self, encoding: Encoding, cx: &mut Context<Self>) {
        self.text
            .buffer_mut()
            .set_bom(encoding == Encoding::UTF8_BOM);
        self.encoding = base_encoding(encoding);
        self.update_dirty(cx);
        cx.notify();
    }

    /// Reads the file again as `encoding` ("Reopen with Encoding"): the bytes on
    /// disk, taken for another encoding. Unsaved changes are replaced (one
    /// undoable step), so callers ask for a save first.
    pub fn reopen_with_encoding(&mut self, encoding: Encoding, cx: &mut Context<Self>) {
        self.load_encoding = Some(encoding);
        if self.state == LoadState::Ready {
            self.reload(cx);
        } else {
            self.start_load(cx);
        }
    }

    /// The encoding a load found is the document's, and what is on disk.
    fn took_encoding(&mut self, encoding: Encoding) {
        self.encoding = base_encoding(encoding);
        self.saved_encoding = self.encoding;
    }

    /// Indents this document with `style` from here on, whatever the settings and
    /// its content say ("Indent Using Spaces", "Indent Using Tabs"). `tab_size`
    /// is the width of a tab with [`IndentStyle::Tabs`] (`None` keeps it).
    pub fn set_indentation(
        &mut self,
        style: IndentStyle,
        tab_size: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.indent_choice = Some(style);
        self.tab_choice = match style {
            // The width of the spaces is the tab's.
            IndentStyle::Spaces(_) => None,
            IndentStyle::Tabs => tab_size.or(self.tab_choice),
        };
        self.apply_edit_config();
        cx.notify();
    }

    /// Shows a tab `size` columns wide in this document ("Change Tab Display
    /// Size"). With spaces, an indent is as wide.
    pub fn set_tab_size(&mut self, size: usize, cx: &mut Context<Self>) {
        self.tab_choice = Some(size.clamp(1, 32));
        if let Some(IndentStyle::Spaces(_)) = self.indent_choice {
            self.indent_choice = Some(IndentStyle::Spaces(size.clamp(1, 32)));
        }
        self.apply_edit_config();
        cx.notify();
    }

    /// Takes the indentation from the content again ("Detect Indentation from
    /// Content"), forgetting what was chosen. Returns what it found; with
    /// nothing to go by, the settings decide.
    pub fn detect_indentation(&mut self, cx: &mut Context<Self>) -> Option<IndentStyle> {
        let found = self.text.buffer_mut().redetect_indent();
        self.indent_choice = found;
        self.tab_choice = None;
        self.apply_edit_config();
        cx.notify();
        found
    }

    /// Removes the spaces and tabs that end lines ("Trim Trailing Whitespace"),
    /// one undoable step.
    pub fn trim_trailing_whitespace(&mut self, cx: &mut Context<Self>) {
        if !self.is_editable() {
            return;
        }
        if let Some(applied) = self.text.trim_trailing_whitespace() {
            self.after_edit(None, vec![applied], cx);
        }
    }

    /// Rewrites the indentation of every line as `to` ("Convert Indentation to
    /// Spaces" / "to Tabs"), one undoable step, and indents with it from here on.
    /// A line's leading spaces and tabs keep their width in columns: tabs become
    /// that many spaces, or spaces become tabs with spaces for the rest.
    pub fn convert_indentation(&mut self, to: IndentStyle, cx: &mut Context<Self>) {
        if !self.is_editable() {
            return;
        }
        let tab = self.tab_size().max(1);
        let rope = self.text.rope();
        let mut edits = Vec::new();
        for row in 0..rope.line_count() {
            let range = rope.line_range(row);
            let line = rope.text_in(range.clone());
            let indent_len = line
                .bytes()
                .take_while(|byte| *byte == b' ' || *byte == b'\t')
                .count();
            if indent_len == 0 {
                continue;
            }
            let indent = &line[..indent_len];
            let columns = indent.bytes().fold(0, |column, byte| match byte {
                b'\t' => column + tab - column % tab,
                _ => column + 1,
            });
            let converted = match to {
                IndentStyle::Spaces(_) => " ".repeat(columns),
                IndentStyle::Tabs => {
                    format!(
                        "{}{}",
                        "\t".repeat(columns / tab),
                        " ".repeat(columns % tab)
                    )
                }
            };
            if converted != indent {
                edits.push(Edit::new(
                    range.start..range.start + indent_len,
                    converted.as_str(),
                ));
            }
        }
        if let Ok(changes) = ChangeSet::from_vec(edits)
            && !changes.is_empty()
            && let Ok(applied) = self.text.apply_outside_changes(changes)
        {
            self.after_edit(None, vec![applied], cx);
        }
        let style = match to {
            IndentStyle::Spaces(_) => IndentStyle::Spaces(tab),
            IndentStyle::Tabs => IndentStyle::Tabs,
        };
        self.set_indentation(style, Some(tab), cx);
    }

    /// The file path.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Sets the path (Save As); re-detects the language when none was set explicitly.
    pub fn set_path(&mut self, path: impl Into<PathBuf>, cx: &mut Context<Self>) {
        let path = path.into();
        let detected = file_io::detect_language(&path, self.text.rope());
        self.path = Some(path);
        if detected != self.language {
            self.set_language(detected, cx);
        }
        cx.emit(DocumentEvent::PathChanged);
        cx.notify();
    }

    /// File name for tabs ("Untitled" without a path).
    pub fn title(&self) -> SharedString {
        self.path
            .as_deref()
            .and_then(Path::file_name)
            .map(|n| SharedString::from(n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "Untitled".into())
    }

    /// Disk state when the document was last loaded or saved.
    pub fn disk_state(&self) -> DiskState {
        self.disk
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set_disk(&mut self, state: DiskState) {
        *self.disk.lock().unwrap_or_else(PoisonError::into_inner) = state;
    }

    /// The language.
    pub fn language(&self) -> Option<LanguageId> {
        self.language
    }

    /// Changes the language (re-parses).
    pub fn set_language(&mut self, language: Option<LanguageId>, cx: &mut Context<Self>) {
        self.set_language_mode(language, None, cx);
    }

    /// The pack supplying syntax colors. Built-in metadata such as LaTeX's comment token
    /// may still be present in [`Self::language`].
    pub fn grammar(&self) -> Option<&Arc<textmate::Language>> {
        self.grammar.as_ref()
    }

    /// The language at `offset`: an embedded one inside its own part of the file.
    pub(crate) fn language_at(&self, offset: usize) -> Option<LanguageId> {
        self.syntax_tree()
            .map(|tree| tree.language_at(offset))
            .or(self.language)
    }

    /// The line and block comment tokens of `language`. A pack's own come first; it may
    /// leave them to a language Glint knows by the same id.
    pub(crate) fn comment_tokens(
        &self,
        language: Option<LanguageId>,
    ) -> (Option<&str>, Option<(&str, &str)>) {
        let pack = self.grammar.as_ref().map(|grammar| &grammar.comments);
        let line = pack
            .and_then(|comments| comments.line.as_deref())
            .or_else(|| language?.line_comment());
        let block = pack
            .and_then(|comments| comments.block.as_ref())
            .map(|(open, close)| (open.as_str(), close.as_str()))
            .or_else(|| language?.block_comment());
        (line, block)
    }

    /// The language as presented to the person working with this document.
    pub fn language_name(&self) -> &str {
        self.grammar.as_ref().map_or_else(
            || self.language.map_or("Plain Text", LanguageId::name),
            |g| &g.label,
        )
    }

    /// The selected id for per-language editor settings, including an extension's language.
    pub fn language_id(&self) -> Option<&str> {
        self.grammar
            .as_ref()
            .map(|g| g.id.as_str())
            .or_else(|| self.language.map(LanguageId::as_str))
    }

    /// Change the editor's language and its optional grammar together. A built-in parser
    /// always takes priority, even while its first parse is pending.
    pub fn set_language_mode(
        &mut self,
        language: Option<LanguageId>,
        grammar: Option<Arc<textmate::Language>>,
        cx: &mut Context<Self>,
    ) {
        let grammar = grammar.filter(|_| !language.is_some_and(LanguageId::has_grammar));
        if self.language == language
            && match (&self.grammar, &grammar) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            }
        {
            return;
        }
        self.language = language;
        self.grammar = grammar;
        self.apply_edit_config();
        self.reset_syntax(cx);
        cx.emit(DocumentEvent::PathChanged);
        cx.notify();
    }

    /// The line ending used when saving.
    pub fn line_ending(&self) -> LineEnding {
        self.text.buffer().line_ending()
    }

    /// Changes the line ending used when saving (marks the document dirty).
    pub fn set_line_ending(&mut self, ending: LineEnding, cx: &mut Context<Self>) {
        self.text.buffer_mut().set_line_ending(ending);
        self.update_dirty(cx);
        cx.notify();
    }

    /// Whether the file has a UTF-8 BOM.
    pub fn has_bom(&self) -> bool {
        self.text.buffer().has_bom()
    }

    /// The effective indentation (detected or configured).
    pub fn indent_style(&self) -> IndentStyle {
        let config = self.text.config();
        if config.insert_spaces {
            IndentStyle::Spaces(config.tab())
        } else {
            IndentStyle::Tabs
        }
    }

    /// The tab width.
    pub fn tab_size(&self) -> usize {
        self.text.config().tab()
    }

    /// The syntax tree (`None` without a language or above the size limit).
    pub fn syntax_tree(&self) -> Option<&SyntaxTree> {
        self.syntax.tree()
    }

    /// Counter bumped whenever highlighting may have changed.
    pub fn syntax_generation(&self) -> u64 {
        self.syntax.generation()
    }

    /// Whether syntax highlighting is active.
    pub fn is_highlighted(&self) -> bool {
        self.syntax.tree().is_some() || self.syntax.textmate().is_some()
    }

    /// Whether highlighting was skipped because the document exceeds the size limit.
    pub fn exceeds_syntax_limit(&self) -> bool {
        self.language_id().is_some() && self.len() > self.syntax_limit
    }

    /// The syntax size limit in bytes.
    pub fn syntax_limit(&self) -> usize {
        self.syntax_limit
    }

    /// Changes the syntax size limit (enables or disables highlighting).
    pub fn set_syntax_limit(&mut self, limit: usize, cx: &mut Context<Self>) {
        if self.syntax_limit != limit {
            self.syntax_limit = limit;
            let wants = self.language_id().is_some() && self.len() <= limit;
            if wants != (self.is_highlighted() || self.tokenizing.is_some()) {
                self.reset_syntax(cx);
            }
        }
    }

    pub(crate) fn highlights_into(
        &self,
        range: Range<usize>,
        out: &mut Vec<glint_syntax::HighlightSpan>,
    ) {
        self.syntax.highlights_into(self.text.rope(), range, out);
    }

    /// Folding ranges (cached per syntax generation; empty without syntax).
    pub fn folding_ranges(&mut self) -> Arc<[FoldRange]> {
        self.syntax.folding_ranges()
    }

    /// The symbols enclosing `offset`, outermost first (for breadcrumbs). Walks the
    /// syntax tree's ancestors at `offset` (O(depth)), so it is cheap on every
    /// keystroke; the whole outline is not computed.
    pub fn symbol_path_at(&self, offset: usize) -> Vec<Symbol> {
        match self.syntax.tree() {
            Some(tree) => tree.symbols_at(self.text.rope(), offset),
            None => Vec::new(),
        }
    }

    /// A snapshot to compute the outline off the main thread: the tree, the text and
    /// the syntax generation it belongs to (`None` without syntax).
    pub fn outline_snapshot(&self) -> Option<(SyntaxTree, Rope, u64)> {
        let tree = self.syntax.tree()?.clone();
        Some((tree, self.text.rope().clone(), self.syntax.generation()))
    }

    /// Git hunks for the gutter.
    pub fn diff_hunks(&self) -> &Arc<[GutterHunk]> {
        &self.hunks
    }

    /// Replaces the git hunks (computed by the app from the HEAD text).
    pub fn set_diff_hunks(&mut self, hunks: Vec<GutterHunk>, cx: &mut Context<Self>) {
        self.hunks = hunks.into();
        cx.emit(DocumentEvent::HunksChanged);
        cx.notify();
    }

    /// Diagnostics, sorted by range start.
    pub fn diagnostics(&self) -> &Arc<[Diagnostic]> {
        &self.diagnostics
    }

    /// Replaces the diagnostics (ranges are clamped to the text).
    pub fn set_diagnostics(&mut self, mut diagnostics: Vec<Diagnostic>, cx: &mut Context<Self>) {
        let len = self.len();
        for d in &mut diagnostics {
            d.range.start = d.range.start.min(len);
            d.range.end = d.range.end.clamp(d.range.start, len);
        }
        diagnostics.sort_by_key(|d| (d.range.start, d.severity));
        self.diagnostics = diagnostics.into();
        cx.emit(DocumentEvent::DiagnosticsChanged);
        cx.notify();
    }

    /// Error / warning / other counts for the problems widget.
    pub fn problem_counts(&self) -> (usize, usize, usize) {
        let mut counts = (0, 0, 0);
        for d in self.diagnostics.iter() {
            match d.severity {
                Severity::Error => counts.0 += 1,
                Severity::Warning => counts.1 += 1,
                _ => counts.2 += 1,
            }
        }
        counts
    }

    // ------------------------------------------------------------------------------------
    // Editing

    /// Applies the editing parts of `options` (tab size, auto-closing, …).
    pub fn set_edit_options(&mut self, options: &EditorOptions, cx: &mut Context<Self>) {
        let limit_changed = options.syntax_size_limit != self.syntax_limit;
        self.edit_options = options.clone();
        self.apply_edit_config();
        if limit_changed {
            self.set_syntax_limit(options.syntax_size_limit, cx);
        }
        cx.notify();
    }

    fn apply_edit_config(&mut self) {
        let o = &self.edit_options;
        let mut config = EditConfig {
            tab_size: o.tab(),
            insert_spaces: o.insert_spaces,
            auto_closing_brackets: o.auto_closing_brackets,
            auto_closing_quotes: o.auto_closing_quotes,
            auto_surround: o.auto_surround,
            auto_indent: o.auto_indent,
            word_separators: o.word_separators.clone(),
            empty_selection_clipboard: o.empty_selection_clipboard,
            ..EditConfig::default()
        };
        if let Some(language) = self.language {
            let (brackets, pairs) = language_pairs(language);
            if !brackets.is_empty() {
                config.brackets = brackets;
            }
            if !pairs.is_empty() {
                config.auto_pairs = pairs;
            }
            config.enter_rules = enter_rules(language);
        }
        if o.detect_indentation
            && let Some(style) = self.text.buffer().detected_indent()
        {
            config = config.with_indent(style);
        }
        // What the person chose for this document beats both.
        if let Some(style) = self.indent_choice {
            config = config.with_indent(style);
        }
        if let Some(tab) = self.tab_choice {
            config.tab_size = tab;
        }
        self.text.set_config(config);
    }

    fn reset_syntax(&mut self, cx: &mut Context<Self>) {
        self.syntax.cancel_background();
        self.reparse_task = None;
        self.tokenizing = None;
        if self.grammar.is_some() {
            self.syntax.set_tree(None);
            self.tokenize(cx);
            return;
        }
        let language = self.language.filter(|_| self.len() <= self.syntax_limit);
        let Some(language) = language else {
            self.syntax.set_tree(None);
            return;
        };
        // A small file parses on the spot, unless its grammar is used for the first time
        // (a language chosen in the picker): compiling its queries could take a few
        // hundred milliseconds, so that parse goes to the background like a large one.
        if self.len() <= INLINE_PARSE_LIMIT && language.is_ready() {
            self.syntax.set_tree(file_io::parse_if_allowed(
                Some(language),
                self.text.rope(),
                usize::MAX,
            ));
            return;
        }
        // Large file: parse off the UI thread.
        self.syntax.set_tree(None);
        let rope = self.text.rope().clone();
        let version = self.version();
        self.reparse_task = Some(cx.spawn(async move |this, cx| {
            let tree = cx
                .background_executor()
                .spawn(async move { file_io::parse_if_allowed(Some(language), &rope, usize::MAX) })
                .await;
            this.update(cx, |doc, cx| {
                if doc.version() == version && doc.language == Some(language) {
                    doc.syntax.set_tree(tree);
                    cx.emit(DocumentEvent::SyntaxChanged);
                    cx.notify();
                } else {
                    doc.reset_syntax(cx);
                }
            })
            .ok();
        }));
    }

    /// Runs a text command for a view: loads the view's selections, runs `f` (which pushes
    /// every `Applied` it gets into the vector), stores the resulting selections back and
    /// broadcasts the edit. Edits are dropped when the document is not editable.
    pub(crate) fn run<R>(
        &mut self,
        origin: Option<EntityId>,
        selections: &mut SelectionSet,
        f: impl FnOnce(&mut glint_text::Editor, &mut Vec<Applied>) -> R,
        cx: &mut Context<Self>,
    ) -> R {
        if &self.text.selections().clone() != selections {
            self.text.set_selections(selections.clone());
        }
        let version = self.version();
        let mut applied = Vec::new();
        let result = f(&mut self.text, &mut applied);
        if self.version() != version && !self.is_editable() {
            // Should not happen: views check `is_editable` first. Roll back defensively.
            while self.version() != version {
                if self.text.undo().is_none() {
                    break;
                }
            }
            applied.clear();
        }
        *selections = self.text.selections().clone();
        if self.version() != version {
            self.after_edit(origin, applied, cx);
        }
        result
    }

    /// Types `text` at every caret of a view (auto-closing pairs are suppressed inside
    /// strings and comments, following the language's `notIn` rules).
    pub(crate) fn type_text(
        &mut self,
        origin: Option<EntityId>,
        selections: &mut SelectionSet,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let suppressed = self.suppressed_pair(selections, text);
        let saved = suppressed.map(|pair| {
            let config = self.text.config().clone();
            let mut without = config.clone();
            without.auto_pairs.retain(|p| *p != pair);
            self.text.set_config(without);
            config
        });
        let version = self.version();
        self.run(origin, selections, |e, out| out.extend(e.insert(text)), cx);
        if let Some(config) = saved {
            self.text.set_config(config);
        }
        self.version() != version
    }

    fn suppressed_pair(&self, selections: &SelectionSet, text: &str) -> Option<AutoPair> {
        let mut chars = text.chars();
        let ch = chars.next()?;
        if chars.next().is_some() {
            return None;
        }
        let language = self.language?;
        let tree = self.syntax.tree()?;
        let pair = self.text.config().pair_for_open(ch)?;
        let rule = language
            .auto_pairs()
            .iter()
            .find(|p| p.open.len() == ch.len_utf8() && p.open.starts_with(ch))?;
        if rule.not_in.is_empty() {
            return None;
        }
        let head = selections.primary().head;
        let scope: Option<PairScope> = tree.scope_at(self.text.rope(), head);
        scope.filter(|s| rule.not_in.contains(s)).map(|_| pair)
    }

    /// Undoes a document transaction from a view without a text selection.
    pub fn undo(&mut self, cx: &mut Context<Self>) -> bool {
        self.history(glint_text::Editor::undo, cx)
    }

    /// Redoes a document transaction from a view without a text selection.
    pub fn redo(&mut self, cx: &mut Context<Self>) -> bool {
        self.history(glint_text::Editor::redo, cx)
    }

    fn history(
        &mut self,
        step: fn(&mut glint_text::Editor) -> Option<Applied>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_editable() {
            return false;
        }
        let Some(applied) = step(&mut self.text) else {
            return false;
        };
        self.after_edit(None, vec![applied], cx);
        true
    }

    /// Applies an external change set (LSP edit, formatter) as one undo step.
    pub fn edit(&mut self, changes: ChangeSet, cx: &mut Context<Self>) -> bool {
        if !self.is_editable() {
            return false;
        }
        match self.text.apply_outside_changes(changes) {
            Ok(applied) if !applied.changes.is_empty() => {
                self.after_edit(None, vec![applied], cx);
                true
            }
            Ok(_) => false,
            Err(e) => {
                log::warn!("rejected external edit: {e}");
                false
            }
        }
    }

    /// Replaces the whole text (minimal diff, one undo step).
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        if !self.is_editable() {
            return false;
        }
        let changes = self.text.buffer().changes_to(text);
        self.edit(changes, cx)
    }

    fn after_edit(
        &mut self,
        origin: Option<EntityId>,
        applied: Vec<Applied>,
        cx: &mut Context<Self>,
    ) {
        self.after_edit_to_side(origin, Bias::Right, applied, cx);
    }

    fn after_edit_to_side(
        &mut self,
        origin: Option<EntityId>,
        caret_side: Bias,
        applied: Vec<Applied>,
        cx: &mut Context<Self>,
    ) {
        let mut changes = Vec::with_capacity(applied.len());
        for a in applied {
            if a.changes.is_empty() {
                continue;
            }
            let edits: Vec<glint_syntax::TextEdit> = a.edits.iter().map(to_syntax_edit).collect();
            self.syntax.edit(&edits);
            self.map_diagnostics(&a.changes);
            self.shift_hunks(&a.edits);
            changes.push(a.changes);
        }
        if changes.is_empty() {
            // The version moved without a reported change set (should not happen): make
            // every view resynchronize from scratch.
            self.reset_syntax(cx);
        } else {
            self.schedule_reparse(cx);
        }
        cx.emit(DocumentEvent::Edited {
            origin,
            caret_side,
            changes: changes.into(),
            version: self.version(),
        });
        self.update_dirty(cx);
        cx.notify();
    }

    fn map_diagnostics(&mut self, changes: &ChangeSet) {
        if self.diagnostics.is_empty() {
            return;
        }
        let mapped: Vec<Diagnostic> = self
            .diagnostics
            .iter()
            .map(|d| {
                let mut d = d.clone();
                if d.range.is_empty() {
                    let o = changes.map_offset(d.range.start, Bias::Left);
                    d.range = o..o;
                } else {
                    let start = changes.map_offset(d.range.start, Bias::Left);
                    let end = changes.map_offset(d.range.end, Bias::Right).max(start);
                    d.range = start..end;
                }
                d
            })
            .collect();
        self.diagnostics = mapped.into();
    }

    fn shift_hunks(&mut self, edits: &[glint_text::TextEdit]) {
        if self.hunks.is_empty() {
            return;
        }
        let mut hunks: Vec<GutterHunk> = self.hunks.to_vec();
        for e in edits {
            let delta = signed_diff(e.new_end_point.row, e.old_end_point.row);
            if delta == 0 {
                continue;
            }
            let at = e.start_point.row;
            for h in &mut hunks {
                let shift = |r: usize| {
                    if r > at {
                        r.saturating_add_signed(delta).max(at + 1)
                    } else {
                        r
                    }
                };
                h.rows = shift(h.rows.start)..shift(h.rows.end).max(shift(h.rows.start));
            }
        }
        self.hunks = hunks.into();
    }

    /// Edits share the last completed snapshot. A replacement task invalidates both the
    /// foreground continuation and the worker that can still be inside a pattern.
    fn tokenize(&mut self, cx: &mut Context<Self>) {
        let Some(language) = self.grammar.as_ref() else {
            return;
        };
        self.tokenizing = None;
        self.reparse_task = None;
        if self.exceeds_syntax_limit() {
            self.syntax.set_tree(None);
            return;
        }
        let mut snapshot = self
            .syntax
            .textmate()
            .cloned()
            .unwrap_or_else(|| textmate::Snapshot::new(language.clone()));
        let active = Arc::downgrade(self.tokenizing.insert(Arc::new(())));
        let text = self.text.rope().clone();
        let version = self.version();
        self.reparse_task = Some(cx.spawn(async move |this, cx| {
            let worker = active.clone();
            let parsed = cx
                .background_executor()
                .spawn(async move {
                    snapshot
                        .reparse(&text, || worker.strong_count() == 0)
                        .map(|complete| complete.then_some(snapshot))
                })
                .await;
            this.update(cx, |doc, cx| {
                if active.strong_count() == 0 || doc.version() != version {
                    return;
                }
                doc.tokenizing = None;
                match parsed {
                    Ok(Some(snapshot)) => doc.syntax.set_textmate(snapshot),
                    Err(error) => log::warn!("{error}"),
                    Ok(None) => return,
                }
                cx.emit(DocumentEvent::SyntaxChanged);
                cx.notify();
            })
            .ok();
        }));
    }

    fn schedule_reparse(&mut self, cx: &mut Context<Self>) {
        if self.grammar.is_some() {
            self.tokenize(cx);
            return;
        }
        if !self.syntax.is_stale() {
            return;
        }
        let rope = self.text.rope().clone();
        if self.syntax.reparse_inline(&rope, INLINE_REPARSE_BUDGET) {
            return;
        }
        let Some(mut tree) = self.syntax.begin_background() else {
            // A reparse is running; it picks up these edits when it finishes.
            return;
        };
        self.reparse_task = Some(cx.spawn(async move |this, cx| {
            let parsed = cx
                .background_executor()
                .spawn(async move {
                    tree.reparse(&rope);
                    tree
                })
                .await;
            this.update(cx, |doc, cx| {
                let again = doc.syntax.finish_background(parsed);
                doc.reparse_task = None;
                cx.emit(DocumentEvent::SyntaxChanged);
                cx.notify();
                if again {
                    doc.schedule_reparse(cx);
                }
            })
            .ok();
        }));
    }

    fn update_dirty(&mut self, cx: &mut Context<Self>) {
        let dirty = self.is_dirty();
        if dirty != self.last_dirty {
            self.last_dirty = dirty;
            cx.emit(DocumentEvent::DirtyChanged(dirty));
        }
    }

    // ------------------------------------------------------------------------------------
    // Saving and reloading

    /// Whether a save is in flight.
    pub fn is_saving(&self) -> bool {
        self.saves > 0
    }

    /// Saves to the document's path: applies the save transforms as one undo step, then
    /// writes atomically on the background executor (line ending and BOM preserved).
    ///
    /// The write is refused with a [`SaveConflict`] error (see
    /// [`file_io::is_save_conflict`]) when the file changed on disk since it was loaded
    /// or last saved, so another program's change is never overwritten silently; a
    /// deleted file is simply written again. [`Document::save_overwriting`] skips the
    /// check. A text with characters the file's encoding lacks is refused too, with an
    /// [`Unencodable`](file_io::Unencodable) error. Saves of one document never overtake each other: the newest snapshot is
    /// what ends up on disk.
    pub fn save(&mut self, options: SaveOptions, cx: &mut Context<Self>) -> Task<io::Result<()>> {
        self.save_checked(options, true, cx)
    }

    /// [`Document::save`] without the disk check ("Overwrite" after a conflict).
    pub fn save_overwriting(
        &mut self,
        options: SaveOptions,
        cx: &mut Context<Self>,
    ) -> Task<io::Result<()>> {
        self.save_checked(options, false, cx)
    }

    fn save_checked(
        &mut self,
        options: SaveOptions,
        check: bool,
        cx: &mut Context<Self>,
    ) -> Task<io::Result<()>> {
        let Some(path) = self.renaming.clone().or_else(|| self.path.clone()) else {
            return Task::ready(Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the document has no path",
            )));
        };
        self.save_to(path, options, check, cx)
    }

    /// Saves to `path` and makes it the document's path once the file is written. When it
    /// cannot be, the document keeps the path it had.
    pub fn save_as(
        &mut self,
        path: impl Into<PathBuf>,
        options: SaveOptions,
        cx: &mut Context<Self>,
    ) -> Task<io::Result<()>> {
        self.save_to(path.into(), options, true, cx)
    }

    fn save_to(
        &mut self,
        path: PathBuf,
        options: SaveOptions,
        check: bool,
        cx: &mut Context<Self>,
    ) -> Task<io::Result<()>> {
        if self.state != LoadState::Ready {
            return Task::ready(Err(io::Error::other("the document is not loaded")));
        }
        if self.lossy {
            return Task::ready(Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "the file is not valid {}; saving would change it",
                    self.encoding().name()
                ),
            )));
        }
        let transforms = file_io::save_changes(self.text.rope(), &options);
        if !transforms.is_empty()
            && let Ok(applied) = self.text.apply_outside_changes(transforms)
        {
            // The final newline goes in after a caret at the end of the file: whoever types
            // and saves goes on typing on the same line.
            self.after_edit_to_side(None, Bias::Left, vec![applied], cx);
        }
        // A new name was chosen in the save dialog (which already asked about replacing an
        // existing file): nothing to compare against.
        let renames = self.path.as_deref() != Some(path.as_path());
        let check = check && !renames;
        if renames {
            self.renaming = Some(path.clone());
        }
        let snapshot = self.text.buffer().snapshot();
        let version = snapshot.version();
        let encoding = self.encoding;
        let disk = Arc::clone(&self.disk);
        let gate = Arc::clone(&self.write_gate);
        self.saves += 1;
        cx.spawn(async move |this, cx| {
            let write_path = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    write_snapshot(&write_path, &snapshot, encoding, check, &disk, &gate)
                })
                .await;
            this.update(cx, |doc, cx| {
                if renames {
                    doc.finish_renaming(path, matches!(result, Ok(Some(_))), cx);
                }
                doc.finish_save(version, encoding, result, cx)
            })
            .map_err(|_| io::Error::other("the document was closed"))?
        })
    }

    /// A save under the new name `path` ended: the document answers for it if it was `written`.
    fn finish_renaming(&mut self, path: PathBuf, written: bool, cx: &mut Context<Self>) {
        if self.renaming.as_ref() == Some(&path) {
            self.renaming = None;
        }
        // A save that began before the first one ended finds the name already taken over.
        if written && self.path.as_ref() != Some(&path) {
            self.set_path(path, cx);
        }
    }

    fn finish_save(
        &mut self,
        version: u64,
        encoding: Encoding,
        result: io::Result<Option<DiskState>>,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        self.saves = self.saves.saturating_sub(1);
        match result {
            Ok(written) => {
                if written.is_some() && self.version() == version {
                    self.text.buffer_mut().mark_saved();
                }
                if written.is_some() {
                    if self.saved_encoding != encoding {
                        // The file is in this encoding from now on, also for a reload.
                        self.load_encoding = Some(encoding).filter(|e| !e.is_utf8());
                    }
                    self.saved_encoding = encoding;
                }
                if written.is_some() {
                    self.set_deleted(false, cx);
                }
                if self.conflict {
                    self.conflict = false;
                    cx.emit(DocumentEvent::ConflictChanged(false));
                }
                cx.emit(DocumentEvent::Saved);
                self.update_dirty(cx);
                cx.notify();
                Ok(())
            }
            Err(e) if file_io::is_save_conflict(&e) => {
                // The caller asks what to do (Overwrite / Reload); not a failure to report.
                if !self.conflict && self.is_dirty() {
                    self.conflict = true;
                    cx.emit(DocumentEvent::ConflictChanged(true));
                }
                cx.notify();
                Err(e)
            }
            // Also a question of the caller's: another encoding, or another text.
            Err(e) if file_io::unencodable(&e).is_some() => {
                cx.notify();
                Err(e)
            }
            Err(e) => {
                cx.emit(DocumentEvent::SaveFailed(e.to_string().into()));
                cx.notify();
                Err(e)
            }
        }
    }

    /// Call when the file may have changed on disk (watcher event, window focus): reloads
    /// a clean document, flags a conflict on a dirty one.
    pub fn check_disk(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        // A refused file (too large, binary) stays refused until "Open Anyway"; a file
        // that failed because it was missing recovers when it appears.
        if self.state == LoadState::Loading
            || self.refusal.is_some()
            || self.is_saving()
            || self.keeping
        {
            return;
        }
        let known = self.disk_state();
        self.io_task = Some(cx.spawn(async move |this, cx| {
            let state = cx
                .background_executor()
                .spawn(async move { DiskState::of(&path) })
                .await;
            this.update(cx, |doc, cx| {
                doc.io_task = None;
                let Ok(state) = state else {
                    return;
                };
                if !state.exists {
                    // Deleted or moved away outside the editor: say so on the tab.
                    if known.exists {
                        doc.set_deleted(true, cx);
                    }
                    return;
                }
                doc.set_deleted(false, cx);
                // Permissions can change without a write. Keep the saved
                // content stamp for conflict checks, even on a dirty file.
                if state.readonly != known.readonly {
                    doc.disk
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .readonly = state.readonly;
                    cx.notify();
                }
                if !state.differs_from(&known) {
                    return;
                }
                if doc.is_dirty() {
                    if !doc.conflict {
                        doc.conflict = true;
                        cx.emit(DocumentEvent::ConflictChanged(true));
                        cx.notify();
                    }
                } else {
                    doc.reload(cx);
                }
            })
            .ok();
        }));
    }

    /// Reloads the file, discarding unsaved changes (one undoable step).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        self.keeping = false;
        let limits = self.limits;
        let encoding = self.load_encoding;
        self.io_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let file = file_io::load_file_as(&path, 0, limits, encoding)?;
                    let text = file.buffer.text().to_string();
                    Ok::<_, io::Error>((file, text))
                })
                .await;
            this.update(cx, |doc, cx| {
                doc.io_task = None;
                match result {
                    Ok((file, text)) => doc.finish_reload(file, &text, cx),
                    Err(e) => cx.emit(DocumentEvent::LoadFailed(e.to_string().into())),
                }
            })
            .ok();
        }));
    }

    fn finish_reload(&mut self, file: LoadedFile, text: &str, cx: &mut Context<Self>) {
        if self.state != LoadState::Ready {
            self.finish_load(Ok(file), cx);
            return;
        }
        self.lossy = file.lossy;
        if let Some(applied) = self.text.set_text(text) {
            self.after_edit(None, vec![applied], cx);
        }
        // The file may have crossed the syntax size limit on disk.
        let wants_syntax = self.language.is_some() && self.len() <= self.syntax_limit;
        if self.grammar.is_none() && wants_syntax != self.syntax.tree().is_some() {
            self.reset_syntax(cx);
        }
        self.text
            .buffer_mut()
            .set_line_ending(file.buffer.line_ending());
        self.text.buffer_mut().set_bom(file.buffer.has_bom());
        self.text.buffer_mut().mark_saved();
        self.took_encoding(file.encoding);
        self.set_disk(file.disk);
        self.set_deleted(false, cx);
        if self.conflict {
            self.conflict = false;
            cx.emit(DocumentEvent::ConflictChanged(false));
        }
        cx.emit(DocumentEvent::Reloaded);
        self.update_dirty(cx);
        cx.notify();
    }

    /// Resolves a conflict by keeping the local text: the file's current disk state is
    /// adopted, so the next save overwrites it on purpose and only a newer external
    /// change raises a new conflict.
    pub fn keep_local(&mut self, cx: &mut Context<Self>) {
        if !self.conflict {
            return;
        }
        self.conflict = false;
        cx.emit(DocumentEvent::ConflictChanged(false));
        cx.notify();
        let Some(path) = self.path.clone() else {
            return;
        };
        self.keeping = true;
        self.io_task = Some(cx.spawn(async move |this, cx| {
            let state = cx
                .background_executor()
                .spawn(async move { DiskState::of(&path) })
                .await;
            this.update(cx, |doc, _| {
                doc.io_task = None;
                doc.keeping = false;
                if let Ok(state) = state {
                    doc.set_disk(state);
                }
            })
            .ok();
        }));
    }
}

/// UTF-8's two forms as one (the buffer has the byte-order mark).
fn base_encoding(encoding: Encoding) -> Encoding {
    if encoding.is_utf8() {
        Encoding::UTF8
    } else {
        encoding
    }
}

/// The background half of a save: one write at a time per document; skipped when a
/// newer snapshot was written to `path` already (`Ok(None)`); refused with [`SaveConflict`]
/// when `check` is set and the file changed on disk since the known state.
fn write_snapshot(
    path: &Path,
    snapshot: &glint_text::BufferSnapshot,
    encoding: Encoding,
    check: bool,
    disk: &Mutex<DiskState>,
    gate: &Mutex<Option<(PathBuf, u64)>>,
) -> io::Result<Option<DiskState>> {
    let mut written = gate.lock().unwrap_or_else(PoisonError::into_inner);
    let version = snapshot.version();
    if written
        .as_ref()
        .is_some_and(|(file, newest)| file == path && *newest > version)
    {
        return Ok(None);
    }
    if check {
        let known = disk.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let now = DiskState::of(path)?;
        if known.exists && now.exists && now.differs_from(&known) {
            return Err(SaveConflict::error());
        }
    }
    let state = file_io::save_as(path, snapshot, encoding)?;
    *written = Some((path.to_path_buf(), version));
    *disk.lock().unwrap_or_else(PoisonError::into_inner) = state.clone();
    Ok(Some(state))
}

/// The language's Enter rules in `glint_text` terms.
fn enter_rules(language: LanguageId) -> glint_text::EnterRules {
    let rules = language.enter_rules();
    let owned = |words: &[&str]| words.iter().map(|w| w.to_string()).collect();
    glint_text::EnterRules {
        indent_after_colon: rules.indent_after_colon,
        block_openers: owned(rules.block_openers),
        block_closers: owned(rules.block_closers),
        outdent_after: owned(rules.outdent_after),
        continued_line_comments: owned(rules.continued_line_comments),
        doc_block_comments: rules.doc_block_comments,
        line_comment: language.info().line_comments.first().map(|c| c.to_string()),
    }
}

/// Bracket and auto-close pairs of `language` as `glint_text` pairs (single characters).
fn language_pairs(language: LanguageId) -> (Vec<AutoPair>, Vec<AutoPair>) {
    let single = |s: &str| {
        let mut chars = s.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) => Some(c),
            _ => None,
        }
    };
    let brackets = language
        .brackets()
        .iter()
        .filter_map(|b| Some(AutoPair::new(single(b.open)?, single(b.close)?)))
        .collect();
    let pairs = language
        .auto_pairs()
        .iter()
        .filter_map(|p| Some(AutoPair::new(single(p.open)?, single(p.close)?)))
        .collect();
    (brackets, pairs)
}

/// Creates a document entity from text (convenience for tests and tools).
pub fn document_from_text(
    text: &str,
    language: Option<LanguageId>,
    cx: &mut App,
) -> Entity<Document> {
    cx.new(|cx| Document::new(text, language, cx))
}

#[cfg(test)]
mod textmate_tests {
    use super::*;
    use glint_syntax::{HighlightKind, textmate::Language};
    use gpui_kit::TestAppContext;

    fn sample() -> Arc<Language> {
        Language::new(
            "sample".into(),
            "Sample".into(),
            Default::default(),
            "source.demo".into(),
            Arc::from([Arc::from(
                r#"{"scopeName":"source.demo","patterns":[{"name":"keyword","match":"let"},{"name":"constant.numeric","match":"[0-9]+"}]}"#,
            )]),
        )
    }

    fn colors(doc: &Entity<Document>, cx: &mut TestAppContext) -> Vec<HighlightKind> {
        cx.run_until_parked();
        cx.update(|cx| {
            let doc = doc.read(cx);
            let mut spans = Vec::new();
            doc.highlights_into(0..doc.len(), &mut spans);
            spans.into_iter().map(|s| s.kind).collect()
        })
    }

    #[gpui_kit::test(iterations = 20)]
    fn random_textmate_changes_follow_only_the_last_selection(cx: &mut TestAppContext) {
        let mut rng = glint_platform::seeds::Rng::new(cx.executor().rng().random::<u64>());
        let mut actions = Vec::new();
        let grammar = sample();
        let doc = cx.new(|cx| Document::new("let", None, cx));
        let (mut enabled, mut number, mut limited) = (false, false, false);
        for _ in 0..12 {
            for _ in 0..rng.in_range(1..6) {
                let action = rng.below(3);
                actions.push(action);
                doc.update(cx, |doc, cx| match action {
                    0 => {
                        enabled = !enabled;
                        doc.set_language_mode(None, enabled.then(|| grammar.clone()), cx);
                    }
                    1 => {
                        number = !number;
                        doc.set_text(if number { "7" } else { "let" }, cx);
                    }
                    _ => {
                        limited = !limited;
                        doc.set_syntax_limit(if limited { 1 } else { 20 }, cx);
                    }
                });
            }
            let expected = if !enabled || (limited && !number) {
                vec![]
            } else if number {
                vec![HighlightKind::Number]
            } else {
                vec![HighlightKind::Keyword]
            };
            assert_eq!(colors(&doc, cx), expected, "{actions:?}");
        }
    }

    #[gpui_kit::test]
    fn textmate_reloads_the_file_without_changing_its_mode(cx: &mut TestAppContext) {
        let root = glint_platform::temp::run_dir("textmate-reload");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("demo.sample");
        std::fs::write(&path, "let").unwrap();
        let doc = cx.new(|cx| Document::open(path.clone(), cx));
        cx.run_until_parked();
        doc.update(cx, |doc, cx| {
            doc.set_language_mode(None, Some(sample()), cx)
        });
        assert_eq!(colors(&doc, cx), [HighlightKind::Keyword]);
        std::fs::write(&path, "42").unwrap();
        doc.update(cx, |doc, cx| doc.reload(cx));
        assert_eq!(colors(&doc, cx), [HighlightKind::Number]);
        assert_eq!(
            doc.read_with(cx, |d, _| d.language_name().to_string()),
            "Sample"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn textmate_follows_edits_limits_and_language_changes(cx: &mut TestAppContext) {
        let doc = cx.new(|cx| Document::new("let 7", None, cx));
        doc.update(cx, |doc, cx| {
            doc.set_language_mode(None, Some(sample()), cx)
        });
        assert_eq!(
            colors(&doc, cx),
            [HighlightKind::Keyword, HighlightKind::Number]
        );
        doc.update(cx, |doc, cx| {
            assert!(doc.is_highlighted());
            assert!(doc.syntax_tree().is_none());
            doc.set_syntax_limit(7, cx);
            doc.set_text("let 12345", cx);
            assert!(doc.exceeds_syntax_limit());
        });
        assert!(colors(&doc, cx).is_empty());
        doc.update(cx, |doc, cx| {
            doc.set_text("7", cx);
            doc.set_text("let", cx);
        });
        assert_eq!(colors(&doc, cx), [HighlightKind::Keyword]);
        doc.update(cx, |doc, cx| {
            doc.set_text("let 3", cx);
            doc.set_language(None, cx);
        });
        assert!(colors(&doc, cx).is_empty());
    }

    #[gpui_kit::test]
    fn textmate_stale_results_cannot_replace_a_parser_or_a_new_pack(cx: &mut TestAppContext) {
        let doc = cx.new(|cx| Document::new("let 4", None, cx));
        doc.update(cx, |doc, cx| {
            doc.set_language_mode(None, Some(sample()), cx);
            let other = Language::new(
                "sample".into(),
                "Sample".into(),
                Default::default(),
                "source.demo".into(),
                Arc::from([Arc::from(
                    r#"{"scopeName":"source.demo","patterns":[{"name":"comment","match":"let"}]}"#,
                )]),
            );
            doc.set_language_mode(None, Some(other), cx);
        });
        assert_eq!(colors(&doc, cx), [HighlightKind::Comment]);
        doc.update(cx, |doc, cx| {
            doc.set_language_mode(None, Some(sample()), cx);
            doc.set_language_mode(Some(LanguageId::Rust), Some(sample()), cx);
        });
        cx.run_until_parked();
        cx.update(|cx| assert!(doc.read(cx).syntax_tree().is_some()));
    }

    #[gpui_kit::test]
    fn textmate_keeps_the_colors_of_a_line_while_it_is_typed(cx: &mut TestAppContext) {
        let doc = cx.new(|cx| Document::new("let 7;", None, cx));
        doc.update(cx, |doc, cx| {
            doc.set_language_mode(None, Some(sample()), cx)
        });
        cx.run_until_parked();
        // No worker has run yet: this is what the next frame draws.
        let spans = doc.update(cx, |doc, cx| {
            doc.edit(ChangeSet::insert(5, "1"), cx);
            let mut spans = Vec::new();
            doc.highlights_into(0..doc.len(), &mut spans);
            spans
                .into_iter()
                .map(|s| (s.range, s.kind))
                .collect::<Vec<_>>()
        });
        assert_eq!(
            spans,
            [
                (0..3, HighlightKind::Keyword),
                (4..6, HighlightKind::Number)
            ]
        );
    }
}
