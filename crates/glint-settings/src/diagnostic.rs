//! Diagnostics with precise positions in a configuration file.

use std::fmt;
use std::ops::Range;
use std::path::Path;

/// A 1-based line/column position, as shown to users ("3:14").
///
/// `column` counts Unicode scalar values (chars) from the start of the line, so it
/// matches what most editors display for ASCII and BMP text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LineColumn {
    /// 1-based line number.
    pub line: u32,
    /// 1-based column, in chars.
    pub column: u32,
}

impl LineColumn {
    /// Computes the line/column of a byte `offset` in `text`.
    ///
    /// Offsets past the end are clamped; offsets inside a multi-byte char point at
    /// that char. `\n`, `\r\n` and a lone `\r` all end a line.
    /// A leading UTF-8 byte order mark is not counted as a column.
    pub fn of_offset(text: &str, offset: usize) -> Self {
        let mut cursor = Cursor::new(text);
        cursor.advance_to(offset)
    }
}

/// Incremental line/column computation: positions must be requested in increasing
/// offset order, so locating `k` diagnostics in a file of `n` bytes is `O(n + k)`.
struct Cursor<'t> {
    text: &'t str,
    offset: usize,
    position: LineColumn,
}

impl<'t> Cursor<'t> {
    fn new(text: &'t str) -> Self {
        // The byte order mark is invisible: skip it.
        let offset = if text.starts_with('\u{feff}') { 3 } else { 0 };
        Cursor {
            text,
            offset,
            position: LineColumn { line: 1, column: 1 },
        }
    }

    /// Moves to `offset` (clamped to the text, snapped back to a char boundary; never
    /// moves backwards) and returns its position.
    fn advance_to(&mut self, offset: usize) -> LineColumn {
        let mut target = offset.min(self.text.len());
        while !self.text.is_char_boundary(target) {
            target -= 1;
        }
        if target <= self.offset {
            return self.position;
        }
        let bytes = self.text.as_bytes();
        let LineColumn {
            mut line,
            mut column,
        } = self.position;
        for (i, c) in self.text[self.offset..target].char_indices() {
            let at = self.offset + i;
            let is_break = c == '\n' || (c == '\r' && bytes.get(at + 1) != Some(&b'\n'));
            if is_break {
                line = line.saturating_add(1);
                column = 1;
            } else if c != '\r' {
                column = column.saturating_add(1);
            }
        }
        self.offset = target;
        self.position = LineColumn { line, column };
        self.position
    }
}

/// Recomputes [`Diagnostic::position`] of every diagnostic from its `range.start` in one
/// pass over `text` (`O(text + k log k)` instead of `O(text × k)`).
pub fn locate_all(text: &str, diagnostics: &mut [Diagnostic]) {
    let mut order: Vec<usize> = (0..diagnostics.len()).collect();
    order.sort_by_key(|&i| diagnostics[i].range.start);
    let mut cursor = Cursor::new(text);
    for i in order {
        diagnostics[i].position = cursor.advance_to(diagnostics[i].range.start);
    }
}

impl fmt::Display for LineColumn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.line, self.column)
    }
}

/// How serious a [`Diagnostic`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    /// The file (or one entry of it) could not be used.
    Error,
    /// The entry was used or ignored, but probably not what the user meant
    /// (unknown key, unknown command, ...).
    Warning,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
        })
    }
}

/// A problem found in a settings or keymap file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// Error or warning.
    pub severity: Severity,
    /// Human readable message (English).
    pub message: String,
    /// Byte range in the source text (empty range when only a point is known).
    pub range: Range<usize>,
    /// Line/column of `range.start`.
    pub position: LineColumn,
    /// The setting key (or keymap entry index as `"#3"`) the diagnostic is about.
    pub key: Option<String>,
    /// Whether it says that Glint does not know a setting or a command. An extension read later
    /// may bring it, so the application waits for them before it says so.
    pub unknown: bool,
}

impl Diagnostic {
    /// Creates a diagnostic for `range` in `text`.
    pub fn new(
        severity: Severity,
        message: impl Into<String>,
        text: &str,
        range: Range<usize>,
    ) -> Self {
        Diagnostic {
            severity,
            message: message.into(),
            position: LineColumn::of_offset(text, range.start),
            range,
            key: None,
            unknown: false,
        }
    }

    /// A diagnostic whose [`Diagnostic::position`] is filled in later by [`locate_all`]
    /// (used when many diagnostics are produced for one file).
    pub(crate) fn unlocated(
        severity: Severity,
        message: impl Into<String>,
        range: Range<usize>,
    ) -> Self {
        Diagnostic {
            severity,
            message: message.into(),
            position: LineColumn::default(),
            range,
            key: None,
            unknown: false,
        }
    }

    /// An error at `range` in `text`.
    pub fn error(message: impl Into<String>, text: &str, range: Range<usize>) -> Self {
        Self::new(Severity::Error, message, text, range)
    }

    /// A warning at `range` in `text`.
    pub fn warning(message: impl Into<String>, text: &str, range: Range<usize>) -> Self {
        Self::new(Severity::Warning, message, text, range)
    }

    /// The file at `path` is there but cannot be read, as `error` says.
    pub(crate) fn unreadable(path: &Path, error: &str) -> Self {
        Self::error(format!("Cannot read {}: {error}", path.display()), "", 0..0)
    }

    /// Attaches the key the diagnostic is about.
    pub fn with_key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Says the warning is that Glint does not know a setting or a command.
    pub(crate) fn unknown(mut self) -> Self {
        self.unknown = true;
        self
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}: {}", self.position, self.severity, self.message)
    }
}

impl std::error::Error for Diagnostic {}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines end at LF, CRLF and a lone CR. Columns count characters: a byte order mark is none,
    /// and an offset inside a character is at that character.
    #[test]
    fn line_columns_of_offsets() {
        for (text, places) in [
            (
                "ab\ncd\r\nef\rgh",
                vec![
                    (999, "4:3"),
                    (0, "1:1"),
                    (2, "1:3"),
                    (3, "2:1"),
                    (7, "3:1"),
                    (10, "4:1"),
                ],
            ),
            ("é€x", vec![(5, "1:3"), (3, "1:2")]),
            ("\u{feff}{\n x", vec![(6, "2:2"), (0, "1:1"), (3, "1:1")]),
        ] {
            let problem = |&(at, _)| Diagnostic::unlocated(Severity::Error, "x", at..at);
            let mut problems: Vec<_> = places.iter().map(problem).collect();
            locate_all(text, &mut problems);
            for (problem, (at, place)) in problems.iter().zip(places) {
                let alone = LineColumn::of_offset(text, at).to_string();
                assert_eq!(alone, place, "{text:?} at {at}");
                assert_eq!(
                    problem.position.to_string(),
                    place,
                    "{text:?} at {at}, of many"
                );
            }
        }
    }
}
