//! Links in the terminal's text: what is under the pointer, and which cells
//! it covers.
//!
//! Two kinds, as other terminals have them:
//!
//! - **Hyperlinks** a program printed with OSC 8 (`ls --hyperlink`, `gh`,
//!   `cargo` …): the cells carry their target.
//! - **Addresses in the text**: `http://`, `https://` and `file://` URLs a
//!   program printed as plain text (a dev server's `http://localhost:3000`).
//!   A URL that wrapped onto the next row is one link: rows joined by a soft
//!   wrap are read as one line.
//! - **File paths** a compiler, a linter or a test runner printed:
//!   `src/main.rs:12:5`, `./app.ts(10,3)`, `/abs/path.py`. Only a path the
//!   host finds as a file is a link ([`PathResolver`]); the line and column
//!   after it go along.
//!
//! Only `http`, `https` and `file` targets are links: a terminal must not
//! hand an arbitrary scheme to the system.

use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use glint_platform::num::saturate;

use crate::model::{CellFlags, Snapshot};

/// The file a `file://` link names (percent-escapes decoded), if it is one.
pub fn file_path(target: &str) -> Option<PathBuf> {
    let rest = target
        .strip_prefix("file://")
        .or_else(|| target.strip_prefix("FILE://"))?;
    // `file://host/path`: only this machine's files.
    let path = match rest.strip_prefix("localhost") {
        Some(path) => path,
        None => rest,
    };
    if !path.starts_with('/') {
        return None;
    }
    let bytes = path.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (bytes[i], bytes.get(i + 1), bytes.get(i + 2)) {
            (b'%', Some(&h), Some(&l)) if hex(h).is_some() && hex(l).is_some() => {
                decoded.push(saturate::<u8>(
                    hex(h).unwrap_or(0) * 16 + hex(l).unwrap_or(0),
                ));
                i += 3;
            }
            (b, _, _) => {
                decoded.push(b);
                i += 1;
            }
        }
    }
    let path = String::from_utf8(decoded).ok()?;
    Some(PathBuf::from(native_path(&path, cfg!(windows))))
}

/// The path part of a `file://` address as the system writes paths: on Windows
/// `/C:/p/a.rs` is `C:\p\a.rs` (the slash before a drive belongs to the
/// address, not to the path).
fn native_path(path: &str, windows: bool) -> String {
    if !windows {
        return path.to_string();
    }
    let bytes = path.as_bytes();
    let drive = bytes.len() >= 3 && bytes[1].is_ascii_alphabetic() && bytes[2] == b':';
    let path = if drive { &path[1..] } else { path };
    path.replace('/', "\\")
}

/// A link in the visible grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// Where it goes: `https://…`, `file://…` (a file path's absolute path).
    pub target: String,
    /// For a file: the 1-based line and column the text named after it.
    pub position: Option<(u32, u32)>,
    /// The cells it covers: viewport rows and their column ranges, top to
    /// bottom.
    pub cells: Vec<(usize, Range<usize>)>,
}

/// Turns a path as a program printed it (`src/main.rs`, `./a.ts`, `~/x.py`)
/// into the file it names, if that file exists: the host knows the folders
/// it may be relative to.
pub type PathResolver = Rc<dyn Fn(&str) -> Option<PathBuf>>;

impl Link {
    /// Whether the link covers the cell at `row`, `col`.
    pub fn covers(&self, row: usize, col: usize) -> bool {
        self.cells
            .iter()
            .any(|(r, cols)| *r == row && cols.contains(&col))
    }
}

/// Schemes a link may have.
const SCHEMES: [&str; 3] = ["https://", "http://", "file://"];

/// Whether `target` is one Glint opens (see the module docs).
pub fn is_openable(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    SCHEMES
        .iter()
        .any(|scheme| lower.starts_with(scheme) && lower.len() > scheme.len())
}

/// The link at the cell `row`, `col` of the visible grid, if there is one.
/// File paths are links only with a `resolver`.
pub fn link_at(
    snapshot: &Snapshot,
    row: usize,
    col: usize,
    resolver: Option<&PathResolver>,
) -> Option<Link> {
    if row >= snapshot.rows() || col >= snapshot.cols() {
        return None;
    }
    let line = LogicalLine::around(snapshot, row);
    let at = line.index_of(row, col)?;
    if let Some(link) = line.hyperlink_at(snapshot, at) {
        return Some(link);
    }
    if let Some(link) = line.url_at(at) {
        return Some(link);
    }
    line.path_at(at, resolver?)
}

