//! Coordinate conversions and text queries on a [`Rope`].
//!
//! Every method clamps out-of-range input instead of panicking: offsets past
//! the end are clamped to the end, offsets inside a multi-byte character are
//! rounded down to its start, rows past the last line refer to the last line.

use std::borrow::Cow;
use std::ops::Range;

use ropey::{LineType, Rope, RopeSlice};
use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete};

use crate::chars;
use crate::point::{Bias, Point, PointUtf16};

/// The line metric used everywhere in Glint. Buffers are normalized to `\n`,
/// so LF-only line breaks are exact.
pub const LINE_TYPE: LineType = LineType::LF;

/// Upper bound on chunk lookups while searching for a grapheme boundary;
/// protects against pathological inputs (e.g. megabytes of combining marks).
const MAX_GRAPHEME_STEPS: usize = 4096;

/// Converts a rope slice to a string, borrowing when it is contiguous.
pub fn slice_to_cow(slice: RopeSlice<'_>) -> Cow<'_, str> {
    match slice.as_str() {
        Some(s) => Cow::Borrowed(s),
        None => {
            let mut s = String::with_capacity(slice.len());
            for chunk in slice.chunks() {
                s.push_str(chunk);
            }
            Cow::Owned(s)
        }
    }
}

/// Extension methods on [`Rope`] for byte-offset based editing.
///
/// Import it with `use glint_text::RopeExt;`.
pub trait RopeExt {
    /// Number of lines (at least 1; a trailing `\n` starts a new empty line).
    fn line_count(&self) -> usize;
    /// Row containing `offset`.
    fn row_of(&self, offset: usize) -> usize;
    /// Byte offset of the start of `row`.
    fn line_start(&self, row: usize) -> usize;
    /// Byte offset of the end of `row`, excluding its line break.
    fn line_end(&self, row: usize) -> usize;
    /// `line_start(row)..line_end(row)`.
    fn line_range(&self, row: usize) -> Range<usize>;
    /// Length of `row` in bytes, excluding its line break.
    fn line_len(&self, row: usize) -> usize;
    /// Text of `row` without its line break (borrowed when contiguous).
    fn line_text(&self, row: usize) -> Cow<'_, str>;
    /// Text in `range` (clamped).
    fn text_in(&self, range: Range<usize>) -> String;
    /// Rounds `offset` to a char boundary inside the text.
    fn clip_offset(&self, offset: usize, bias: Bias) -> usize;
    /// Clamps a point to the text (row to the last line, column to the line
    /// end, rounded to a char boundary).
    fn clip_point(&self, point: Point, bias: Bias) -> Point;
    /// The point at the end of the text.
    fn max_point(&self) -> Point;
    /// Byte offset → row and byte column.
    fn offset_to_point(&self, offset: usize) -> Point;
    /// Row and byte column → byte offset (clamped).
    fn point_to_offset(&self, point: Point) -> usize;
    /// Byte offset → offset in UTF-16 code units from the start of the text.
    fn offset_to_utf16(&self, offset: usize) -> usize;
    /// UTF-16 code unit offset → byte offset (clamped; a position inside a
    /// surrogate pair maps to the start of the character).
    fn utf16_to_offset(&self, utf16: usize) -> usize;
    /// Byte offset → row and UTF-16 column (LSP `Position`).
    fn offset_to_point_utf16(&self, offset: usize) -> PointUtf16;
    /// Row and UTF-16 column → byte offset; a column past the end of the line
    /// clamps to the line end, as LSP requires.
    fn point_utf16_to_offset(&self, point: PointUtf16) -> usize;
    /// Byte offset → index in chars from the start of the text.
    fn offset_to_char_index(&self, offset: usize) -> usize;
    /// Char index → byte offset (clamped).
    fn char_index_to_offset(&self, char_index: usize) -> usize;
    /// Column of `offset` in chars from the start of its line.
    fn char_column(&self, offset: usize) -> usize;
    /// Character starting at `offset`.
    fn char_at(&self, offset: usize) -> Option<char>;
    /// Character ending at `offset`.
    fn char_before(&self, offset: usize) -> Option<char>;
    /// The next grapheme-cluster boundary after `offset` (or the end).
    fn next_grapheme_boundary(&self, offset: usize) -> usize;
    /// The previous grapheme-cluster boundary before `offset` (or 0).
    fn prev_grapheme_boundary(&self, offset: usize) -> usize;
    /// Display column of `offset` (tabs expanded, wide chars count 2).
    fn display_column(&self, offset: usize, tab_size: usize) -> usize;
    /// Offset on `row` closest to display column `column` (grapheme aligned).
    fn offset_for_display_column(&self, row: usize, column: usize, tab_size: usize) -> usize;
    /// Offset of the first non-whitespace character of `row` (line end if
    /// the line is blank).
    fn first_non_whitespace(&self, row: usize) -> usize;
}

impl RopeExt for Rope {
    #[inline]
    fn line_count(&self) -> usize {
        self.len_lines(LINE_TYPE)
    }

    #[inline]
    fn row_of(&self, offset: usize) -> usize {
        self.byte_to_line_idx(offset.min(self.len()), LINE_TYPE)
    }

    #[inline]
    fn line_start(&self, row: usize) -> usize {
        let row = row.min(self.line_count() - 1);
        self.line_to_byte_idx(row, LINE_TYPE)
    }

    #[inline]
    fn line_end(&self, row: usize) -> usize {
        let count = self.line_count();
        if row + 1 < count {
            // The buffer is LF-normalized, so a line break is one byte.
            self.line_to_byte_idx(row + 1, LINE_TYPE) - 1
        } else {
            self.len()
        }
    }

    #[inline]
    fn line_range(&self, row: usize) -> Range<usize> {
        self.line_start(row)..self.line_end(row)
    }

    #[inline]
    fn line_len(&self, row: usize) -> usize {
        let r = self.line_range(row);
        r.end - r.start
    }

    fn line_text(&self, row: usize) -> Cow<'_, str> {
        slice_to_cow(self.slice(self.line_range(row)))
    }

    fn text_in(&self, range: Range<usize>) -> String {
        let start = self.clip_offset(range.start, Bias::Left);
        let end = self.clip_offset(range.end, Bias::Left).max(start);
        slice_to_cow(self.slice(start..end)).into_owned()
    }

    fn clip_offset(&self, offset: usize, bias: Bias) -> usize {
        let len = self.len();
        if offset >= len {
            return len;
        }
        match bias {
            Bias::Left => self.floor_char_boundary(offset),
            Bias::Right => self.ceil_char_boundary(offset),
        }
    }

    fn clip_point(&self, point: Point, bias: Bias) -> Point {
        let row = point.row.min(self.line_count() - 1);
        let range = self.line_range(row);
        let offset = (range.start + point.column).min(range.end);
        let offset = self.clip_offset(offset, bias).min(range.end);
        Point::new(row, offset - range.start)
    }

    fn max_point(&self) -> Point {
        self.offset_to_point(self.len())
    }

    #[inline]
    fn offset_to_point(&self, offset: usize) -> Point {
        let offset = offset.min(self.len());
        let row = self.byte_to_line_idx(offset, LINE_TYPE);
        Point::new(row, offset - self.line_to_byte_idx(row, LINE_TYPE))
    }

    #[inline]
    fn point_to_offset(&self, point: Point) -> usize {
        let row = point.row.min(self.line_count() - 1);
        let range = self.line_range(row);
        let offset = range.start.saturating_add(point.column).min(range.end);
        self.clip_offset(offset, Bias::Left)
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        self.byte_to_utf16_idx(offset.min(self.len()))
    }

    fn utf16_to_offset(&self, utf16: usize) -> usize {
        self.utf16_to_byte_idx(utf16.min(self.len_utf16()))
    }

    fn offset_to_point_utf16(&self, offset: usize) -> PointUtf16 {
        let offset = self.clip_offset(offset, Bias::Left);
        let row = self.row_of(offset);
        let start = self.line_start(row);
        PointUtf16::new(
            row,
            self.byte_to_utf16_idx(offset) - self.byte_to_utf16_idx(start),
        )
    }

    fn point_utf16_to_offset(&self, point: PointUtf16) -> usize {
        let row = point.row.min(self.line_count() - 1);
        let range = self.line_range(row);
        let base = self.byte_to_utf16_idx(range.start);
        let target = base.saturating_add(point.column).min(self.len_utf16());
        self.utf16_to_byte_idx(target).min(range.end)
    }

    fn offset_to_char_index(&self, offset: usize) -> usize {
        self.byte_to_char_idx(offset.min(self.len()))
    }

    fn char_index_to_offset(&self, char_index: usize) -> usize {
        self.char_to_byte_idx(char_index.min(self.len_chars()))
    }

    fn char_column(&self, offset: usize) -> usize {
        let offset = self.clip_offset(offset, Bias::Left);
        let start = self.line_start(self.row_of(offset));
        self.byte_to_char_idx(offset) - self.byte_to_char_idx(start)
    }

    fn char_at(&self, offset: usize) -> Option<char> {
        self.get_char(offset).ok()
    }

    fn char_before(&self, offset: usize) -> Option<char> {
        if offset == 0 || offset > self.len() {
            return None;
        }
        let offset = self.floor_char_boundary(offset);
        if offset == 0 {
            return None;
        }
        self.chars_at(offset).prev()
    }

    fn next_grapheme_boundary(&self, offset: usize) -> usize {
        next_grapheme_boundary(self, offset)
    }

    fn prev_grapheme_boundary(&self, offset: usize) -> usize {
        prev_grapheme_boundary(self, offset)
    }

    fn display_column(&self, offset: usize, tab_size: usize) -> usize {
        let offset = self.clip_offset(offset, Bias::Left);
        let row = self.row_of(offset);
        let start = self.line_start(row);
        let prefix = slice_to_cow(self.slice(start..offset));
        chars::display_width(&prefix, tab_size)
    }

    fn offset_for_display_column(&self, row: usize, column: usize, tab_size: usize) -> usize {
        let range = self.line_range(row);
        let line = slice_to_cow(self.slice(range.clone()));
        range.start + chars::byte_index_for_display_column(&line, column, tab_size)
    }

    fn first_non_whitespace(&self, row: usize) -> usize {
        let range = self.line_range(row);
        let mut offset = range.start;
        for ch in self.slice(range).chars() {
            if ch != ' ' && ch != '\t' {
                break;
            }
            offset += 1;
        }
        offset
    }
}

