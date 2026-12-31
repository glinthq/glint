//! Editor tabs: glint-editor's [`Editor`] behind the shell's [`TabItem`] seam.
//!
//! - [`EditorItem`] is the tab: title, file icon, dirty dot, preview → pinned on the
//!   first edit, save (Save As for untitled files), info-bar status, outline (⌘K `@`,
//!   breadcrumbs, Structure), navigation with clamping (also before the file finished
//!   loading) and persistence.
//! - [`Documents`] keeps one [`Document`] per path, shared by every split that shows
//!   it, plus its [`GitGutter`].
//! - [`GitGutter`] diffs the document against its `HEAD` text (glint-project's
//!   `diff_hunks`, on the background executor, debounced after edits) and feeds the
//!   editor's 3px change bars.
//! - [`editor_options`] maps settings (`editor.*`, `files.*`, per-language blocks)
//!   onto [`EditorOptions`].

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use glint_editor::{
    CursorBlinking, CursorStyle, Document, DocumentEvent, Editor, EditorEvent, EditorOptions,
    LineNumbers, RenderWhitespace, SmoothCaret, SoftWrap,
};
use glint_platform::num::saturate;
use glint_project::git::Repository;
use glint_settings::Settings;
use glint_settings::settings as s;
use glint_syntax::Symbol;
use glint_text::{Point, RopeExt as _};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ParentElement, Render, SharedString, Styled, Subscription, Task, WeakEntity, Window, div,
    prelude::FluentBuilder as _,
};

use glint_base::highlight::ui_symbol_kind;
use glint_base::item::{
    ItemEvent, ItemHandle, ItemStatus, OutlineEntry, TabIcon, TabItem, display_path,
};
use glint_base::persistence::SerializedItem;
pub use glint_project_host::documents::{Documents, GitGutter, gutter_hunks};
use glint_project_host::file_views::{self, FileView};
use glint_project_host::project_host::ProjectHost;

/// Delay between the last reparse and the outline refresh (Structure, ⌘K `@`). The
/// outline runs on the background executor; breadcrumbs never wait for it.
const OUTLINE_DEBOUNCE: Duration = Duration::from_millis(200);

/// `errorLens.*` as the editor reads it.
fn inline_diagnostics(lens: &s::ErrorLensSettings) -> glint_editor::InlineDiagnosticsOptions {
    let level = |l: s::ErrorLensLevel| lens.enabled_diagnostic_levels.contains(&l);
    glint_editor::InlineDiagnosticsOptions {
        enabled: lens.enabled,
        levels: [
            level(s::ErrorLensLevel::Error),
            level(s::ErrorLensLevel::Warning),
            level(s::ErrorLensLevel::Info),
            level(s::ErrorLensLevel::Hint),
        ],
        template: lens.message_template.clone(),
        max_chars: lens.message_max_chars as usize,
        delay: lens.delay,
        follow_cursor: match lens.follow_cursor {
            s::ErrorLensFollowCursor::AllLines => glint_editor::FollowCursor::AllLines,
            s::ErrorLensFollowCursor::AllLinesExceptActive => {
                glint_editor::FollowCursor::AllLinesExceptActive
            }
            s::ErrorLensFollowCursor::ActiveLine => glint_editor::FollowCursor::ActiveLine,
            s::ErrorLensFollowCursor::ClosestProblem => glint_editor::FollowCursor::ClosestProblem,
        },
    }
}

