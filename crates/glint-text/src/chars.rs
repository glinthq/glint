//! Character classes (VS Code word classes) and display widths.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// VS Code's default `editor.wordSeparators`.
pub const DEFAULT_WORD_SEPARATORS: &str = "`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/?";

/// The class of a character for word movement, word deletion and word
/// selection, as in VS Code's `WordCharacterClass`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CharClass {
    /// Letters, digits, `_` and everything not listed as a separator.
    Regular,
    /// Space, tab and other non-newline Unicode whitespace.
    Whitespace,
    /// A character listed in the word separators.
    Separator,
}

/// Classifies characters according to a word-separator string.
///
/// ```
/// use glint_text::{CharClass, WordClassifier};
/// let c = WordClassifier::default();
/// assert_eq!(c.class('a'), CharClass::Regular);
/// assert_eq!(c.class('.'), CharClass::Separator);
/// assert_eq!(c.class(' '), CharClass::Whitespace);
/// ```
#[derive(Clone, Debug)]
pub struct WordClassifier {
    ascii: [CharClass; 128],
    other_separators: Vec<char>,
}

impl WordClassifier {
    /// Builds a classifier from a separator string (each char is a separator).
    pub fn new(separators: &str) -> Self {
        let mut ascii = [CharClass::Regular; 128];
        let mut other_separators = Vec::new();
        for ch in separators.chars() {
            if ch.is_whitespace() {
                continue;
            }
            if ch.is_ascii() {
                ascii[ch as usize] = CharClass::Separator;
            } else if !other_separators.contains(&ch) {
                other_separators.push(ch);
            }
        }
        for (byte, slot) in (0_u8..).zip(ascii.iter_mut()) {
            let ch = char::from(byte);
            if ch.is_ascii_whitespace() || ch == '\u{b}' {
                *slot = CharClass::Whitespace;
            }
        }
        Self {
            ascii,
            other_separators,
        }
    }

    /// The class of `ch`. Newlines are classified as whitespace; word
    /// operations treat them as line boundaries before consulting the class.
    #[inline]
    pub fn class(&self, ch: char) -> CharClass {
        if ch.is_ascii() {
            return self.ascii[ch as usize];
        }
        if ch.is_whitespace() {
            CharClass::Whitespace
        } else if self.other_separators.contains(&ch) {
            CharClass::Separator
        } else {
            CharClass::Regular
        }
    }

    /// Whether `ch` is part of a word (class [`CharClass::Regular`]).
    #[inline]
    pub fn is_word(&self, ch: char) -> bool {
        self.class(ch) == CharClass::Regular
    }
}

impl Default for WordClassifier {
    fn default() -> Self {
        Self::new(DEFAULT_WORD_SEPARATORS)
    }
}

/// Display width of one grapheme cluster that is not a tab: wide (CJK,
/// emoji) clusters take 2 columns, every other non-empty cluster at least 1.
#[inline]
pub fn grapheme_width(grapheme: &str) -> usize {
    if grapheme.is_empty() {
        return 0;
    }
    if grapheme.is_ascii() {
        return grapheme.len();
    }
    grapheme.width().max(1)
}

/// Advances display column `column` over `text`, expanding tabs to the next
/// multiple of `tab_size`.
pub fn advance_display_column(text: &str, mut column: usize, tab_size: usize) -> usize {
    let tab_size = tab_size.max(1);
    if text.is_ascii() {
        for b in text.bytes() {
            if b == b'\t' {
                column += tab_size - column % tab_size;
            } else {
                column += 1;
            }
        }
        return column;
    }
    for g in text.graphemes(true) {
        if g == "\t" {
            column += tab_size - column % tab_size;
        } else {
            column += grapheme_width(g);
        }
    }
    column
}

/// The display width of `text` starting at column 0.
pub fn display_width(text: &str, tab_size: usize) -> usize {
    advance_display_column(text, 0, tab_size)
}