/// The text of the rows that a soft wrap joins into one line, with where
/// each character sits.
struct LogicalLine {
    chars: Vec<char>,
    /// The cell of each character: viewport row, column, and its width in
    /// cells (2 for a wide character).
    cells: Vec<(usize, usize, usize)>,
}

impl LogicalLine {
    fn around(snapshot: &Snapshot, row: usize) -> Self {
        let wraps = |row: usize| {
            snapshot
                .row(row)
                .last()
                .is_some_and(|cell| cell.flags.contains(CellFlags::WRAPLINE))
        };
        let mut first = row;
        while first > 0 && wraps(first - 1) {
            first -= 1;
        }
        let mut last = row;
        while last + 1 < snapshot.rows() && wraps(last) {
            last += 1;
        }
        let mut chars = Vec::new();
        let mut cells = Vec::new();
        for r in first..=last {
            for (c, cell) in snapshot.row(r).iter().enumerate() {
                if cell.is_spacer() {
                    continue;
                }
                let width = if cell.flags.contains(CellFlags::WIDE_CHAR) {
                    2
                } else {
                    1
                };
                let ch = if cell.ch == '\0' || cell.ch.is_control() {
                    ' '
                } else {
                    cell.ch
                };
                chars.push(ch);
                cells.push((r, c, width));
            }
        }
        Self { chars, cells }
    }

    /// The character index of the cell `row`, `col` (the second half of a
    /// wide character is the character).
    fn index_of(&self, row: usize, col: usize) -> Option<usize> {
        self.cells
            .iter()
            .position(|&(r, c, width)| r == row && (c..c + width).contains(&col))
    }

    /// The cells of characters `range`, grouped by row.
    fn span(&self, range: Range<usize>) -> Vec<(usize, Range<usize>)> {
        let mut out: Vec<(usize, Range<usize>)> = Vec::new();
        for &(row, col, width) in &self.cells[range] {
            match out.last_mut() {
                Some((r, cols)) if *r == row && cols.end == col => cols.end = col + width,
                _ => out.push((row, col..col + width)),
            }
        }
        out
    }

    /// An OSC 8 hyperlink at character `at`: the run of characters around it
    /// with the same target.
    fn hyperlink_at(&self, snapshot: &Snapshot, at: usize) -> Option<Link> {
        let target_of = |index: usize| {
            let (row, col, _) = self.cells[index];
            snapshot.row(row)[col].hyperlink().map(str::to_owned)
        };
        let target = target_of(at)?;
        if !is_openable(&target) {
            return None;
        }
        let mut start = at;
        while start > 0 && target_of(start - 1).as_deref() == Some(target.as_str()) {
            start -= 1;
        }
        let mut end = at + 1;
        while end < self.cells.len() && target_of(end).as_deref() == Some(target.as_str()) {
            end += 1;
        }
        Some(Link {
            cells: self.span(start..end),
            target,
            position: None,
        })
    }

    /// A URL printed as text that covers character `at`.
    fn url_at(&self, at: usize) -> Option<Link> {
        let text: String = self.chars.iter().collect();
        // Character index of each byte offset's character.
        let char_at: Vec<usize> = text
            .char_indices()
            .enumerate()
            .flat_map(|(index, (_, ch))| std::iter::repeat_n(index, ch.len_utf8()))
            .collect();
        let lower = text.to_ascii_lowercase();
        let mut from = 0;
        while from < lower.len() {
            let (offset, scheme) = SCHEMES
                .iter()
                .filter_map(|scheme| lower[from..].find(scheme).map(|i| (from + i, *scheme)))
                .min_by_key(|(offset, _)| *offset)?;
            let start = char_at[offset];
            // A scheme inside a word (`xhttps://`) starts no link.
            let inside_word = start > 0 && self.chars[start - 1].is_alphanumeric();
            let end = start + url_len(&self.chars[start..]);
            if !inside_word && end > start + scheme.len() {
                if (start..end).contains(&at) {
                    let target: String = self.chars[start..end].iter().collect();
                    return Some(Link {
                        target,
                        position: None,
                        cells: self.span(start..end),
                    });
                }
                if start > at {
                    return None;
                }
            }
            from = text
                .char_indices()
                .nth(end.max(start + 1))
                .map_or(text.len(), |(byte, _)| byte);
        }
        None
    }
}