/// [`EditorOptions`] for files governed by `settings` (pass the language-specific
/// settings for per-language blocks).
pub fn editor_options(settings: &Settings) -> EditorOptions {
    let e = &settings.editor;
    let f = &settings.files;
    let defaults = EditorOptions::default();
    EditorOptions {
        // The theme's code font already follows `editor.fontFamily`.
        font_family: None,
        font_size: e.font_size,
        line_height: e.line_height_px(),
        font_ligatures: match &e.font_ligatures {
            s::FontLigatures::Enabled(on) => *on,
            s::FontLigatures::Features(features) => !features.trim().is_empty(),
        },
        tab_size: e.tab_size.max(1) as usize,
        insert_spaces: e.insert_spaces,
        detect_indentation: e.detect_indentation,
        cursor_style: match e.cursor_style {
            s::CursorStyle::Line => CursorStyle::Line,
            s::CursorStyle::Block => CursorStyle::Block,
            s::CursorStyle::Underline => CursorStyle::Underline,
            s::CursorStyle::LineThin => CursorStyle::LineThin,
            s::CursorStyle::BlockOutline => CursorStyle::BlockOutline,
            s::CursorStyle::UnderlineThin => CursorStyle::UnderlineThin,
        },
        cursor_blinking: match e.cursor_blinking {
            s::CursorBlinking::Blink => CursorBlinking::Blink,
            s::CursorBlinking::Smooth => CursorBlinking::Smooth,
            s::CursorBlinking::Phase => CursorBlinking::Phase,
            s::CursorBlinking::Expand => CursorBlinking::Expand,
            s::CursorBlinking::Solid => CursorBlinking::Solid,
        },
        smooth_caret: match e.cursor_smooth_caret_animation {
            s::SmoothCaretAnimation::Off => SmoothCaret::Off,
            s::SmoothCaretAnimation::Explicit => SmoothCaret::Explicit,
            s::SmoothCaretAnimation::On => SmoothCaret::On,
        },
        cursor_width: if e.cursor_width == 0 {
            defaults.cursor_width
        } else {
            e.cursor_width as f32
        },
        cursor_surrounding_lines: e.cursor_surrounding_lines as usize,
        render_whitespace: match e.render_whitespace {
            s::RenderWhitespace::None => RenderWhitespace::None,
            s::RenderWhitespace::Boundary => RenderWhitespace::Boundary,
            s::RenderWhitespace::Selection => RenderWhitespace::Selection,
            s::RenderWhitespace::Trailing => RenderWhitespace::Trailing,
            s::RenderWhitespace::All => RenderWhitespace::All,
        },
        highlight_current_line: !matches!(e.render_line_highlight, s::RenderLineHighlight::None),
        line_numbers: match e.line_numbers {
            s::LineNumbers::Off => LineNumbers::Off,
            s::LineNumbers::Relative => LineNumbers::Relative,
            s::LineNumbers::On | s::LineNumbers::Interval => LineNumbers::On,
        },
        rulers: e.ruler_columns().map(|c| c as usize).collect(),
        auto_closing_brackets: !matches!(e.auto_closing_brackets, s::AutoClosingMode::Never),
        auto_closing_quotes: !matches!(e.auto_closing_quotes, s::AutoClosingMode::Never),
        auto_surround: !matches!(e.auto_surround, s::AutoSurround::Never),
        auto_indent: defaults.auto_indent,
        word_separators: e.word_separators.clone(),
        empty_selection_clipboard: e.empty_selection_clipboard,
        indent_guides: e.guides_indentation,
        folding: e.folding,
        occurrences_highlight: e.occurrences_highlight != s::OccurrencesHighlight::Off,
        linked_editing: e.linked_editing,
        highlight_matching_tag: e.highlight_matching_tag,
        smooth_scrolling: e.smooth_scrolling,
        scroll_beyond_last_line: e.scroll_beyond_last_line,
        trim_trailing_whitespace: f.trim_trailing_whitespace,
        insert_final_newline: f.insert_final_newline,
        trim_final_newlines: f.trim_final_newlines,
        syntax_size_limit: defaults.syntax_size_limit,
        read_only: false,
        problems_widget: defaults.problems_widget,
        soft_wrap: match e.word_wrap {
            s::WordWrap::Off => SoftWrap::Off,
            s::WordWrap::On => SoftWrap::Viewport,
            s::WordWrap::WordWrapColumn => SoftWrap::Column(e.word_wrap_column.max(1)),
            s::WordWrap::Bounded => SoftWrap::Bounded(e.word_wrap_column.max(1)),
        },
        tab_completion: !matches!(e.tab_completion, s::TabCompletion::Off),
        hover: e.hover_enabled,
        hover_delay: e.hover_delay,
        links: e.links,
        readable_typescript_errors: settings.glint.typescript_readable_errors,
        accept_suggestion_on_enter: !matches!(
            e.accept_suggestion_on_enter,
            s::AcceptSuggestionOnEnter::Off
        ),
        // Set per window by `options_in`.
        hidden_snippet_extensions: Vec::new(),
        inline_diagnostics: inline_diagnostics(&settings.error_lens),
    }
}

/// Builds the blame card of `commit`; its Open Commit asks `item`'s window to open the commit.
fn blame_card(
    repo: Option<Arc<Repository>>,
    commit: Arc<glint_project::git::BlameCommit>,
    item: WeakEntity<EditorItem>,
) -> glint_editor::AnnotationCard {
    Rc::new(move |_, cx| {
        let oid = commit.oid.clone();
        let history_of = item.clone();
        let item = item.clone();
        let open: glint_project_host::blame::OpenCommit = Rc::new(move |_, cx| {
            let oid = oid.clone();
            item.update(cx, |item, cx| item.show_commit(oid, cx)).ok();
        });
        let history: glint_project_host::blame::OpenCommit = Rc::new(move |_, cx| {
            history_of
                .update(cx, |item, cx| item.show_file_history(cx))
                .ok();
        });
        let (repo, commit) = (repo.clone(), commit.clone());
        cx.new(|cx| {
            glint_project_host::blame::BlameCard::new(repo, commit, open, cx)
                .with_file_history(history)
        })
        .into()
    })
}

/// Ends a save to the document's own file, or to `new_path` when that is where it went. What
/// stands in the way of it is asked: a file that changed on disk since it was opened is never
/// overwritten silently (Overwrite, Reload or Cancel), and a character the file's encoding lacks
/// never becomes a `?` (Save as UTF-8 or Cancel).
pub(crate) async fn finish_save(
    mut saved: std::io::Result<()>,
    document: Entity<Document>,
    new_path: Option<PathBuf>,
    options: glint_editor::SaveOptions,
    cx: &mut gpui_kit::AsyncWindowContext,
) -> anyhow::Result<()> {
    let mut overwrites = false;
    loop {
        let error = match saved {
            Ok(()) => return Ok(()),
            Err(error) => error,
        };
        let title = match new_path.as_deref().and_then(Path::file_name) {
            Some(name) => name.to_string_lossy().into_owned().into(),
            None => document.read_with(cx, |d, _| d.title()),
        };
        if let Some(lost) = glint_editor::io::unencodable(&error) {
            let answer = cx.update(|window, cx| {
                window.prompt(
                    gpui_kit::PromptLevel::Warning,
                    &format!("{title} cannot be saved in {}", lost.encoding.name()),
                    Some(&format!("{lost}. UTF-8 has every character.")),
                    &["Save as UTF-8", "Cancel"],
                    cx,
                )
            })?;
            if answer.await != Ok(0) {
                return Err(anyhow::Error::from(error).context("cancelled"));
            }
            let save = document.update(cx, |d, cx| {
                d.set_encoding(glint_editor::Encoding::UTF8, cx);
                match &new_path {
                    Some(path) => d.save_as(path.clone(), options, cx),
                    // Asked and answered: the file on disk is not asked about again.
                    None if overwrites => d.save_overwriting(options, cx),
                    None => d.save(options, cx),
                }
            });
            saved = save.await;
            continue;
        }
        if !glint_editor::io::is_save_conflict(&error) {
            return Err(error.into());
        }
        let answer = cx.update(|window, cx| {
            window.prompt(
                gpui_kit::PromptLevel::Warning,
                &format!("{title} changed on disk"),
                Some(
                    "Another program changed the file after it was opened. Overwrite \
                     it with your version, or reload it and discard your changes?",
                ),
                &["Overwrite", "Reload", "Cancel"],
                cx,
            )
        })?;
        match answer.await {
            Ok(0) => {
                overwrites = true;
                let save = document.update(cx, |d, cx| d.save_overwriting(options, cx));
                saved = save.await;
            }
            Ok(1) => {
                document.update(cx, |d, cx| d.reload(cx));
                return Ok(());
            }
            _ => return Err(anyhow::Error::from(error).context("cancelled")),
        }
    }
}