/// Byte index in `line` (a single line without its newline) whose display
/// column is closest to `target`; ties round to the left. Always returns a
/// grapheme boundary.
pub fn byte_index_for_display_column(line: &str, target: usize, tab_size: usize) -> usize {
    let tab_size = tab_size.max(1);
    let mut column = 0;
    for (idx, g) in line.grapheme_indices(true) {
        if column >= target {
            return idx;
        }
        let next = if g == "\t" {
            column + (tab_size - column % tab_size)
        } else {
            column + grapheme_width(g)
        };
        if next > target {
            // The target falls inside this grapheme: pick the closer edge.
            return if next - target < target - column {
                idx + g.len()
            } else {
                idx
            };
        }
        column = next;
    }
    line.len()
}

/// Number of bytes of leading spaces and tabs in `line`.
pub fn leading_whitespace_len(line: &str) -> usize {
    line.bytes()
        .take_while(|b| *b == b' ' || *b == b'\t')
        .count()
}

/// Whether `text` consists only of spaces and tabs (true for "").
pub fn is_blank(text: &str) -> bool {
    text.bytes().all(|b| b == b' ' || b == b'\t')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Rope, RopeExt};

    #[test]
    fn classes() {
        let c = WordClassifier::default();
        assert_eq!(c.class('_'), CharClass::Regular);
        assert_eq!(c.class('9'), CharClass::Regular);
        assert_eq!(c.class('é'), CharClass::Regular);
        assert_eq!(c.class('中'), CharClass::Regular);
        assert_eq!(c.class('\t'), CharClass::Whitespace);
        assert_eq!(c.class('\u{3000}'), CharClass::Whitespace);
        assert_eq!(c.class('-'), CharClass::Separator);
        assert_eq!(c.class('\\'), CharClass::Separator);
        let custom = WordClassifier::new("-→");
        assert_eq!(custom.class('.'), CharClass::Regular);
        assert_eq!(custom.class('→'), CharClass::Separator);
    }

    #[test]
    fn display_columns() {
        let family = "👨\u{200d}👩\u{200d}👧";
        // Asks the line alone, and as the second line of a text.
        let offset_at = |line: &str, column, tab| {
            let rope = Rope::from_str(&format!("中\n{line}\nx"));
            let offset = byte_index_for_display_column(line, column, tab);
            assert_eq!(rope.offset_for_display_column(1, column, tab), 4 + offset);
            offset
        };
        let column_at = |line: &str, offset, tab| {
            let rope = Rope::from_str(&format!("中\n{line}\nx"));
            let column = display_width(&line[..offset], tab);
            assert_eq!(rope.display_column(4 + offset, tab), column);
            column
        };
        // A line, its tab size, an offset in it and the column it is drawn at.
        for (line, tab, offset, column) in [
            ("abc", 4, 0, 0),
            ("abc", 4, 3, 3),
            ("\tab中c", 4, 1, 4),
            ("\tab中c", 4, 3, 6),
            // A wide character takes two columns, what combines with the one before it none.
            ("\tab中c", 4, 6, 8),
            ("e\u{301}x", 4, 3, 1),
            (family, 4, family.len(), 2),
            // A tab goes to the next stop.
            ("ab\tc\t中\td", 4, 3, 4),
            ("ab\tc\t中\td", 4, 5, 8),
            ("ab\tc\t中\td", 4, 9, 12),
            // A tab size of 0 counts as 1.
            ("ab\tc", 0, 3, 3),
        ] {
            assert_eq!(column_at(line, offset, tab), column, "{line:?} at {offset}");
            assert_eq!(offset_at(line, column, tab), offset, "{line:?}: {column}");
        }
        // A column inside a tab or a wide character: the nearer edge of it, the left one of
        // equals. A column past the end: the end.
        for (line, column, offset) in [
            ("\tab中c", 1, 0),
            ("\tab中c", 2, 0),
            ("\tab中c", 3, 1),
            ("\tab中c", 7, 3),
            ("\tab中c", 100, 7),
            ("ab\tc", 3, 2),
        ] {
            assert_eq!(offset_at(line, column, 4), offset, "{line:?}: {column}");
        }
    }
}
