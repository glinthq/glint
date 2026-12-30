//! Where linters point: lines and columns in their units, turned into
//! [`Position`]s (0-based line, byte column).

use glint_platform::num::saturate;

use crate::Position;

/// The lines of a text, for looking columns up.
pub(crate) struct Lines<'a> {
    text: &'a str,
    /// Byte offset of each line's start.
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
        Self { text, starts }
    }

    /// Line `line` (0-based) without its line break; empty past the end.
    pub(crate) fn line(&self, line: usize) -> &'a str {
        let Some(&start) = self.starts.get(line) else {
            return "";
        };
        let end = self
            .starts
            .get(line + 1)
            .map_or(self.text.len(), |next| next - 1);
        self.text[start..end].trim_end_matches('\r')
    }

    /// The position of byte `offset` of the text (clamped to its end, and
    /// moved back to a character's start).
    pub(crate) fn position(&self, offset: usize) -> Position {
        let mut offset = offset.min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        let line = match self.starts.binary_search(&offset) {
            Ok(line) => line,
            Err(next) => next - 1,
        };
        Position::new(saturate(line), saturate(offset - self.starts[line]))
    }

    /// A 1-based line and a 1-based column counted in UTF-16 code units
    /// (ESLint: JavaScript's string indices).
    pub(crate) fn at_utf16(&self, line: u64, column: u64) -> Position {
        let row = saturate(line.saturating_sub(1));
        let units = saturate(column.saturating_sub(1));
        let text = self.line(row);
        let mut seen = 0;
        let mut bytes = text.len();
        for (at, ch) in text.char_indices() {
            if seen >= units {
                bytes = at;
                break;
            }
            seen += ch.len_utf16();
        }
        Position::new(saturate(row), saturate(bytes))
    }

    /// A 1-based line and a 1-based column counted in characters (Ruff,
    /// rustc).
    pub(crate) fn at_chars(&self, line: u64, column: u64) -> Position {
        let row = saturate(line.saturating_sub(1));
        Position::new(saturate(row), saturate(char_column(self.line(row), column)))
    }
}

/// The byte column of the 1-based character column `column` in `line`.
pub(crate) fn char_column(line: &str, column: u64) -> usize {
    let chars = saturate(column.saturating_sub(1));
    line.char_indices()
        .nth(chars)
        .map_or(line.len(), |(at, _)| at)
}

/// The first lines of what a program wrote to explain itself, without ANSI
/// colours: short enough for a notification.
pub(crate) fn explain(output: &str) -> String {
    let plain = strip_ansi(output);
    let mut lines: Vec<&str> = plain
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    lines.truncate(4);
    let mut text = lines.join("\n");
    if text.len() > 600 {
        let mut end = 600;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push('…');
    }
    text
}

fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for end in chars.by_ref() {
                if end.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_in_every_unit_become_bytes() {
        // é is 2 bytes, 1 UTF-16 unit; 😀 is 4 bytes, 2 UTF-16 units.
        let text = "let a = 1\nconst é = \"😀\"; foo(é)\r\nend";
        let lines = Lines::new(text);
        assert_eq!(lines.line(1), "const é = \"😀\"; foo(é)");
        assert_eq!(lines.line(2), "end");
        assert_eq!(lines.line(9), "");
        // `foo`: after `const é = "😀"; `.
        let foo = u32::try_from(lines.line(1).find("foo").unwrap()).unwrap();
        assert_eq!(lines.at_utf16(2, 17), Position::new(1, foo));
        assert_eq!(lines.at_chars(2, 16), Position::new(1, foo));
        // Past the end of a line: its end.
        assert_eq!(lines.at_utf16(1, 99), Position::new(0, 9));
        assert_eq!(lines.at_chars(3, 99), Position::new(2, 3));
        // Byte offsets: the second line starts at 10.
        assert_eq!(lines.position(0), Position::new(0, 0));
        assert_eq!(lines.position(10), Position::new(1, 0));
        assert_eq!(lines.position(10 + foo as usize), Position::new(1, foo));
        // Inside é (bytes 16..18): back to its start.
        assert_eq!(lines.position(17), Position::new(1, 6));
        assert_eq!(lines.position(9999), Position::new(2, 3));
    }

    #[test]
    fn what_a_program_says_is_shortened_and_plain() {
        let said = "\u{1b}[31merror\u{1b}[0m: no config\n\n  at a\n  at b\n  at c\n  at d\n";
        assert_eq!(explain(said), "error: no config\nat a\nat b\nat c");
    }
}