fn next_grapheme_boundary(rope: &Rope, offset: usize) -> usize {
    let len = rope.len();
    if offset >= len {
        return len;
    }
    let offset = rope.floor_char_boundary(offset);
    let (mut chunk, mut chunk_start) = rope.chunk(offset);
    let mut cursor = GraphemeCursor::new(offset, len, true);
    for _ in 0..MAX_GRAPHEME_STEPS {
        match cursor.next_boundary(chunk, chunk_start) {
            Ok(Some(n)) => return n,
            Ok(None) => return len,
            Err(GraphemeIncomplete::NextChunk) => {
                let next = chunk_start + chunk.len();
                if next >= len {
                    return len;
                }
                (chunk, chunk_start) = rope.chunk(next);
            }
            Err(GraphemeIncomplete::PreContext(n)) => {
                if n == 0 || n > len {
                    break;
                }
                let (ctx, ctx_start) = rope.chunk(n - 1);
                cursor.provide_context(&ctx[..n - ctx_start], ctx_start);
            }
            Err(_) => break,
        }
    }
    // Degenerate input: fall back to the next char boundary.
    rope.ceil_char_boundary((offset + 1).min(len))
}

fn prev_grapheme_boundary(rope: &Rope, offset: usize) -> usize {
    let len = rope.len();
    let offset = rope.floor_char_boundary(offset.min(len));
    if offset == 0 {
        return 0;
    }
    let (mut chunk, mut chunk_start) = rope.chunk(offset);
    let mut cursor = GraphemeCursor::new(offset, len, true);
    for _ in 0..MAX_GRAPHEME_STEPS {
        match cursor.prev_boundary(chunk, chunk_start) {
            Ok(Some(n)) => return n,
            Ok(None) => return 0,
            Err(GraphemeIncomplete::PrevChunk) => {
                if chunk_start == 0 {
                    break;
                }
                (chunk, chunk_start) = rope.chunk(chunk_start - 1);
            }
            Err(GraphemeIncomplete::PreContext(n)) => {
                if n == 0 || n > len {
                    break;
                }
                let (ctx, ctx_start) = rope.chunk(n - 1);
                cursor.provide_context(&ctx[..n - ctx_start], ctx_start);
            }
            Err(_) => break,
        }
    }
    rope.floor_char_boundary(offset - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rope_queries_clamp() {
        let lines = Rope::from_str("ab\n\t cd\n\nxyz");
        // A row, its range, its text and where that starts. A row past the end is the last one.
        for (row, range, text, first) in [
            (0, 0..2, "ab", 0),
            (1, 3..7, "\t cd", 5),
            (2, 8..8, "", 8),
            (3, 9..12, "xyz", 9),
            (99, 9..12, "xyz", 9),
        ] {
            assert_eq!(lines.line_range(row), range, "{row}");
            assert_eq!(lines.line_text(row), text, "{row}");
            assert_eq!(lines.first_non_whitespace(row), first, "{row}");
        }
        assert_eq!(lines.offset_for_display_column(99, 1, 4), 10);

        // Offsets and points, both ways. 😀 is 4 bytes and 2 UTF-16 units, é is 2 bytes and 1.
        let wide = Rope::from_str("a😀é\nx中");
        for (offset, point, utf16) in [
            (0, Point::new(0, 0), PointUtf16::new(0, 0)),
            (5, Point::new(0, 5), PointUtf16::new(0, 3)),
            (7, Point::new(0, 7), PointUtf16::new(0, 4)),
            (8, Point::new(1, 0), PointUtf16::new(1, 0)),
            (12, Point::new(1, 4), PointUtf16::new(1, 2)),
        ] {
            assert_eq!(wide.offset_to_point(offset), point);
            assert_eq!(wide.point_to_offset(point), offset);
            assert_eq!(wide.offset_to_point_utf16(offset), utf16);
            assert_eq!(wide.point_utf16_to_offset(utf16), offset);
        }
        // Past the end of a line: its end. Past the last row: that column of the last one.
        assert_eq!(wide.point_to_offset(Point::new(0, 99)), 7);
        assert_eq!(wide.point_utf16_to_offset(PointUtf16::new(0, 99)), 7);
        assert_eq!(wide.point_to_offset(Point::new(9, 1)), 9);
        assert_eq!(wide.point_utf16_to_offset(PointUtf16::new(9, 1)), 9);
        assert_eq!(wide.offset_to_point(99), Point::new(1, 4));
        assert_eq!(wide.max_point(), Point::new(1, 4));
        assert_eq!(wide.offset_to_utf16(99), 7);
        assert_eq!(wide.utf16_to_offset(99), 12);
        assert_eq!(wide.offset_to_char_index(8), 4);
        assert_eq!(wide.char_index_to_offset(4), 8);
        assert_eq!(wide.char_column(5), 2);
        // Inside a character: its start, or its end when asked for.
        assert_eq!(wide.point_to_offset(Point::new(0, 3)), 1);
        assert_eq!(wide.point_utf16_to_offset(PointUtf16::new(0, 2)), 1);
        let inside = Point::new(1, 2);
        assert_eq!(wide.clip_point(inside, Bias::Left), Point::new(1, 1));
        assert_eq!(
            wide.clip_point(Point::new(9, 9), Bias::Left),
            wide.max_point()
        );
        assert_eq!(wide.clip_offset(3, Bias::Left), 1);
        assert_eq!(wide.clip_offset(3, Bias::Right), 5);
        assert_eq!(wide.clip_offset(99, Bias::Left), 12);

        // The characters around an offset. From inside of one, the character before is the one
        // before it, and none starts there.
        assert_eq!(wide.char_before(12), Some('中'));
        assert_eq!(wide.char_before(11), Some('x'));
        assert_eq!(wide.char_at(1), Some('😀'));
        assert_eq!(wide.char_at(2), None);
        assert_eq!((wide.char_before(0), wide.char_before(99)), (None, None));
        assert_eq!(wide.char_at(99), None);
        assert_eq!(wide.next_grapheme_boundary(99), 12);
        assert_eq!(wide.prev_grapheme_boundary(99), 9);

        // Nothing is there to find in an empty text.
        let empty = Rope::from_str("");
        assert_eq!((empty.line_count(), empty.line_range(0)), (1, 0..0));
        assert_eq!(empty.offset_to_point(5), Point::ZERO);
        assert_eq!(empty.point_to_offset(Point::new(3, 3)), 0);
        assert_eq!(empty.offset_to_point_utf16(0), PointUtf16::new(0, 0));
        assert_eq!((empty.char_at(0), empty.char_before(0)), (None, None));
        assert_eq!(empty.next_grapheme_boundary(0), 0);
        assert_eq!(empty.prev_grapheme_boundary(0), 0);
        assert_eq!(empty.first_non_whitespace(0), 0);
    }

    #[test]
    fn graphemes_with_thousands_of_combining_marks_do_not_hang() {
        let text = format!("a{}b", "\u{301}".repeat(20_000));
        let rope = Rope::from_str(&text);
        let next = rope.next_grapheme_boundary(0);
        assert!(next > 0 && rope.is_char_boundary(next));
        let last = rope.len() - 1;
        let previous = rope.prev_grapheme_boundary(last);
        assert!(previous < last && rope.is_char_boundary(previous));
    }
}
