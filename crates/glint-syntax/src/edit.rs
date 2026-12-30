//! Edit records: [`Point`] and [`TextEdit`], field-compatible with tree-sitter's
//! `InputEdit` and with the edits `glint-text` reports after applying a change set.

use std::ops::Range;

use ropey::Rope;

use crate::text::point_at;

/// A position as row and **byte** column (tree-sitter's convention). Rows are separated by
/// `\n`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Point {
    /// Zero-based row.
    pub row: usize,
    /// Zero-based byte offset from the start of the row.
    pub column: usize,
}

impl Point {
    /// A point at `row`, byte `column`.
    pub const fn new(row: usize, column: usize) -> Self {
        Self { row, column }
    }

    /// The point reached after inserting `inserted` at `self`.
    fn advance(self, inserted: &str) -> Self {
        match inserted.rfind('\n') {
            Some(last_newline) => Self {
                row: self.row + inserted.bytes().filter(|&b| b == b'\n').count(),
                column: inserted.len() - last_newline - 1,
            },
            None => Self {
                row: self.row,
                column: self.column + inserted.len(),
            },
        }
    }
}

impl From<Point> for tree_sitter::Point {
    fn from(point: Point) -> Self {
        tree_sitter::Point::new(point.row, point.column)
    }
}

impl From<tree_sitter::Point> for Point {
    fn from(point: tree_sitter::Point) -> Self {
        Point::new(point.row, point.column)
    }
}

/// One replacement in the document, in the shape tree-sitter expects: the bytes
/// `start_byte..old_end_byte` of the old text were replaced by `start_byte..new_end_byte` of
/// the new text.
///
/// A change set with several replacements is passed as a slice, in ascending order, each
/// edit expressed in the coordinates produced by the edits before it (exactly what applying
/// them one by one to the text produces).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextEdit {
    /// Start of the replaced range (same in old and new text).
    pub start_byte: usize,
    /// End of the replaced range in the old text.
    pub old_end_byte: usize,
    /// End of the inserted text in the new text.
    pub new_end_byte: usize,
    /// Point of `start_byte`.
    pub start_point: Point,
    /// Point of `old_end_byte` in the old text.
    pub old_end_point: Point,
    /// Point of `new_end_byte` in the new text.
    pub new_end_point: Point,
}

impl TextEdit {
    /// The edit that replaces `range` of `old_text` with `new_text`. Call it with the text
    /// as it was *before* the replacement. `range` is clamped to the text.
    pub fn replace(old_text: &Rope, range: Range<usize>, new_text: &str) -> Self {
        let old_end_byte = range.end.min(old_text.len());
        let start_byte = range.start.min(old_end_byte);
        let start_point = point_at(old_text, start_byte);
        Self {
            start_byte,
            old_end_byte,
            new_end_byte: start_byte + new_text.len(),
            start_point,
            old_end_point: point_at(old_text, old_end_byte),
            new_end_point: start_point.advance(new_text),
        }
    }

    /// The edit that inserts `text` at `offset` of `old_text`.
    pub fn insert(old_text: &Rope, offset: usize, text: &str) -> Self {
        Self::replace(old_text, offset..offset, text)
    }

    /// Maps a byte offset of the old text into the new text. Offsets inside the replaced
    /// range move to its start; offsets at or after its end shift with it.
    fn map_offset(&self, offset: usize) -> usize {
        if offset >= self.old_end_byte {
            // Saturating: the fields are public, a malformed edit must not overflow.
            (offset - self.old_end_byte).saturating_add(self.new_end_byte)
        } else if offset > self.start_byte {
            self.start_byte
        } else {
            offset
        }
    }

    /// Maps a byte range of the old text into the new text (tree-sitter's `ts_range_edit`
    /// rule: a range ending at or after the replaced range grows or shrinks with it).
    pub(crate) fn map_range(&self, range: Range<usize>) -> Range<usize> {
        let start = self.map_offset(range.start);
        let end = self.map_offset(range.end).max(start);
        start..end
    }

    pub(crate) fn to_input_edit(self) -> tree_sitter::InputEdit {
        tree_sitter::InputEdit {
            start_byte: self.start_byte,
            old_end_byte: self.old_end_byte,
            new_end_byte: self.new_end_byte,
            start_position: self.start_point.into(),
            old_end_position: self.old_end_point.into(),
            new_end_position: self.new_end_point.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// tree-sitter moves its nodes by these numbers. A row ends at `\n`, a column counts bytes.
    #[test]
    fn an_edit_has_these_bytes_and_points() {
        let text = Rope::from_str("é\r\n    let x = 1;\nend");
        let backwards = Range { start: 6, end: 5 };
        for (range, typed, bytes, points) in [
            (12..13, "value\n", [12, 13, 18], [(1, 8), (1, 9), (2, 0)]),
            (0..0, "a\n\nbc", [0, 0, 5], [(0, 0), (0, 0), (2, 2)]),
            (2..2, "é", [2, 2, 4], [(0, 2), (0, 2), (0, 4)]),
            (3..19, "", [3, 19, 3], [(0, 3), (2, 0), (0, 3)]),
            // Past the end, and the wrong way round.
            (30..40, "x", [22, 22, 23], [(2, 3), (2, 3), (2, 4)]),
            (backwards, "x", [5, 5, 6], [(1, 1), (1, 1), (1, 2)]),
        ] {
            let edit = TextEdit::replace(&text, range.clone(), typed);
            let got = [edit.start_byte, edit.old_end_byte, edit.new_end_byte];
            assert_eq!(got, bytes, "{range:?}");
            let got = [edit.start_point, edit.old_end_point, edit.new_end_point];
            assert_eq!(got.map(|p| (p.row, p.column)), points, "{range:?}");
        }
    }

    #[test]
    fn map_offsets_and_ranges() {
        let text = Rope::from_str("0123456789");
        let shorter = TextEdit::replace(&text, 3..6, "ab");
        let insert = TextEdit::insert(&text, 5, "xyz");
        for (edit, range, moved) in [
            (shorter, 2..3, 2..3),
            (shorter, 4..5, 3..3),
            (shorter, 6..9, 5..8),
            (shorter, 0..10, 0..9),
            // Text typed at a range's end belongs to it, at its start it does not.
            (insert, 2..5, 2..8),
            (insert, 5..7, 8..10),
        ] {
            assert_eq!(edit.map_range(range.clone()), moved, "{range:?}");
        }
    }
}
