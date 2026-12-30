//! # glint-editor
//!
//! The code editor of Glint: a shared [`Document`] model and an [`Editor`] view painted by
//! a custom GPUI element. Text editing comes from `glint-text`, highlighting, folding and
//! structure from `glint-syntax`, every color and size from `glint-theme`.
//!
//! ## Pieces
//!
//! | Item | What it is |
//! |---|---|
//! | [`Document`] | Text + undo history (a `glint_text::Editor`), syntax tree (incremental reparse, background for slow cases), language, path, disk state (mtime/size, line ending, BOM), git [`GutterHunk`]s, [`Diagnostic`]s. Async load, atomic save, reload, conflict flag. Shared by any number of views. |
//! | [`Editor`] | A view: its own selections, folds, scroll, find state, caret animation. Implements every editor command as a GPUI action, IME through `EntityInputHandler`, mouse and trackpad input. Emits [`EditorEvent`]s. |
//! | [`EditorOptions`] | Every behavior knob as a plain value (`editor.*` / `files.*` settings). |
//! | [`actions`] | The actions, [`command_actions`] (VS Code command id → action), [`KEY_CONTEXT`], [`bind_builtin_keys`]. |
//! | [`io`] | Loading, atomic saving, save transforms (trim whitespace, final newline). |
//!
//! ## Usage
//!
//! ```ignore
//! use glint_editor::{Document, Editor, EditorEvent, EditorOptions};
//!
//! // Once at startup (after gpui_kit::init, glint_theme::init and glint_ui::init):
//! glint_editor::init(cx);              // Enter / Escape bindings in the "Editor" context
//! for (id, action) in glint_editor::command_actions() {
//!     // bind keymap.json keys for `id` to `action` in glint_editor::KEY_CONTEXT
//! }
//!
//! // Open a file and show it (twice, as a split).
//! let doc = cx.new(|cx| Document::open("src/main.rs", cx));
//! let left = cx.new(|cx| Editor::new(doc.clone(), window, cx));
//! let right = cx.new(|cx| Editor::new(doc.clone(), window, cx));
//! left.update(cx, |e, cx| e.set_options(EditorOptions { font_size: 14.0, ..Default::default() }, cx));
//! cx.subscribe(&left, |_, editor, event: &EditorEvent, cx| match event {
//!     EditorEvent::SelectionsChanged => {
//!         let (line, col) = editor.read(cx).cursor_position(cx); // info bar "42:9"
//!     }
//!     EditorEvent::CmdClick { offset } => { /* go to definition */ }
//!     _ => {}
//! }).detach();
//!
//! // Feed git and diagnostics from the outside.
//! doc.update(cx, |d, cx| d.set_diff_hunks(vec![GutterHunk::new(HunkKind::Added, 3..5)], cx));
//! doc.update(cx, |d, cx| d.set_diagnostics(vec![Diagnostic::new(10..14, Severity::Error, "E0425")], cx));
//!
//! // Save (⌘S is the app's command): applies trim / final-newline options, writes atomically.
//! left.update(cx, |e, cx| e.save(cx)).detach();
//! ```
//!
//! ## Wiring it into the app shell
//!
//! - **Keys.** Call [`init`] once (Enter / Shift+Enter → [`actions::Newline`], Escape →
//!   [`actions::Cancel`]). For every `keymap.json` binding whose command id appears in
//!   [`command_actions`], create a `gpui::KeyBinding` with that action in the
//!   [`KEY_CONTEXT`] (`"Editor"`) context. It sits on the editor root, so find-bar commands
//!   (⌘G, ⌥⌘C …) also work while the find input has focus; text commands only reach the text
//!   area. Escape-like commands (`cancelSelection`, `removeSecondaryCursors`,
//!   `closeFindWidget`) all close the find bar first, then drop extra carets, then collapse.
//! - **When-clause context.** `editorTextFocus` = the editor's `focus_handle` is focused;
//!   `findWidgetVisible` = [`Editor::is_find_open`]; `editorHasSelection` /
//!   `editorHasMultipleSelections` from [`Editor::selections`]; `editorLangId` from
//!   [`Editor::language`].
//! - **Info bar.** On [`EditorEvent::SelectionsChanged`] / [`EditorEvent::Edited`] read
//!   [`Editor::cursor_position`], [`Editor::selection_length`],
//!   [`Editor::indentation_label`], [`Editor::encoding_label`],
//!   [`Editor::line_ending_label`], [`Editor::language_name`] and
//!   [`Editor::symbol_path_at_cursor`] (breadcrumbs).
//! - **Tabs.** [`Editor::title`], [`Editor::is_dirty`] (+ [`EditorEvent::DirtyChanged`]),
//!   [`Document::has_conflict`] (+ [`DocumentEvent::ConflictChanged`]).
//! - **Files.** Share one [`Document`] per path between splits. Call
//!   [`Document::check_disk`] on watcher events and window activation; ⌘S →
//!   [`Editor::save`]; Save As → [`Document::save_as`].
//! - **Git / problems.** Push [`GutterHunk`]s (`glint_project::git::diff_hunks` rows map
//!   1:1) with [`Document::set_diff_hunks`] and LSP diagnostics with
//!   [`Document::set_diagnostics`]; both follow edits until replaced.
//! - **Settings.** Map `editor.*` / `files.*` onto [`EditorOptions`] and call
//!   [`Editor::set_options`] on every view (the editing part goes to the shared document).
//! - **Popups.** [`Editor::position_for_offset`] gives window coordinates of a caret slot.
//! - **Language features.** The editor draws the completion list and the hover card; the
//!   host fills them. On [`EditorEvent::Typed`] (a trigger character, a word) or
//!   [`EditorEvent::CompletionRequested`] (⌃Space) it asks a language server and calls
//!   [`Editor::show_completions`] with the text it asked about ([`Completions`]); the
//!   editor filters as typing goes on, follows the edits, and inserts the item (and its
//!   other edits) on Enter or Tab. [`EditorEvent::CompletionSelected`] says which item to
//!   resolve ([`Editor::resolve_completion`]). On [`EditorEvent::HoverRequested`] (the
//!   pointer rested, or ⌘K ⌘I) the card already shows the problems there; the host adds
//!   Markdown with [`Editor::show_hover`]. [`EditorEvent::CmdClick`] and
//!   [`EditorEvent::DefinitionRequested`] (F12) ask the host to go to a definition.
//!
//! ## Rendering
//!
//! Only visible rows are laid out. Shaped lines are cached between frames twice: per row
//! while the text, syntax generation, palette and font are unchanged (caret blinks and
//! scrolling back cost no shaping), and by content (an edit re-shapes only the lines whose
//! text or colors changed). Selections are rounded rectangles merged per line, find matches
//! amber, other occurrences of the word under the caret neutral, bracket pairs boxed,
//! indent guides with the active block brighter, diagnostics as squiggles plus gutter dots,
//! git changes as 3px bars, folded regions as a `⋯` chip, carets as 2px emerald bars with a
//! 60 ms ease-out glide and a smooth fade blink that pauses while typing. An overlay
//! scrollbar shows git, find, problem and caret markers; a problems chip and the find bar
//! sit at the top right. Every animation honors `theme.motion.animations` and the OS
//! reduce-motion setting.
//!
//! ## Soft wrap
//!
//! [`EditorOptions::soft_wrap`] ([`SoftWrap`]) wraps long lines like VS Code's
//! `editor.wordWrap`: at the view width (re-wrapped on resize and zoom), at a column, or
//! at the smaller of both. Rows break after whitespace and closing punctuation, before
//! opening brackets and around CJK ideographs; continuation rows keep the line's
//! indentation. [`display_map::WrapMap`] holds the breaks under the folds (Fenwick tree,
//! `O(log rows)` queries, edits re-wrap only the touched rows). ↑/↓ and paging move by
//! screen rows, Home/End act on the screen row first; [`Editor::row_top`],
//! [`Editor::row_at`] and [`Editor::row_span`] measure in screen rows. Documents above the
//! syntax size limit do not wrap.
//!
//! ## Large files
//!
//! Loading streams the file on the background executor. Above
//! [`EditorOptions::syntax_size_limit`] (4 MiB) there is no tree-sitter parse: the text is
//! plain, folding and structural selection are off, editing stays `O(log n)`. Lines longer
//! than [`layout::MAX_RENDERED_LINE_BYTES`] are cut when rendering (VS Code's
//! `editor.stopRenderingLineAfter`). Find runs on the background executor above 2 MiB and
//! stops at 19 999 matches.
//!
//! ## Commands
//!
//! [`command_actions`] lists every command id the editor implements: cursor movement and
//! selection (`cursorUp` … `cursorPageDownSelect`), deletion (`deleteLeft` …
//! `deleteAllRight`), clipboard with multi-cursor metadata, `undo` / `redo`, comments,
//! indentation, line moves and copies, `editor.action.joinLines`, multi-cursor and
//! occurrence selection, smart select, `cursorUndo`, bracket jump, problem navigation,
//! find / replace, and folding (`editor.fold`, `editor.unfold`, `editor.foldAll`,
//! `editor.unfoldAll`, `editor.toggleFold`).