impl LogicalLine {
    /// A file path that covers character `at`, with the line and column after
    /// it, if `resolver` finds the file.
    fn path_at(&self, at: usize, resolver: &PathResolver) -> Option<Link> {
        // Each run of path characters, with the position written after it:
        // the one whose span (`crates/x.rs:12:5`) holds `at`.
        let mut start = 0;
        while start < self.chars.len() {
            if !is_path_char(self.chars[start]) {
                start += 1;
                continue;
            }
            let mut end = start;
            while end < self.chars.len() && is_path_char(self.chars[end]) {
                end += 1;
            }
            if start > at {
                return None;
            }
            // Trailing dots of a sentence are not the path's.
            let mut path_end = end;
            while path_end > start && self.chars[path_end - 1] == '.' {
                path_end -= 1;
            }
            let (position, link_end) = position_after(&self.chars, path_end);
            let link_end = link_end.max(path_end);
            if (start..link_end).contains(&at) {
                let path: String = self.chars[start..path_end].iter().collect();
                if !looks_like_path(&path) {
                    return None;
                }
                let file = resolver(&path)?;
                return Some(Link {
                    target: file_url(&file.to_string_lossy(), cfg!(windows)),
                    position,
                    cells: self.span(start..link_end),
                });
            }
            start = end;
        }
        None
    }
}

/// Characters a file path is made of, as programs print them.
fn is_path_char(ch: char) -> bool {
    ch.is_alphanumeric()
        || matches!(
            ch,
            '/' | '.' | '_' | '-' | '~' | '@' | '+' | '\\' | '$' | '#'
        )
}

/// Whether `text` reads as a path rather than a word: it has a folder in it
/// (`src/x`, `./x`, `~/x`, `/x`) or a file name with an extension (`x.rs`).
fn looks_like_path(text: &str) -> bool {
    if text.is_empty() || text.chars().all(|ch| matches!(ch, '.' | '/' | '~')) {
        return false;
    }
    if text.contains('/') {
        return true;
    }
    // `name.ext`: a short alphanumeric extension after a non-empty name.
    match text.rsplit_once('.') {
        Some((name, ext)) => {
            !name.is_empty()
                && !ext.is_empty()
                && ext.len() <= 12
                && ext.chars().all(|ch| ch.is_ascii_alphanumeric())
                && !ext.chars().all(|ch| ch.is_ascii_digit())
        }
        None => false,
    }
}

/// The line and column written right after a path at `from`: `:12`, `:12:5`
/// or `(12,5)`; with where the link ends.
fn position_after(chars: &[char], from: usize) -> (Option<(u32, u32)>, usize) {
    let number = |at: usize| -> Option<(u32, usize)> {
        // `at` is past the end when the text stops right after the line number.
        let digits = chars
            .get(at..)?
            .iter()
            .take_while(|ch| ch.is_ascii_digit())
            .count();
        let text: String = chars[at..at + digits].iter().collect();
        (digits > 0)
            .then(|| text.parse().ok())
            .flatten()
            .map(|n| (n, at + digits))
    };
    match chars.get(from) {
        Some(':') => match number(from + 1) {
            Some((line, after)) => match (chars.get(after), number(after + 1)) {
                (Some(':'), Some((column, end))) => (Some((line, column)), end),
                _ => (Some((line, 1)), after),
            },
            None => (None, from),
        },
        Some('(') => match number(from + 1) {
            Some((line, after)) => match (chars.get(after), number(after + 1)) {
                (Some(','), Some((column, end))) if chars.get(end) == Some(&')') => {
                    (Some((line, column)), end + 1)
                }
                (Some(')'), _) => (Some((line, 1)), after + 1),
                _ => (None, from),
            },
            None => (None, from),
        },
        _ => (None, from),
    }
}

/// The `file://` address of the full path `path`. A Windows path is written with
/// forward slashes, and a drive takes the place of a host's (`file:///C:/p/a.rs`).
fn file_url(path: &str, windows: bool) -> String {
    if !windows {
        return format!("file://{path}");
    }
    let path = path.replace('\\', "/");
    if path.starts_with('/') {
        format!("file://{path}")
    } else {
        format!("file:///{path}")
    }
}

