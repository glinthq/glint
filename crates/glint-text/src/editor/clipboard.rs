//! Copy, cut and paste with multi-cursor distribution and whole-line
//! semantics.

use crate::buffer::Applied;
use crate::history::EditKind;
use crate::line_ending;
use crate::rope_ext::RopeExt;

use super::{Batch, Editor, Place};

/// One selection's share of a clipboard item.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ClipboardSegment {
    /// The copied text.
    pub text: String,
    /// Copied from an empty selection: a whole line including its `\n`.
    pub whole_line: bool,
}

/// What a copy produced. The view writes [`ClipboardItem::text`] to the
/// system clipboard and keeps the item; on paste, when the system clipboard
/// still holds `text`, it passes the item to [`Editor::paste`] (preserving
/// per-cursor segments and whole-line mode), otherwise it calls
/// [`Editor::paste_text`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ClipboardItem {
    /// The plain text (segments joined by `\n`; whole lines concatenated).
    pub text: String,
    /// One segment per selection, in document order.
    pub segments: Vec<ClipboardSegment>,
}

impl ClipboardItem {
    fn from_segments(segments: Vec<ClipboardSegment>) -> Self {
        let mut text = String::new();
        for (i, s) in segments.iter().enumerate() {
            if i > 0 && !segments[i - 1].whole_line {
                text.push('\n');
            }
            text.push_str(&s.text);
        }
        Self { text, segments }
    }

    /// Whether every segment is a whole line.
    pub fn is_whole_line(&self) -> bool {
        !self.segments.is_empty() && self.segments.iter().all(|s| s.whole_line)
    }
}

/// The range of `row` including one adjacent line break (the following one,
/// or the preceding one on the last line), as removed by a whole-line cut.
fn line_with_break(rope: &ropey::Rope, row: usize) -> std::ops::Range<usize> {
    if row + 1 < rope.line_count() {
        rope.line_start(row)..rope.line_start(row + 1)
    } else if row > 0 {
        rope.line_end(row - 1)..rope.len()
    } else {
        0..rope.len()
    }
}

impl Editor {
    /// ⌘C (`editor.action.clipboardCopyAction`). With every selection empty
    /// (and `empty_selection_clipboard` on) copies the caret lines.
    /// Returns `None` when there is nothing to copy.
    pub fn copy(&self) -> Option<ClipboardItem> {
        let rope = self.buffer.text();
        if self.selections.all_empty() {
            if !self.config.empty_selection_clipboard {
                return None;
            }
            let mut segments = Vec::new();
            let mut last_row = None;
            for sel in self.selections.iter() {
                let row = rope.row_of(sel.head);
                if last_row == Some(row) {
                    continue;
                }
                last_row = Some(row);
                let mut text = rope.line_text(row).into_owned();
                text.push('\n');
                segments.push(ClipboardSegment {
                    text,
                    whole_line: true,
                });
            }
            return Some(ClipboardItem::from_segments(segments));
        }
        // Mixed empty and non-empty selections (VS Code): a caret copies its
        // line's text (once per line, without the line break) when
        // `empty_selection_clipboard` is on, and nothing otherwise.
        let mut segments = Vec::with_capacity(self.selections.len());
        let mut last_row = None;
        for sel in self.selections.iter() {
            let row = rope.row_of(sel.start());
            if sel.is_empty() {
                if self.config.empty_selection_clipboard && last_row != Some(row) {
                    segments.push(ClipboardSegment {
                        text: rope.line_text(row).into_owned(),
                        whole_line: false,
                    });
                }
            } else {
                segments.push(ClipboardSegment {
                    text: rope.text_in(sel.range()),
                    whole_line: false,
                });
            }
            last_row = Some(row);
        }
        Some(ClipboardItem::from_segments(segments))
    }

    /// ⌘X (`editor.action.clipboardCutAction`). Without a selection cuts the
    /// caret lines; with mixed carets and selections, carets cut their whole
    /// line (when `empty_selection_clipboard` is on) and selections their
    /// text.
    pub fn cut(&mut self) -> Option<(ClipboardItem, Option<Applied>)> {
        let item = self.copy()?;
        let applied = if item.is_whole_line() {
            self.delete_lines()
        } else {
            let rope = self.buffer.text();
            let whole_lines = self.config.empty_selection_clipboard;
            let ranges = self
                .selections
                .iter()
                .map(|s| {
                    if s.is_empty() && whole_lines {
                        line_with_break(rope, rope.row_of(s.head))
                    } else {
                        s.range()
                    }
                })
                .collect();
            self.delete_ranges(ranges, EditKind::Other)
        };
        Some((item, applied))
    }

    /// ⌘V with an item produced by [`Editor::copy`]/[`Editor::cut`]: one
    /// segment per caret when the counts match; whole-line items are pasted
    /// above the caret lines.
    pub fn paste(&mut self, item: &ClipboardItem) -> Option<Applied> {
        let n = self.selections.len();
        if item.segments.len() == n && n > 1 {
            let all_lines = item.is_whole_line() && self.selections.all_empty();
            let texts: Vec<(String, bool)> = item
                .segments
                .iter()
                .map(|s| (line_ending::normalize(&s.text).into_owned(), all_lines))
                .collect();
            return self.paste_each(texts);
        }
        if item.is_whole_line() && (item.segments.len() == 1 || n == 1) {
            let whole = self.selections.all_empty();
            let text = line_ending::normalize(&item.text).into_owned();
            return self.paste_each(vec![(text, whole); n]);
        }
        self.paste_text(&item.text)
    }

    /// ⌘V with external text. With several carets and one line per caret
    /// (`multi_cursor_paste_spread`), each caret gets one line.
    pub fn paste_text(&mut self, text: &str) -> Option<Applied> {
        let text = line_ending::normalize(text).into_owned();
        let n = self.selections.len();
        if n > 1 && self.config.multi_cursor_paste_spread {
            let body = text.strip_suffix('\n').unwrap_or(&text);
            let lines: Vec<&str> = body.split('\n').collect();
            if lines.len() == n {
                return self
                    .paste_each(lines.into_iter().map(|l| (l.to_string(), false)).collect());
            }
        }
        self.paste_each(vec![(text, false); n])
    }

    /// Pastes `texts[i]` at selection `i` (one entry per selection); `whole_line` inserts at the start
    /// of the caret's line instead of at the caret.
    fn paste_each(&mut self, texts: Vec<(String, bool)>) -> Option<Applied> {
        let rope = self.buffer.text();
        let mut batch = Batch::default();
        for (sel, (text, whole_line)) in self.selections.iter().zip(texts) {
            if whole_line && sel.is_empty() {
                let start = rope.line_start(rope.row_of(sel.head));
                batch.push_edit(start..start, text);
                batch
                    .places
                    .push(Place::Mapped(*sel, crate::point::Bias::Right));
            } else {
                let len = text.len();
                let e = batch.push_edit(sel.range(), text);
                batch.places.push(Place::Caret {
                    edit: e,
                    offset: len,
                });
            }
        }
        self.finish(batch, EditKind::Other)
    }
}