/// [`options_for`] in a window of the project at `root`: without the snippets of the Glint
/// extensions that project turns off.
pub fn options_in(document: &Entity<Document>, root: Option<&Path>, cx: &App) -> EditorOptions {
    let mut options = options_for(document, cx);
    options.hidden_snippet_extensions = glint_base::extensions::hidden_in(root, cx);
    options
}

/// The editor options for `document` from the live configuration (its language's
/// settings block included).
pub fn options_for(document: &Entity<Document>, cx: &App) -> EditorOptions {
    let language = document.read(cx).language_id();
    let mut options = editor_options(&glint_base::config::language_settings(language, cx));
    // ⌥Z overrides `editor.wordWrap` for the session.
    glint_base::word_wrap::apply(&mut options, cx);
    options
}

/// The document `item` shows and edits: an editor's file, a working-tree diff's.
pub fn document_of(item: &dyn ItemHandle, cx: &App) -> Option<Entity<Document>> {
    let any = item.to_any_entity();
    match any.downcast::<EditorItem>() {
        Ok(editor) => Some(editor.read(cx).document(cx)),
        Err(any) => any
            .downcast::<crate::items::tools::DiffItem>()
            .map(|diff| diff.read(cx).document().cloned())
            .unwrap_or_else(|any| {
                any.downcast::<crate::items::extension_view::ExtensionView>()
                    .ok()
                    .map(|view| view.read(cx).document().clone())
            }),
    }
}

/// The tab's title of the file `document` is.
pub(crate) fn title_of(document: &Entity<Document>, cx: &App) -> SharedString {
    let document = document.read(cx);
    let title = document.title();
    if document.is_deleted_on_disk() {
        format!("{title} (deleted)").into()
    } else {
        title
    }
}

/// The tab's tooltip of the file `document` is: its path below `root`, and what became of it on
/// disk.
pub(crate) fn tooltip_of(
    document: &Entity<Document>,
    root: Option<&Path>,
    cx: &App,
) -> Option<SharedString> {
    let document = document.read(cx);
    let mut text = display_path(document.path()?, root);
    if document.has_conflict() {
        text.push_str(" — changed on disk");
    }
    if document.is_deleted_on_disk() {
        text.push_str(" — deleted on disk; saving writes it again");
    }
    Some(text.into())
}

/// Saves the file `document` is. With `editor.formatOnSave`, the text being saved is formatted first
/// (by the folder's host), then written, in one write. Without it the save starts at once.
pub(crate) fn save_file(
    document: Entity<Document>,
    options: glint_editor::SaveOptions,
    window: &mut Window,
    cx: &mut App,
) -> Task<anyhow::Result<()>> {
    let language = document.read(cx).language().map(|l| l.as_str());
    if !glint_project_host::project_host::format::formats_on_save(language, cx) {
        let task = document.update(cx, |document, cx| document.save(options, cx));
        return window.spawn(cx, async move |cx| {
            finish_save(task.await, document, None, options, cx).await
        });
    }
    let (text, version) = {
        let document = document.read(cx);
        (document.text().clone(), document.version())
    };
    window.spawn(cx, async move |cx| {
        // Asked now, not before: the window may be the one saving.
        let formatting = cx.update(|_, cx| {
            let host = ProjectHost::serving(&document, cx)?;
            host.update(cx, |host, cx| {
                host.format_before_save(&document, None, text, version, cx)
            })
        })?;
        // A formatter's error or timeout never stops the save.
        if let Some(formatting) = formatting {
            formatting.await;
        }
        let task = document.update(cx, |document, cx| document.save(options, cx));
        finish_save(task.await, document, None, options, cx).await
    })
}

// ----- the tab -----

/// A navigation requested before the file finished loading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pending {
    At(Point),
    Range(Point, Point),
}

/// An editor tab (one view of a shared [`Document`]).
pub struct EditorItem {
    editor: Entity<Editor>,
    gutter: Option<Entity<GitGutter>>,
    root: Option<PathBuf>,
    /// The view of an extension the file has, when it was last looked for.
    file_view: Option<FileView>,
    /// The agent worktree the file is in: its folder and branch.
    worktree: Option<(PathBuf, SharedString)>,
    pending: Option<Pending>,
    symbols: Vec<SharedString>,
    outline: Arc<[Symbol]>,
    outline_task: Option<Task<()>>,
    save_task: Option<Task<()>>,
    /// The caret rows whose blame notes are shown; `None`: none shown.
    blame_rows: Option<Vec<usize>>,
    /// Shows the notes once the carets have rested ([`glint_project_host::blame::SHOW_DELAY`]).
    blame_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ItemEvent> for EditorItem {}

impl Focusable for EditorItem {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.read(cx).focus_handle(cx)
    }
}

impl EditorItem {
    /// Marks the file as an agent worktree's: `folder` is the worktree's, `branch` its branch,
    /// shown after the name in faint text.
    pub fn set_worktree(&mut self, folder: PathBuf, branch: SharedString) {
        self.worktree = Some((folder, branch));
    }

