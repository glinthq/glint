//! # glint-text
//!
//! The UI-independent text core of Glint: a rope [`Buffer`] with versions,
//! dirty tracking, line-ending/BOM preservation and transactional undo; a
//! multi-selection model; [`ChangeSet`]s that produce tree-sitter compatible
//! [`TextEdit`]s; the VS Code command set on [`Editor`]; find/replace; and
//! bracket matching.
//!
//! ## Conventions
//!
//! - **Byte offsets everywhere.** Offsets are `usize` bytes on char
//!   boundaries. [`Point`] is `{ row, column }` with a byte column (the
//!   tree-sitter convention). [`PointUtf16`] and UTF-16 offsets serve LSP and
//!   macOS IME; char indices and display columns (tabs expanded, wide chars
//!   = 2) are available through [`RopeExt`].
//! - **LF in memory.** Text is normalized to `\n` on load and on every
//!   insertion; the detected [`LineEnding`] (and a UTF-8 BOM) is restored by
//!   [`BufferSnapshot::write_to`] / [`BufferSnapshot::to_saved_string`].
//! - **No panics on bad input.** Out-of-range offsets are clamped; invalid
//!   change sets are rejected with [`ChangeSetError`].
//! - **No UI types.** Rendering, wrapping and key bindings live in
//!   `glint-editor`; this crate does the editing.
//!
//! ## Example
//!
//! ```
//! use glint_text::{Buffer, EditConfig, Editor, Motion, Point, RopeExt};
//!
//! let mut editor = Editor::new(Buffer::from_str("fn main() {}\n"), EditConfig::default());
//! editor.set_cursor(11); // between the braces
//!
//! // Enter splits `{|}` and indents; the result carries tree-sitter edits.
//! let applied = editor.newline().expect("text changed");
//! assert_eq!(editor.text(), "fn main() {\n    \n}\n");
//! assert_eq!(applied.edits[0].start_point, Point::new(0, 11));
//!
//! // Typing auto-closes brackets and quotes.
//! editor.insert("(");
//! editor.insert("\"");
//! assert_eq!(editor.buffer().text().line_text(1), "    (\"\")");
//!
//! // Multi-cursor: add a cursor below, move both to the line start.
//! editor.add_cursor_below();
//! editor.move_cursors(Motion::LineStart, false);
//! assert_eq!(editor.selections().len(), 2);
//!
//! // Undo restores text and selections, typing is grouped.
//! editor.undo();
//! editor.undo();
//! assert_eq!(editor.text(), "fn main() {}\n");
//!
//! // Coordinates for LSP / IME.
//! let rope = editor.buffer().text();
//! assert_eq!(rope.offset_to_point_utf16(4).column, 4);
//! ```
//!
//! ## Pieces
//!
//! - [`Buffer`] / [`BufferSnapshot`]: text, versions, dirty state, history.
//!   [`Buffer::edit`] applies a [`ChangeSet`] and returns [`Applied`] with
//!   the tree-sitter edits; [`Buffer::from_reader`] streams a file in;
//!   [`Buffer::snapshot`] is `O(1)` and `Send`, [`BufferSnapshot::write_to`]
//!   saves.
//! - [`Editor`]: a buffer + [`SelectionSet`] + [`EditConfig`] with every
//!   editing, movement, selection, clipboard and find command. Commands that
//!   change text return `Option<Applied>`; [`Editor::transaction`] groups
//!   several commands into one undo step.
//! - [`Searcher`]: literal/regex search, case, whole word, replacements.
//! - [`matching_bracket`], [`enclosing_brackets`]: bounded scans.
//! - [`detect_indent`]: load-time detection.
//!
//! ## Commands (VS Code id → method)
//!
//! | VS Code command | `Editor` method |
//! |---|---|
//! | `type` | [`Editor::insert`] |
//! | Enter, `editor.action.insertLineAfter` / `Before` | [`Editor::newline`], [`Editor::insert_line_below`] / [`Editor::insert_line_above`] |
//! | `deleteLeft` / `deleteRight` | [`Editor::backspace`] / [`Editor::delete`] |
//! | `deleteWordLeft` / `deleteWordRight` | [`Editor::delete_word_left`] / [`Editor::delete_word_right`] |
//! | `deleteAllLeft` / `deleteAllRight` | [`Editor::delete_to_line_start`] / [`Editor::delete_to_line_end`] |
//! | `tab` / `outdent` | [`Editor::tab`] / [`Editor::shift_tab`] |
//! | `editor.action.indentLines` / `outdentLines` | [`Editor::indent_lines`] / [`Editor::outdent_lines`] |
//! | `editor.action.commentLine` | [`Editor::toggle_line_comment`] (token from the language) |
//! | `editor.action.moveLinesUpAction` / `Down` | [`Editor::move_lines_up`] / [`Editor::move_lines_down`] |
//! | `editor.action.copyLinesUpAction` / `Down` | [`Editor::duplicate_lines_up`] / [`Editor::duplicate_lines_down`] |
//! | `editor.action.deleteLines` | [`Editor::delete_lines`] |
//! | `cursorLeft`, `cursorWordStartLeft`, `cursorHome`, `cursorTop`, … (+`Select`) | [`Editor::move_cursors`] with a [`Motion`] and `extend` |
//! | `editor.action.jumpToBracket` | [`Motion::MatchingBracket`] |
//! | `editor.action.selectAll` / `expandLineSelection` | [`Editor::select_all`] / [`Editor::select_line`] |
//! | `editor.action.insertCursorAbove` / `Below` | [`Editor::add_cursor_above`] / [`Editor::add_cursor_below`] |
//! | `editor.action.addSelectionToNextFindMatch` | [`Editor::select_next_occurrence`] |
//! | `editor.action.selectHighlights` | [`Editor::select_all_occurrences`] |
//! | `removeSecondaryCursors` / `cancelSelection` | [`Editor::collapse_selections`] |
//! | `editor.action.clipboardCopyAction` / `Cut` / `Paste` | [`Editor::copy`] / [`Editor::cut`] / [`Editor::paste`] ([`Editor::paste_text`] for foreign text) |
//! | `undo` / `redo` | [`Editor::undo`] / [`Editor::redo`] |
//! | reload from disk / formatter output | [`Editor::set_text`] (minimal diff, selections mapped) |
//! | find widget: next / previous / select all / replace / replace all | [`Editor::find_next`] / [`Editor::find_prev`] / [`Editor::select_all_matches`] / [`Editor::replace_next`] / [`Editor::replace_all`] |
//!
//! ## Feeding tree-sitter
//!
//! [`TextEdit`] mirrors `tree_sitter::InputEdit` field by field (points are
//! row + byte column). Apply the records of one [`Applied`] in order:
//!
//! ```ignore
//! for e in &applied.edits {
//!     tree.edit(&tree_sitter::InputEdit {
//!         start_byte: e.start_byte,
//!         old_end_byte: e.old_end_byte,
//!         new_end_byte: e.new_end_byte,
//!         start_position: tree_sitter::Point::new(e.start_point.row, e.start_point.column),
//!         old_end_position: tree_sitter::Point::new(e.old_end_point.row, e.old_end_point.column),
//!         new_end_position: tree_sitter::Point::new(e.new_end_point.row, e.new_end_point.column),
//!     });
//! }
//! ```
//!
//! For LSP incremental sync, send [`Applied::changes`] edits in **reverse**
//! order (each range is then valid in the document the server holds),
//! converting offsets with [`RopeExt::offset_to_point_utf16`] on the text
//! *before* the edit (keep a [`BufferSnapshot`]).

