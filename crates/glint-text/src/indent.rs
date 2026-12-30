//! Indentation detection and indentation strings.

use crate::chars::leading_whitespace_len;

/// How a file is indented.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IndentStyle {
    /// Hard tabs.
    Tabs,
    /// Spaces; the payload is the indent width in columns.
    Spaces(usize),
}

impl IndentStyle {
    /// Whether this style inserts spaces.
    pub fn insert_spaces(self) -> bool {
        matches!(self, IndentStyle::Spaces(_))
    }
}

/// Maximum number of lines examined by [`detect_indent`].
pub const DETECT_MAX_LINES: usize = 10_000;

/// Guesses the indentation of `lines` (VS Code's heuristic, simplified):
/// tabs vs. spaces by majority of indented lines, the width by the most
/// frequent difference between consecutive space-indented lines.
///
/// Returns `None` when there is no indented line to learn from.
///
/// ```
/// use glint_text::{detect_indent, IndentStyle};
/// let src = "fn main() {\n  let x = 1;\n  if x {\n    y();\n  }\n}\n";
/// assert_eq!(detect_indent(src.lines()), Some(IndentStyle::Spaces(2)));
/// assert_eq!(detect_indent("a\n\tb\n".lines()), Some(IndentStyle::Tabs));
/// ```
pub fn detect_indent<'a>(lines: impl IntoIterator<Item = &'a str>) -> Option<IndentStyle> {
    let mut tab_lines = 0usize;
    let mut space_lines = 0usize;
    let mut diff_counts = [0usize; 9];
    let mut prev_spaces: Option<usize> = None;

    for line in lines.into_iter().take(DETECT_MAX_LINES) {
        let ws = &line[..leading_whitespace_len(line)];
        if ws.len() == line.len() {
            // Blank lines carry no information.
            continue;
        }
        let tabs = ws.bytes().filter(|&b| b == b'\t').count();
        let spaces = ws.len() - tabs;
        if tabs > 0 && ws.starts_with('\t') {
            tab_lines += 1;
        } else if spaces > 1 {
            space_lines += 1;
        }
        if tabs == 0 {
            if let Some(prev) = prev_spaces {
                let diff = prev.abs_diff(spaces);
                if (1..diff_counts.len()).contains(&diff) {
                    diff_counts[diff] += 1;
                }
            }
            prev_spaces = Some(spaces);
        } else {
            prev_spaces = None;
        }
    }

    if tab_lines == 0 && space_lines == 0 {
        return None;
    }
    if tab_lines > space_lines {
        return Some(IndentStyle::Tabs);
    }

    let mut best = 0usize;
    let mut width = 4usize;
    for candidate in [2usize, 4, 6, 8, 3, 5, 7] {
        if diff_counts[candidate] > best {
            best = diff_counts[candidate];
            width = candidate;
        }
    }
    // "2 4 2 4" files read as 4 but are really 2-space indented.
    if width == 4
        && diff_counts[4] > 0
        && diff_counts[2] > 0
        && diff_counts[2] * 2 >= diff_counts[4]
    {
        width = 2;
    }
    Some(IndentStyle::Spaces(width))
}

/// Builds whitespace that spans `columns` display columns: tabs first when
/// `insert_spaces` is false, then spaces for the remainder.
pub fn indent_string(columns: usize, tab_size: usize, insert_spaces: bool) -> String {
    let tab_size = tab_size.max(1);
    if insert_spaces {
        " ".repeat(columns)
    } else {
        let mut s = "\t".repeat(columns / tab_size);
        s.push_str(&" ".repeat(columns % tab_size));
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Buffer;

    #[test]
    fn indentation_is_detected() {
        use IndentStyle::{Spaces, Tabs};
        for (text, want) in [
            ("a\n    b\n        c\n    d\ne\n", Some(Spaces(4))),
            ("a:\n  b:\n    c: 1\n  d: 2\n", Some(Spaces(2))),
            (
                "fn a() {\n\tlet x = 1;\n\tif x {\n\t\ty();\n\t}\n}\n",
                Some(Tabs),
            ),
            ("", None),
            ("x\ny\n", None),
            // Spaces on an empty line say nothing.
            ("x\n   \n", None),
        ] {
            assert_eq!(Buffer::from_str(text).detected_indent(), want, "{text:?}");
        }
    }

    #[test]
    fn strings() {
        assert_eq!(indent_string(6, 4, true), "      ");
        assert_eq!(indent_string(6, 4, false), "\t  ");
    }
}