    /// The agent worktree the file is in, if any.
    pub fn worktree(&self) -> Option<&(PathBuf, SharedString)> {
        self.worktree.as_ref()
    }

    /// The view of an extension that shows the file as something else, if one does.
    pub fn file_view(&self, cx: &App) -> Option<FileView> {
        let view = self.file_view.clone()?;
        (!glint_project_host::extension_host::is_off(&view.extension, cx)).then_some(view)
    }

    /// Finds the file's view again: the extensions, the settings or the file's name changed. The
    /// header asks for it at every frame, and the search may read the project's settings file.
    fn find_file_view(&mut self, cx: &mut Context<Self>) {
        let path = self.editor.read(cx).path(cx);
        let view = path.and_then(|path| file_views::view_of(path, self.root.as_deref(), cx));
        if view != self.file_view {
            self.file_view = view;
            cx.emit(ItemEvent::Changed);
        }
    }

    /// A tab over `document` with `options` (the document is shared with other tabs).
    pub fn new(
        document: Entity<Document>,
        gutter: Option<Entity<GitGutter>>,
        root: Option<PathBuf>,
        options: EditorOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = cx.new(|cx| Editor::new(document.clone(), window, cx));
        // The editor fills its island's body down to the island's rounded bottom.
        let radius = glint_ui::island_inner_radius(cx);
        editor.update(cx, |e, cx| {
            e.set_options(options, cx);
            e.set_bottom_corner_radius(radius);
        });
        let subscriptions = vec![
            cx.subscribe(&editor, |this, _, event: &EditorEvent, cx| match event {
                EditorEvent::DirtyChanged(dirty) => {
                    // The first edit turns a preview tab into a permanent one.
                    if *dirty {
                        cx.emit(ItemEvent::Pin);
                    }
                    cx.emit(ItemEvent::Changed);
                }
                EditorEvent::Saved => cx.emit(ItemEvent::Changed),
                EditorEvent::SelectionsChanged | EditorEvent::Edited => {
                    this.refresh_symbols(cx);
                    this.refresh_blame(cx);
                    cx.emit(ItemEvent::StatusChanged);
                }
                EditorEvent::ContextMenu { position } => {
                    cx.emit(ItemEvent::ContextMenu(*position));
                }
                EditorEvent::Typed { .. }
                | EditorEvent::CompletionRequested
                | EditorEvent::CompletionSelected { .. }
                | EditorEvent::CompletionAccepted { .. }
                | EditorEvent::HoverRequested { .. }
                | EditorEvent::DefinitionRequested { .. }
                | EditorEvent::ReferencesRequested { .. }
                | EditorEvent::RenameRequested { .. }
                | EditorEvent::RenameConfirmed { .. }
                | EditorEvent::CodeActionsRequested { .. }
                | EditorEvent::CodeActionChosen { .. }
                | EditorEvent::CmdClick { .. }
                | EditorEvent::FollowLink { .. }
                | EditorEvent::DefinitionLinkRequested { .. } => {
                    cx.emit(ItemEvent::Editor(event.clone()))
                }
                _ => {}
            }),
            cx.subscribe(
                &document,
                |this, _, event: &DocumentEvent, cx| match event {
                    DocumentEvent::LoadFailed(_) => cx.notify(),
                    DocumentEvent::Loaded | DocumentEvent::Reloaded => {
                        // The language is known only once the file is read: the one
                        // chosen for it or `files.associations` may override what was
                        // detected, and its per-language settings (Markdown wraps,
                        // YAML indents by 2) apply from here.
                        glint_project_host::project_host::ProjectHost::apply_language(
                            &this.document(cx),
                            this.root.as_deref(),
                            cx,
                        );
                        this.reapply_options(cx);
                        cx.notify();
                        this.refresh_outline(Duration::ZERO, cx);
                        this.apply_pending(cx);
                        this.refresh_symbols(cx);
                        cx.emit(ItemEvent::Changed);
                        cx.emit(ItemEvent::StatusChanged);
                    }
                    DocumentEvent::SyntaxChanged => {
                        this.refresh_symbols(cx);
                        this.refresh_outline(OUTLINE_DEBOUNCE, cx);
                        cx.emit(ItemEvent::StatusChanged);
                    }
                    DocumentEvent::Edited { .. } => this.refresh_outline(OUTLINE_DEBOUNCE, cx),
                    DocumentEvent::PathChanged => {
                        // Save As may change the language (and a language change
                        // arrives as this event too).
                        glint_project_host::project_host::ProjectHost::apply_language(
                            &this.document(cx),
                            this.root.as_deref(),
                            cx,
                        );
                        this.reapply_options(cx);
                        this.find_file_view(cx);
                        cx.emit(ItemEvent::Changed);
                        cx.emit(ItemEvent::StatusChanged);
                    }
                    DocumentEvent::ConflictChanged(_) | DocumentEvent::DeletedOnDisk(_) => {
                        cx.emit(ItemEvent::Changed);
                        cx.emit(ItemEvent::StatusChanged);
                    }
                    _ => {}
                },
            ),
            cx.observe_global::<glint_base::extensions::GlintExtensions>(Self::find_file_view),
            cx.observe_global::<glint_base::config::AppConfig>(Self::find_file_view),
        ];
        let mut subscriptions = subscriptions;
        if let Some(gutter) = &gutter {
            // A new blame shows at once where its notes are shown already.
            subscriptions.push(cx.observe(gutter, |this, _, cx| {
                this.refresh_blame(cx);
                cx.emit(ItemEvent::StatusChanged);
            }));
        }
        let mut item = Self {
            editor,
            gutter,
            root,
            file_view: None,
            worktree: None,
            pending: None,
            symbols: Vec::new(),
            outline: Arc::from(Vec::new()),
            outline_task: None,
            save_task: None,
            blame_rows: None,
            blame_task: None,
            _subscriptions: subscriptions,
        };
        if !document.read(cx).is_loading() {
            item.refresh_outline(Duration::ZERO, cx);
            item.refresh_symbols(cx);
        }
        item.refresh_blame(cx);
        item.find_file_view(cx);
        item
    }

