//! Positions: Glint's byte offsets against the line + column a server
//! counts in the negotiated encoding.
//!
//! The client offers `utf-8` first (the identity for Glint's byte columns,
//! taken by rust-analyzer, clangd, ruff and TypeScript 7) and `utf-16`, the
//! one every server must accept and the default when a server names none.
//! `utf-32` is understood too. A column past the end of its line means the
//! end of the line; one inside a character snaps to its start.

use gen_lsp_types::{Position, Range};
use glint_platform::num::saturate;
use glint_text::{Point, Rope, RopeExt};
use serde_json::{Value, json};

/// How a server counts columns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Encoding {
    /// Bytes of UTF-8.
    Utf8,
    /// UTF-16 code units (the protocol's default).
    #[default]
    Utf16,
    /// Characters (Unicode scalar values).
    Utf32,
}

impl Encoding {
    /// What the client offers, in order of preference.
    pub fn offered() -> Value {
        json!(["utf-8", "utf-16"])
    }

    fn units_of(self, ch: char) -> usize {
        match self {
            Encoding::Utf8 => ch.len_utf8(),
            Encoding::Utf16 => ch.len_utf16(),
            Encoding::Utf32 => 1,
        }
    }

    /// The length of `text` in this encoding's units.
    pub fn len(self, text: &str) -> u32 {
        let units = match self {
            Encoding::Utf8 => text.len(),
            Encoding::Utf16 => text.encode_utf16().count(),
            Encoding::Utf32 => text.chars().count(),
        };
        saturate(units)
    }

    /// The column of byte column `byte` of `line` (clamped to the line).
    pub fn column(self, line: &str, byte: usize) -> u32 {
        let mut byte = byte.min(line.len());
        while !line.is_char_boundary(byte) {
            byte -= 1;
        }
        self.len(&line[..byte])
    }

    /// The byte column of `character` units into `line`: the end of the line
    /// past it, the start of a character it falls inside.
    pub fn byte(self, line: &str, character: u32) -> usize {
        let wanted = character as usize;
        if self == Encoding::Utf8 {
            let mut byte = wanted.min(line.len());
            while !line.is_char_boundary(byte) {
                byte -= 1;
            }
            return byte;
        }
        let mut units = 0;
        for (byte, ch) in line.char_indices() {
            let next = units + self.units_of(ch);
            if next > wanted {
                return byte;
            }
            units = next;
        }
        line.len()
    }

    /// The position of byte `offset` of `text`.
    pub fn position(self, text: &Rope, offset: usize) -> Position {
        let point = text.offset_to_point(offset.min(text.len()));
        let line = text.line_text(point.row);
        Position {
            line: saturate(point.row),
            character: self.column(&line, point.column),
        }
    }

    /// The range of bytes `range` of `text`.
    pub fn range(self, text: &Rope, range: std::ops::Range<usize>) -> Range {
        Range {
            start: self.position(text, range.start),
            end: self.position(text, range.end),
        }
    }

    /// The row and byte column of `position` in `text` (a line past the end
    /// is the end of the text).
    pub fn point(self, text: &Rope, position: &Position) -> Point {
        let row = position.line as usize;
        if row >= text.line_count() {
            return text.max_point();
        }
        let line = text.line_text(row);
        Point::new(row, self.byte(&line, position.character))
    }

    /// The byte offset of `position` in `text`.
    pub fn offset(self, text: &Rope, position: &Position) -> usize {
        text.point_to_offset(self.point(text, position))
    }

    /// The byte range of `range` in `text` (never reversed).
    pub fn byte_range(self, text: &Rope, range: &Range) -> std::ops::Range<usize> {
        let start = self.offset(text, &range.start);
        let end = self.offset(text, &range.end).max(start);
        start..end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same places in bytes and in a server's units, to and back. A column inside a character
    /// is its start, one past the end of a line is that end.
    #[test]
    fn columns_and_positions_in_each_encoding() {
        use Encoding::{Utf8, Utf16, Utf32};
        // a (1 byte), é (2), € (3), 😀 (4 bytes, two units of UTF-16), b.
        let line = "aé€😀b";
        for (byte, utf16, utf32) in [
            (0, 0, 0),
            (1, 1, 1),
            (3, 2, 2),
            (6, 3, 3),
            (10, 5, 4),
            (11, 6, 5),
        ] {
            for (encoding, column) in [(Utf8, saturate(byte)), (Utf16, utf16), (Utf32, utf32)] {
                assert_eq!(encoding.column(line, byte), column, "{encoding:?} {byte}");
                assert_eq!(encoding.byte(line, column), byte, "{encoding:?} {column}");
            }
        }
        for (encoding, column, byte) in [
            (Utf8, 8, 6),
            (Utf16, 4, 6),
            (Utf8, 99, 11),
            (Utf16, 99, 11),
            (Utf32, 99, 11),
        ] {
            assert_eq!(encoding.byte(line, column), byte, "{encoding:?} {column}");
        }
        for (encoding, byte, column) in [(Utf8, 8, 6), (Utf16, 8, 3), (Utf16, 99, 6)] {
            assert_eq!(encoding.column(line, byte), column, "{encoding:?} {byte}");
        }

        let text = Rope::from_str("fn main() {\n    let s = \"😀\";\n}\n");
        let quote = 12 + 17;
        for (encoding, offset, line, character) in [
            (Utf16, quote, 1, 15),
            (Utf8, quote, 1, 17),
            (Utf16, text.len(), 3, 0),
        ] {
            let position = Position { line, character };
            assert_eq!(encoding.position(&text, offset), position);
            assert_eq!(encoding.offset(&text, &position), offset, "{position:?}");
        }
        let position = |line, character| Position { line, character };
        let past = position(40, 0);
        assert_eq!(Utf16.offset(&text, &past), text.len(), "past the last line");
        let (start, end) = (position(2, 1), position(0, 0));
        let reversed = Utf16.byte_range(&text, &Range { start, end });
        assert!(reversed.is_empty() && reversed.start == reversed.end);
    }
}