#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

pub mod brackets;
pub mod buffer;
pub mod change;
pub mod chars;
pub mod config;
pub mod editor;
pub mod history;
pub mod indent;
pub mod line_ending;
pub mod point;
pub mod rope_ext;
pub mod search;
pub mod selection;
pub mod snippet;
pub mod word;

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

pub use ropey;
pub use ropey::{Rope, RopeSlice};

pub use brackets::{BracketMatch, enclosing_brackets, matching_bracket};
pub use buffer::{
    Applied, Buffer, BufferSnapshot, DEFAULT_UNDO_GROUP_INTERVAL, EditMeta, Reverted,
};
pub use change::{ChangeSet, ChangeSetError, Edit, TextEdit};
pub use chars::{CharClass, DEFAULT_WORD_SEPARATORS, WordClassifier};
pub use config::{AutoPair, EditConfig, EnterRules};
pub use editor::{
    ClipboardItem, ClipboardSegment, ColumnDirection, Editor, MAX_MATCH_SELECTIONS, Motion,
};
pub use history::{Composition, EditKind};
pub use indent::{IndentStyle, detect_indent};
pub use line_ending::LineEnding;
pub use point::{Bias, Point, PointUtf16};
pub use rope_ext::{LINE_TYPE, RopeExt};
pub use search::{SearchError, SearchQuery, Searcher};
pub use selection::{Goal, Selection, SelectionSet};