    /// The editor view.
    pub fn editor(&self) -> &Entity<Editor> {
        &self.editor
    }

    /// The shared document.
    pub fn document(&self, cx: &App) -> Entity<Document> {
        self.editor.read(cx).document().clone()
    }

    /// The git gutter, when the file is in a repository.
    pub fn gutter(&self) -> Option<&Entity<GitGutter>> {
        self.gutter.as_ref()
    }

    /// Keeps `gutter` alive with this tab (an untitled file got its first path).
    pub fn set_gutter(&mut self, gutter: Entity<GitGutter>) {
        self.gutter = Some(gutter);
    }

    /// The outline of the last parse.
    pub fn symbols(&self) -> &Arc<[Symbol]> {
        &self.outline
    }

    /// The byte range of the primary selection (Structure's caret).
    pub fn caret_range(&self, cx: &App) -> Range<usize> {
        self.editor.read(cx).selections().primary().range()
    }

    /// Options from the live configuration for this document's language.
    fn reapply_options(&mut self, cx: &mut Context<Self>) {
        let options = options_in(&self.document(cx), self.root.as_deref(), cx);
        self.editor.update(cx, |e, cx| e.set_options(options, cx));
    }

    /// Re-applies options (settings changed).
    pub fn set_options(&mut self, options: EditorOptions, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| e.set_options(options, cx));
        // `git.blame.*` may have changed.
        self.refresh_blame(cx);
    }

    /// The blame notes follow the carets, the blame and the settings: the note of each caret's
    /// line, once the carets rest; none while text is selected.
    fn refresh_blame(&mut self, cx: &mut Context<Self>) {
        let note = glint_base::config::settings(cx)
            .explorer
            .blame_editor_decoration_enabled;
        let rows = {
            let editor = self.editor.read(cx);
            let selections = editor.selections();
            if !note || selections.iter().any(|s| !s.is_empty()) {
                None
            } else {
                let rope = editor.document().read(cx).text();
                let mut rows: Vec<usize> = selections.iter().map(|s| rope.row_of(s.head)).collect();
                rows.sort_unstable();
                rows.dedup();
                Some(rows)
            }
        };
        let Some(rows) = rows else {
            self.blame_task = None;
            self.blame_rows = None;
            self.editor
                .update(cx, |e, cx| e.set_line_annotations(Vec::new(), cx));
            return;
        };
        if self.blame_rows.as_ref() == Some(&rows) {
            // The carets stay on their lines: what the notes say follows at once.
            self.show_blame(cx);
            return;
        }
        // The carets moved to other lines: the notes go, and come back once they rest,
        // so moving through lines does not flicker.
        self.blame_rows = None;
        self.editor
            .update(cx, |e, cx| e.set_line_annotations(Vec::new(), cx));
        self.blame_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(glint_project_host::blame::SHOW_DELAY)
                .await;
            this.update(cx, |this, cx| {
                this.blame_rows = Some(rows);
                this.show_blame(cx);
            })
            .ok();
        }));
    }

    /// Asks for the file's blame the first time the tab is drawn with a blame note or the info bar
    /// item on (a tab in the background asks nothing).
    fn want_blame(&mut self, cx: &mut Context<Self>) {
        let settings = glint_base::config::settings(cx);
        let shown = settings.explorer.blame_editor_decoration_enabled
            || settings.explorer.blame_status_bar_item_enabled;
        if let Some(gutter) = self.gutter.clone()
            && shown
            && !gutter.read(cx).blame().wanted()
        {
            // Not during a draw: asking notifies the gutter, which observers redraw.
            cx.defer(move |cx| gutter.update(cx, |g, cx| g.want_blame(cx)));
        }
    }

    /// Sets the notes of [`Self::blame_rows`] from the blame.
    fn show_blame(&mut self, cx: &mut Context<Self>) {
        let (Some(rows), Some(gutter)) = (self.blame_rows.clone(), self.gutter.clone()) else {
            return;
        };
        let template = glint_base::config::settings(cx)
            .explorer
            .blame_editor_decoration_template
            .clone();
        let locale = glint_ui::locale(cx);
        let now = std::time::SystemTime::now();
        let me = cx.entity().downgrade();
        let annotations = {
            let gutter = gutter.read(cx);
            let repo = gutter.repository().cloned();
            rows.iter()
                .filter_map(|&row| {
                    let line = gutter.blame().line(row)?;
                    let text = glint_project_host::blame::line_text(line, &template, now, locale);
                    let note = glint_editor::LineAnnotation::new(row, text);
                    Some(match line.commit() {
                        Some(commit) => {
                            let card = blame_card(repo.clone(), commit.clone(), me.clone());
                            note.with_card(move |window, cx| card(window, cx))
                        }
                        None => note,
                    })
                })
                .collect()
        };
        self.editor
            .update(cx, |e, cx| e.set_line_annotations(annotations, cx));
    }

    /// What the info bar says of the primary caret's line (`git.blame.statusBarItem.*`),
    /// with the commit when the line has one; `None` without a blame or with the item off.
    pub fn blame_status(
        &self,
        cx: &App,
    ) -> Option<(SharedString, Option<Arc<glint_project::git::BlameCommit>>)> {
        let settings = glint_base::config::settings(cx);
        if !settings.explorer.blame_status_bar_item_enabled {
            return None;
        }
        let gutter = self.gutter.as_ref()?.read(cx);
        let editor = self.editor.read(cx);
        let rope = editor.document().read(cx).text();
        let row = rope.row_of(editor.selections().primary().head);
        let line = gutter.blame().line(row)?;
        let text = glint_project_host::blame::line_text(
            line,
            &settings.explorer.blame_status_bar_item_template,
            std::time::SystemTime::now(),
            glint_ui::locale(cx),
        );
        Some((text.into(), line.commit().cloned()))
    }

    /// The card of `commit` in `item`, as the info bar item shows it.
    pub fn blame_card(
        item: &Entity<EditorItem>,
        commit: Arc<glint_project::git::BlameCommit>,
        cx: &App,
    ) -> glint_editor::AnnotationCard {
        let repo = item
            .read(cx)
            .gutter
            .as_ref()
            .and_then(|g| g.read(cx).repository().cloned());
        blame_card(repo, commit, item.downgrade())
    }

    /// Shows the file's history, as the blame card's File History does.
    pub fn show_file_history(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.document(cx).read(cx).path().map(Path::to_path_buf) {
            cx.emit(ItemEvent::Request(
                glint_base::item::Request::OpenFileHistory { path },
            ));
        }
    }

    /// Opens `oid`'s details, as the blame's Open Commit and info bar item do.
    pub fn show_commit(&mut self, oid: String, cx: &mut Context<Self>) {
        cx.emit(ItemEvent::Request(glint_base::item::Request::ShowCommit {
            oid,
            preview: false,
        }));
    }

    /// Recomputes the outline on the background executor `delay` after the last
    /// call (typing never waits for it; the previous outline stays until then).
    fn refresh_outline(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let document = self.document(cx);
        self.outline_task = Some(cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let Some((tree, rope, generation)) =
                document.read_with(cx, |doc, _| doc.outline_snapshot())
            else {
                this.update(cx, |this, cx| {
                    this.outline = Arc::from(Vec::new());
                    cx.emit(ItemEvent::StatusChanged);
                })
                .ok();
                return;
            };
            let outline: Arc<[Symbol]> = cx
                .background_spawn(async move { tree.outline(&rope).into() })
                .await;
            this.update(cx, |this, cx| {
                let current = this.document(cx).read(cx).syntax_generation();
                if current == generation {
                    this.outline = outline;
                    this.outline_task = None;
                    cx.emit(ItemEvent::StatusChanged);
                } else {
                    // Edited meanwhile: the next debounce brings the fresh outline.
                    this.outline = outline;
                }
            })
            .ok();
        }));
    }

    fn refresh_symbols(&mut self, cx: &mut Context<Self>) {
        let path = self.editor.update(cx, |e, cx| e.symbol_path_at_cursor(cx));
        self.symbols = path.into_iter().map(|s| s.name.into()).collect();
    }

    fn offset_of(&self, point: Point, cx: &App) -> usize {
        self.document(cx).read(cx).text().point_to_offset(point)
    }

    fn apply_pending(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        let range = match pending {
            Pending::At(at) => {
                let offset = self.offset_of(at, cx);
                offset..offset
            }
            Pending::Range(start, end) => self.offset_of(start, cx)..self.offset_of(end, cx),
        };
        self.editor.update(cx, |e, cx| e.select_range(range, cx));
    }

    fn navigate(&mut self, pending: Pending, cx: &mut Context<Self>) {
        self.pending = Some(pending);
        if !self.document(cx).read(cx).is_loading() {
            self.apply_pending(cx);
        }
    }

    /// Selects `start..end` (0-based lines, byte columns; clamped).
    pub fn select(&mut self, start: (u32, u32), end: (u32, u32), cx: &mut Context<Self>) {
        let point = |(line, column): (u32, u32)| Point::new(line as usize, column as usize);
        self.navigate(Pending::Range(point(start), point(end)), cx);
    }

    /// Selects a byte range (Structure, go to symbol).
    pub fn select_bytes(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| e.select_range(range, cx));
    }

    fn save_as(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<anyhow::Result<()>> {
        let directory = self
            .root
            .clone()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("/"));
        let title = self.editor.read(cx).title(cx);
        let answer = cx.prompt_for_new_path(&directory, Some(title.as_ref()));
        let document = self.document(cx);
        let options = self.editor.read(cx).options().save_options();
        cx.spawn_in(window, async move |_, cx| {
            let path = match answer.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) => anyhow::bail!("cancelled"),
                Ok(Err(error)) => return Err(error),
                Err(_) => anyhow::bail!("cancelled"),
            };
            // Format on save formats it too, as its new name says.
            let formatting = cx.update(|_, cx| {
                let language = glint_syntax::detect(&path)
                    .or_else(|| document.read(cx).language())
                    .map(|l| l.as_str());
                if !glint_project_host::project_host::format::formats_on_save(language, cx) {
                    return None;
                }
                let (text, version) = {
                    let document = document.read(cx);
                    (document.text().clone(), document.version())
                };
                let host = ProjectHost::serving(&document, cx)?;
                host.update(cx, |host, cx| {
                    host.format_before_save(&document, Some(path.clone()), text, version, cx)
                })
            })?;
            if let Some(formatting) = formatting {
                formatting.await;
            }
            let save = document.update(cx, |doc, cx| doc.save_as(path.clone(), options, cx));
            finish_save(save.await, document, Some(path), options, cx).await
        })
    }

    /// Saves under a new name (⇧⌘S).
    pub fn save_as_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let task = self.save_as(window, cx);
        self.save_task = Some(cx.spawn(async move |_, _| {
            if let Err(error) = task.await {
                log::info!("save as: {error}");
            }
        }));
    }
}