/// How many characters of `chars` (which start with a scheme) belong to the
/// URL: up to a space or a character a URL does not carry, without trailing
/// punctuation, and without a closing bracket it did not open.
fn url_len(chars: &[char]) -> usize {
    let mut end = chars
        .iter()
        .position(|&ch| {
            ch.is_whitespace()
                || ch.is_control()
                || matches!(ch, '<' | '>' | '"' | '`' | '{' | '}' | '|' | '\\' | '^')
                // Box drawing and the like: a table's border after a URL.
                || ('\u{2500}'..='\u{259F}').contains(&ch)
        })
        .unwrap_or(chars.len());
    loop {
        let Some(&last) = chars[..end].last() else {
            return 0;
        };
        let unbalanced = |open: char, close: char| {
            last == close
                && chars[..end].iter().filter(|&&c| c == open).count()
                    < chars[..end].iter().filter(|&&c| c == close).count()
        };
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*')
            || unbalanced('(', ')')
            || unbalanced('[', ']')
        {
            end -= 1;
        } else {
            return end;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{GridSize, Terminal};

    /// The links of a screen of four rows, each found from every cell it covers and from no other.
    fn links(printed: &str, cols: u16, resolver: Option<&PathResolver>) -> Vec<Link> {
        let mut terminal = Terminal::display_only(GridSize::new(cols, 4), 10);
        terminal.feed(printed.as_bytes());
        let snapshot = terminal.sync();
        let cells = (0..4).flat_map(|row| (0..usize::from(cols)).map(move |col| (row, col)));
        let mut links: Vec<Link> = Vec::new();
        for (row, col) in cells.clone() {
            let link = link_at(snapshot, row, col, resolver);
            links.extend(link.filter(|link| !links.contains(link)));
        }
        for (row, col) in cells {
            let there = links.iter().find(|link| link.covers(row, col));
            let link = link_at(snapshot, row, col, resolver);
            assert_eq!(link.as_ref(), there, "{printed:?}: {row}, {col}");
        }
        links
    }

    #[test]
    fn the_address_under_a_cell_and_the_cells_it_covers() {
        /// An address, with the cells it covers in each row.
        type Link<'a> = (&'a str, &'a [(usize, Range<usize>)]);
        #[rustfmt::skip]
        let rows: [(u16, &str, &[Link]); 13] = [
            (60, "- Local: http://localhost:3000 ok\r\n- Network: HTTP://172.20.10.7:3000",
                &[("http://localhost:3000", &[(0, 9..30)]), ("HTTP://172.20.10.7:3000", &[(1, 11..34)])]),
            (60, "at file:///tmp/a.rs", &[("file:///tmp/a.rs", &[(0, 3..19)])]),
            // What stands around it is not the address's, and a bracket it opened is.
            (60, "see https://a.dev/?b=1&c=(2).", &[("https://a.dev/?b=1&c=(2)", &[(0, 4..28)])]),
            (60, "(https://x.dev/docs), <https://y.dev>",
                &[("https://x.dev/docs", &[(0, 1..19)]), ("https://y.dev", &[(0, 23..36)])]),
            (60, "[https://x.dev/a[1]] *https://y.dev*",
                &[("https://x.dev/a[1]", &[(0, 1..19)]), ("https://y.dev", &[(0, 22..35)])]),
            (60, "│https://x.dev│https://y.dev?!│",
                &[("https://x.dev", &[(0, 1..14)]), ("https://y.dev", &[(0, 15..28)])]),
            (60, "xhttps://no.dev http:// ssh://host", &[]),
            // One that wrapped is one link, and one that a line break ends is not.
            (20, "go: https://example.com/long/path ok",
                &[("https://example.com/long/path", &[(0, 4..20), (1, 0..13)])]),
            (20, "https://a.dev/\r\npath", &[("https://a.dev/", &[(0, 0..14)])]),
            // Wide characters take two cells.
            (40, "日本 https://例え.jp/パス 終", &[("https://例え.jp/パス", &[(0, 5..25)])]),
            // OSC 8: the words are a link to an address of their own.
            (40, "\x1b]8;;https://docs.rs/glint\x1b\\the docs\x1b]8;;\x1b\\ and more",
                &[("https://docs.rs/glint", &[(0, 0..8)])]),
            (40, "\x1b]8;;https://a.dev\x1b\\a\x1b]8;;https://b.dev\x1b\\b\x1b]8;;\x1b\\",
                &[("https://a.dev", &[(0, 0..1)]), ("https://b.dev", &[(0, 1..2)])]),
            (40, "\x1b]8;;ssh://host\x1b\\this\x1b]8;;\x1b\\", &[]),
        ];
        for (cols, printed, wanted) in rows {
            let found = links(printed, cols, None);
            let found: Vec<_> = found
                .iter()
                .map(|link| (&*link.target, &*link.cells))
                .collect();
            assert_eq!(found, wanted, "{printed:?}");
        }
    }

    #[test]
    fn a_printed_path_is_a_link_with_its_line() {
        // Every file is there but one.
        let resolver: PathResolver = Rc::new(|path: &str| {
            let path = path.trim_start_matches("./");
            (path != "gone.rs").then(|| PathBuf::from(format!("/p/{path}")))
        });
        type Found<'a> = (&'a str, Option<(u32, u32)>, Range<usize>);
        #[rustfmt::skip]
        let rows: [(&str, &[Found]); 9] = [
            ("  --> crates/app/src/main.rs:12:5", &[("crates/app/src/main.rs", Some((12, 5)), 6..33)]),
            ("src/a.ts(10,3): error TS2304", &[("src/a.ts", Some((10, 3)), 0..14)]),
            ("a.ts(10): a.ts(b) a.ts(1,b", &[("a.ts", Some((10, 1)), 0..8), ("a.ts", None, 10..14), ("a.ts", None, 18..22)]),
            ("a.rs:3 b.rs: c.rs:4:x", &[("a.rs", Some((3, 1)), 0..6), ("b.rs", None, 7..11), ("c.rs", Some((4, 1)), 13..19)]),
            ("see ./README.md. Also gone.rs:3", &[("README.md", None, 4..15)]),
            // The number stands in the last column.
            ("padding, words and padding, src/main.rs:1", &[("src/main.rs", Some((1, 1)), 28..41)]),
            ("./a ~/x.py $D/b Cargo.toml a.min.js",
                &[("a", None, 0..3), ("~/x.py", None, 4..10), ("$D/b", None, 11..15), ("Cargo.toml", None, 16..26), ("a.min.js", None, 27..35)]),
            ("error[E0308] v1.2.3 1.5 ... / ~ .rs", &[]),
            ("https://a.dev/b.rs", &[("https://a.dev/b.rs", None, 0..18)]),
        ];
        for (printed, wanted) in rows {
            let found = links(printed, 41, Some(&resolver));
            let found: Vec<_> = found
                .iter()
                .map(|link| {
                    let path = link.target.trim_start_matches("file:///p/");
                    (path, link.position, link.cells[0].1.clone())
                })
                .collect();
            assert_eq!(found, wanted, "{printed}");
        }
        // Without a resolver no path is a link.
        assert_eq!(links("src/main.rs:1", 41, None), []);
    }

    #[test]
    fn a_files_address_and_its_path_on_each_system() {
        for (path, windows, address) in [
            ("/p/src/a.rs", false, "/p/src/a.rs"),
            (r"C:\p\src\a.rs", true, "/C:/p/src/a.rs"),
            // A rooted path without a drive keeps its root as the address's.
            (r"\p\a.rs", true, "/p/a.rs"),
        ] {
            assert_eq!(file_url(path, windows), format!("file://{address}"));
            assert_eq!(native_path(address, windows), path);
        }
        for (address, path) in [
            ("file:///tmp/a%20b%25.rs", Some("/tmp/a b%.rs")),
            ("file:///tmp/%D0%B6%zz%", Some("/tmp/ж%zz%")),
            ("FILE://localhost/etc/hosts", Some("/etc/hosts")),
            // Another machine's file, and no file.
            ("file://server/share/x", None),
            ("https://example.com/x", None),
        ] {
            let path = path.map(|path| PathBuf::from(native_path(path, cfg!(windows))));
            assert_eq!(file_path(address), path, "{address}");
        }
    }

    #[test]
    fn only_web_and_file_targets_open() {
        for (target, opens) in [
            ("https://a.dev", true),
            ("HTTP://a", true),
            ("file:///tmp/a", true),
            ("javascript:alert(1)", false),
            ("ssh://h", false),
            ("https://", false),
        ] {
            assert_eq!(is_openable(target), opens, "{target}");
        }
    }
}