#![forbid(unsafe_code)]
#![warn(missing_docs)]

// GPUI derive macros (`Action`, `IntoElement`) emit `gpui::` paths.
extern crate gpui_kit as gpui;

pub mod actions;
pub mod clipboard;
pub mod display_map;
mod document;
mod editor;
mod element;
pub mod encoding;
pub mod io;
pub mod layout;
pub mod motion;
mod options;
mod problem_text;
mod syntax_state;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

pub use actions::{KEY_CONTEXT, bind_builtin_keys, command_actions};
pub use display_map::{
    BlockId, BlockPlacement, BlockProps, Inlay, InlayKind, InlaySide, InlayStyle, RenderBlock,
};
pub use document::{
    Diagnostic, Document, DocumentEvent, GutterHunk, HunkKind, LoadState, Severity,
    document_from_text,
};
pub use editor::code_actions::{CodeActionItem, CodeActionKind};
pub use editor::snippets::{Snippet, Snippets, set_snippets, snippets_for};
pub use editor::{
    AnnotationCard, CompletionItem, Completions, Editor, EditorEvent, EditorLink, InlineNote,
    LineAnnotation, RowHighlight, code_highlighter,
};
pub use encoding::Encoding;
pub use io::{DiskState, LoadedFile, SaveOptions};
pub use options::{
    CursorBlinking, CursorStyle, DEFAULT_SYNTAX_SIZE_LIMIT, EditorOptions, FollowCursor,
    InlineDiagnosticsOptions, LineNumbers, RenderWhitespace, SmoothCaret, SoftWrap,
};
pub use problem_text::{DetailLine, DetailPart, DiagnosticDetail};

/// Registers the editor's built-in key bindings (Enter, Escape) in [`KEY_CONTEXT`].
/// Command keys come from the keymap through [`command_actions`].
pub fn init(cx: &mut gpui_kit::App) {
    bind_builtin_keys(cx);
}