impl EditorItem {
    /// The placeholder of a file that was not opened (too large, binary, not a file).
    fn render_refused(
        &self,
        refusal: &glint_editor::io::LoadRefusal,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        use glint_editor::io::LoadRefusal;
        use glint_kit::button::Button;
        use gpui_kit::InteractiveElement as _;
        let t = glint_theme::theme(cx);
        let (title, description, icon) = match refusal {
            LoadRefusal::TooLarge { size, .. } => (
                "File too large",
                format!(
                    "This file is {}. Opening it reads all of it into memory.",
                    glint_editor::io::human_size(*size)
                ),
                glint_ui::IconName::File,
            ),
            LoadRefusal::Binary => (
                "Binary file",
                "This file looks binary; it would open read-only and garbled.".to_string(),
                glint_ui::IconName::File,
            ),
            LoadRefusal::NotAFile => (
                "Not a regular file",
                "Pipes, sockets and devices cannot be opened in the editor.".to_string(),
                glint_ui::IconName::CircleX,
            ),
        };
        let openable = !matches!(refusal, LoadRefusal::NotAFile);
        div()
            .id("refused-file")
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(gpui_kit::px(12.))
            .bg(t.surface.editor)
            // The empty state fills what it is given: kept to its content, the button
            // sits right under it instead of at the bottom edge.
            .child(
                div().flex_none().child(
                    glint_ui::EmptyState::new(title)
                        .icon(icon)
                        .description(description),
                ),
            )
            .when(openable, |this| {
                this.child(
                    Button::new("open-anyway")
                        .outline()
                        .small()
                        .label("Open Anyway")
                        .on_click(cx.listener(|this, _, _, cx| {
                            let document = this.document(cx);
                            document.update(cx, |d, cx| d.open_anyway(cx));
                        })),
                )
            })
            .into_any_element()
    }
}

impl Render for EditorItem {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.want_blame(cx);
        let refusal = self.document(cx).read(cx).load_refusal().cloned();
        match refusal {
            Some(refusal) => self.render_refused(&refusal, cx),
            None => div()
                .size_full()
                .child(self.editor.clone())
                .into_any_element(),
        }
    }
}

impl TabItem for EditorItem {
    fn header_actions(&self, cx: &App) -> Vec<glint_base::item::HeaderAction> {
        let mut actions = Vec::new();
        if crate::items::markdown_preview::is_markdown_document(&self.document(cx), cx) {
            actions.push(glint_base::item::HeaderAction {
                command: "markdown.showPreviewToSide",
                icon: glint_ui::IconName::BookOpenText,
                label: "Open Preview to the Side".into(),
            });
        }
        if let Some(view) = self.file_view(cx) {
            let locale = glint_ui::locale(cx);
            actions.push(glint_base::item::HeaderAction {
                command: "workbench.action.toggleEditorType",
                icon: glint_ui::IconName::Image,
                label: glint_l10n::tr!(locale, "Open as {view}", view = view.title(locale)).into(),
            });
        }
        actions
    }

    fn tab_title(&self, cx: &App) -> SharedString {
        title_of(&self.document(cx), cx)
    }

    fn tab_icon(&self, cx: &App) -> TabIcon {
        let name = self.editor.read(cx).title(cx);
        if self.document(cx).read(cx).grammar().is_some()
            && glint_ui::file_icon_theme(cx).is_none()
            && glint_ui::FileType::from_path(&name).is_default()
        {
            return TabIcon::Lucide(glint_ui::IconName::FileCode);
        }
        TabIcon::File(name)
    }

    /// A worktree's file names its branch, so it never passes for the project's own.
    fn tab_detail(&self, _cx: &App) -> Option<SharedString> {
        self.worktree.as_ref().map(|(_, branch)| branch.clone())
    }

    /// A worktree's file: the breadcrumbs start at the worktree.
    fn breadcrumb_root(&self, _cx: &App) -> Option<PathBuf> {
        self.worktree
            .as_ref()
            .and_then(|(folder, _)| folder.parent().map(Path::to_path_buf))
    }

    fn tab_tooltip(&self, cx: &App) -> Option<SharedString> {
        tooltip_of(&self.document(cx), self.root.as_deref(), cx)
    }

    fn project_path(&self, cx: &App) -> Option<PathBuf> {
        self.editor.read(cx).path(cx).map(Path::to_path_buf)
    }

    fn is_dirty(&self, cx: &App) -> bool {
        self.editor.read(cx).is_dirty(cx)
    }

    fn allows_preview(&self) -> bool {
        true
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<anyhow::Result<()>> {
        if self.editor.read(cx).path(cx).is_none() {
            return self.save_as(window, cx);
        }
        let options = self.editor.read(cx).options().save_options();
        save_file(self.document(cx), options, window, cx)
    }

    fn status(&self, cx: &App) -> ItemStatus {
        let editor = self.editor.read(cx);
        if editor.document().read(cx).is_loading() {
            return ItemStatus::default();
        }
        let (line, column) = editor.cursor_position(cx);
        let selected = editor.selection_length(cx);
        ItemStatus {
            symbols: self.symbols.clone(),
            cursor: Some((saturate::<u32>(line), saturate::<u32>(column))),
            selection: (selected > 0).then_some(selected),
            indent: Some(editor.indentation_label(cx)),
            encoding: Some(editor.encoding_label(cx)),
            line_ending: Some(editor.line_ending_label(cx)),
            language: Some(editor.language_name(cx)),
        }
    }

    fn outline(&self, cx: &App) -> Vec<OutlineEntry> {
        let document = self.document(cx);
        let rope = document.read(cx).text();
        self.outline
            .iter()
            .map(|symbol| {
                let at = rope.offset_to_point(symbol.name_range.start);
                OutlineEntry {
                    name: symbol.name.clone().into(),
                    kind: ui_symbol_kind(symbol.kind),
                    line: saturate::<u32>(at.row),
                    column: saturate::<u32>(at.column),
                    depth: saturate(symbol.depth),
                }
            })
            .collect()
    }

    fn navigate_to(&mut self, line: u32, column: u32, _: &mut Window, cx: &mut Context<Self>) {
        self.navigate(Pending::At(Point::new(line as usize, column as usize)), cx);
    }

    fn select_range(
        &mut self,
        start: (u32, u32),
        end: (u32, u32),
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(start, end, cx);
    }

    fn serialize(&self, cx: &App) -> Option<SerializedItem> {
        let path = self.editor.read(cx).path(cx)?;
        let stored = match &self.root {
            Some(root) if path.starts_with(root) => display_path(path, Some(root)),
            _ => path.display().to_string(),
        };
        let at = if let Some(Pending::At(at) | Pending::Range(at, _)) = self.pending {
            at
        } else {
            let document = self.document(cx);
            let head = self.editor.read(cx).selections().primary().head;
            document.read(cx).text().offset_to_point(head)
        };
        Some(SerializedItem::File {
            path: stored,
            preview: false,
            line: saturate::<u32>(at.row),
            column: saturate::<u32>(at.column),
        })
    }
}

/// Creates a tab over a new untitled document (⌘N).
pub fn untitled(root: Option<PathBuf>, window: &mut Window, cx: &mut App) -> Entity<EditorItem> {
    let document = cx.new(|cx| Document::new("", None, cx));
    let options = options_in(&document, root.as_deref(), cx);
    cx.new(|cx| EditorItem::new(document, None, root, options, window, cx))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every key the editor reads, each with a value that is not its default, and the options they
    /// make: an option that no key reaches, or a wrong one does, is seen here.
    #[test]
    fn settings_reach_the_editors_options() {
        let user = |text: &str| {
            let mut store = glint_settings::SettingsStore::new();
            store.set_text(glint_settings::LayerKind::User, text);
            store
        };
        let options = |text: &str| editor_options(user(text).settings());
        assert_eq!(options("{}"), EditorOptions::default());
        let set = options(
            r#"{
                "editor.fontSize": 20, "editor.lineHeight": 24, "editor.fontLigatures": true,
                "editor.tabSize": 2, "editor.insertSpaces": false,
                "editor.detectIndentation": false, "editor.cursorStyle": "block",
                "editor.cursorBlinking": "solid", "editor.cursorSmoothCaretAnimation": "off",
                "editor.cursorWidth": 5, "editor.cursorSurroundingLines": 3,
                "editor.renderWhitespace": "all", "editor.renderLineHighlight": "none",
                "editor.lineNumbers": "relative", "editor.rulers": [80, 100],
                "editor.autoClosingBrackets": "never", "editor.autoClosingQuotes": "never",
                "editor.autoSurround": "never", "editor.wordSeparators": "-",
                "editor.emptySelectionClipboard": false, "editor.guides.indentation": false,
                "editor.folding": false, "editor.occurrencesHighlight": false,
                "editor.linkedEditing": false, "highlight-matching-tag.enabled": false,
                "editor.smoothScrolling": false, "editor.scrollBeyondLastLine": false,
                "files.trimTrailingWhitespace": true, "files.insertFinalNewline": true,
                "files.trimFinalNewlines": true, "editor.wordWrap": "wordWrapColumn",
                "editor.wordWrapColumn": 100, "editor.tabCompletion": "off",
                "editor.hover.enabled": false, "editor.hover.delay": 700, "editor.links": false,
                "glint.typescript.readableErrors": false,
                "editor.acceptSuggestionOnEnter": "off",
                "errorLens.enabled": true,
                "errorLens.enabledDiagnosticLevels": ["warning", "hint"],
                "errorLens.messageTemplate": "$code $message", "errorLens.messageMaxChars": 40,
                "errorLens.delay": 200, "errorLens.followCursor": "closestProblem"
            }"#,
        );
        let want = EditorOptions {
            font_family: None,
            font_size: 20.,
            line_height: 24.,
            font_ligatures: true,
            tab_size: 2,
            insert_spaces: false,
            detect_indentation: false,
            cursor_style: CursorStyle::Block,
            cursor_blinking: CursorBlinking::Solid,
            smooth_caret: SmoothCaret::Off,
            cursor_width: 5.,
            cursor_surrounding_lines: 3,
            render_whitespace: RenderWhitespace::All,
            highlight_current_line: false,
            line_numbers: LineNumbers::Relative,
            rulers: vec![80, 100],
            auto_closing_brackets: false,
            auto_closing_quotes: false,
            auto_surround: false,
            word_separators: "-".into(),
            empty_selection_clipboard: false,
            indent_guides: false,
            folding: false,
            occurrences_highlight: false,
            linked_editing: false,
            highlight_matching_tag: false,
            smooth_scrolling: false,
            scroll_beyond_last_line: false,
            trim_trailing_whitespace: true,
            insert_final_newline: true,
            trim_final_newlines: true,
            soft_wrap: SoftWrap::Column(100),
            tab_completion: false,
            hover: false,
            hover_delay: 700,
            links: false,
            readable_typescript_errors: false,
            accept_suggestion_on_enter: false,
            inline_diagnostics: glint_editor::InlineDiagnosticsOptions {
                enabled: true,
                levels: [false, true, false, true],
                template: "$code $message".into(),
                max_chars: 40,
                delay: 200,
                follow_cursor: glint_editor::FollowCursor::ClosestProblem,
            },
            // No key sets these.
            auto_indent: true,
            syntax_size_limit: glint_editor::DEFAULT_SYNTAX_SIZE_LIMIT,
            read_only: false,
            problems_widget: true,
            hidden_snippet_extensions: Vec::new(),
        };
        assert_eq!(set, want);
        let rust = user(r#"{ "editor.tabSize": 2, "[rust]": { "editor.tabSize": 8 } }"#);
        assert_eq!(editor_options(&rust.for_language("rust")).tab_size, 8);
    }
}
