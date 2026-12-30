//! Streaming project-wide text search (literal or regex, case, whole word, include/exclude
//! globs) with cancellation.
//!
//! Files are walked in parallel with `ignore` (respecting `.gitignore` and excludes) and
//! searched with `regex` over whole file contents, so multi-line patterns work. Results are
//! streamed per file over a `crossbeam-channel`; the order of files is not deterministic.
//!
//! ```no_run
//! use glint_project::{ProjectOptions, SearchEvent, SearchQuery, search};
//! let handle = search("/path/to/project", &ProjectOptions::default(), SearchQuery::new("TODO"))
//!     .expect("valid query");
//! for event in handle.events() {
//!     match event {
//!         SearchEvent::File(file) => println!("{}: {} lines", file.path.display(), file.lines.len()),
//!         SearchEvent::Finished(summary) => println!("{} matches", summary.matches),
//!     }
//! }
//! ```

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use ignore::WalkState;
use regex::bytes::{Regex, RegexBuilder};

use crate::error::{Error, Result};
use crate::options::ProjectOptions;

/// Lines longer than this are shown as a window around the first match.
const MAX_LINE_PREVIEW: usize = 400;
/// Context kept before the first match when a long line is cut.
const PREVIEW_CONTEXT: usize = 60;
/// Bytes inspected for a NUL to detect binary files.
const BINARY_SNIFF: usize = 8 * 1024;

/// What to search for and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchQuery {
    /// The text or regular expression.
    pub pattern: String,
    /// Treat [`pattern`](Self::pattern) as a regular expression (Rust `regex` syntax).
    pub regex: bool,
    /// Match case exactly.
    pub case_sensitive: bool,
    /// Only match whole words.
    pub whole_word: bool,
    /// Glob whitelist ("files to include"); empty = everything. `src` also matches `src/**`.
    pub include: Vec<String>,
    /// Globs to skip in addition to the project excludes ("files to exclude").
    pub exclude: Vec<String>,
    /// Stop after this many matches (the summary reports `truncated`).
    pub max_matches: usize,
    /// Skip files larger than this many bytes.
    pub max_file_size: u64,
    /// Unsaved buffer contents keyed by path (root-relative, or absolute inside the root);
    /// searched instead of the disk file. Buffers of files that do not exist on disk yet
    /// (new, unsaved files) are searched too when they pass the include/exclude globs.
    pub buffers: HashMap<PathBuf, Arc<str>>,
}

impl SearchQuery {
    /// A literal, case-insensitive query with default limits.
    pub fn new(pattern: impl Into<String>) -> Self {
        Self {
            pattern: pattern.into(),
            regex: false,
            case_sensitive: false,
            whole_word: false,
            include: Vec::new(),
            exclude: Vec::new(),
            max_matches: 20_000,
            max_file_size: 16 * 1024 * 1024,
            buffers: HashMap::new(),
        }
    }

    /// Compiles the query into the regex used for matching.
    pub fn compile(&self) -> Result<Regex> {
        if self.pattern.is_empty() {
            return Err(Error::EmptyPattern);
        }
        let core = if self.regex {
            format!("(?:{})", self.pattern)
        } else {
            regex::escape(&self.pattern)
        };
        let pattern = if self.whole_word {
            let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
            // For literals only add a boundary where the pattern itself starts/ends with a word
            // character (so `foo(` still matches as a whole word); regexes get both.
            let (start, end) = if self.regex {
                (true, true)
            } else {
                (
                    word(self.pattern.chars().next()),
                    word(self.pattern.chars().next_back()),
                )
            };
            format!(
                "{}{core}{}",
                if start { r"\b" } else { "" },
                if end { r"\b" } else { "" }
            )
        } else {
            core
        };
        RegexBuilder::new(&pattern)
            .case_insensitive(!self.case_sensitive)
            .multi_line(true)
            // `$`/`^` (and `.`) treat `\r\n` as a line end, so CRLF files behave like LF ones.
            .crlf(true)
            .size_limit(64 * 1024 * 1024)
            .build()
            .map_err(|err| Error::InvalidPattern {
                pattern: self.pattern.clone(),
                message: err.to_string(),
            })
    }
}

/// One line with at least one match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineMatch {
    /// 0-based line number.
    pub line: u32,
    /// The line text without its terminator (a window of it for very long lines).
    pub text: String,
    /// Byte offset of [`text`](Self::text) within the full line (non-zero when cut).
    pub text_start: usize,
    /// Matched byte ranges within [`text`](Self::text) (add `text_start` for line columns).
    pub ranges: Vec<Range<usize>>,
}

/// All matches in one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMatches {
    /// Root-relative path.
    pub path: PathBuf,
    /// Matching lines in order.
    pub lines: Vec<LineMatch>,
}

/// Totals reported when a search ends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchSummary {
    /// Files read and searched.
    pub files_searched: usize,
    /// Files with at least one match.
    pub files_matched: usize,
    /// Matched ranges reported.
    pub matches: usize,
    /// Stopped at [`SearchQuery::max_matches`].
    pub truncated: bool,
    /// Stopped by [`SearchHandle::cancel`].
    pub cancelled: bool,
    /// Wall time.
    pub elapsed: Duration,
}

/// Streamed search output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchEvent {
    /// Matches of one file.
    File(FileMatches),
    /// The search ended (always the last event).
    Finished(SearchSummary),
}

/// A running search. Dropping the handle cancels it.
#[derive(Debug)]
pub struct SearchHandle {
    events: Receiver<SearchEvent>,
    cancel: Arc<AtomicBool>,
}

impl SearchHandle {
    /// The event stream (ends after [`SearchEvent::Finished`]).
    pub fn events(&self) -> &Receiver<SearchEvent> {
        &self.events
    }

    /// Asks the search to stop; a `Finished` event with `cancelled = true` follows.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    /// A flag that cancels this search when set (share it with other threads).
    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }
}

impl Drop for SearchHandle {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

/// Starts a search on a background thread. Invalid patterns/globs fail immediately.
pub fn search(
    root: impl Into<PathBuf>,
    options: &ProjectOptions,
    query: SearchQuery,
) -> Result<SearchHandle> {
    let root = root.into();
    let regex = query.compile()?;
    let walker = options.walk_builder(&root, &root, &query.include, &query.exclude)?;
    let globs = options.overrides(&root, &query.include, &query.exclude)?;
    let (tx, rx) = crossbeam_channel::unbounded();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancel);
    std::thread::Builder::new()
        .name("glint-search".into())
        .spawn(move || {
            let summary = run_search(&root, walker, &globs, &regex, &query, &flag, &tx);
            tx.send(SearchEvent::Finished(summary)).ok();
        })
        .map_err(|e| Error::io("glint-search thread", e))?;
    Ok(SearchHandle { events: rx, cancel })
}

struct Counters {
    files_searched: AtomicUsize,
    files_matched: AtomicUsize,
    matches: AtomicUsize,
    truncated: AtomicBool,
}

/// Unsaved buffers keyed by root-relative path.
fn normalize_buffers(
    root: &Path,
    buffers: &HashMap<PathBuf, Arc<str>>,
) -> HashMap<PathBuf, Arc<str>> {
    buffers
        .iter()
        .filter_map(|(path, text)| {
            let rel = if path.is_absolute() {
                path.strip_prefix(root).ok()?
            } else {
                path.as_path()
            };
            Some((rel.to_path_buf(), Arc::clone(text)))
        })
        .collect()
}

/// Reserves budget for `found` under [`SearchQuery::max_matches`] and sends it. Returns
/// false when the search must stop (limit reached or receiver gone).
fn report(
    rel: &Path,
    mut lines: Vec<LineMatch>,
    query: &SearchQuery,
    counters: &Counters,
    tx: &Sender<SearchEvent>,
) -> bool {
    let count: usize = lines.iter().map(|l| l.ranges.len()).sum();
    let before = counters.matches.fetch_add(count, Ordering::SeqCst);
    if before >= query.max_matches {
        counters.truncated.store(true, Ordering::SeqCst);
        counters.matches.fetch_sub(count, Ordering::SeqCst);
        return false;
    }
    if before + count > query.max_matches {
        // Keep exactly `max_matches` in total.
        let mut budget = query.max_matches - before;
        lines.retain_mut(|line| {
            if budget == 0 {
                return false;
            }
            line.ranges.truncate(budget);
            budget -= line.ranges.len();
            true
        });
        let kept: usize = lines.iter().map(|l| l.ranges.len()).sum();
        counters.matches.fetch_sub(count - kept, Ordering::SeqCst);
        counters.truncated.store(true, Ordering::SeqCst);
    }
    counters.files_matched.fetch_add(1, Ordering::Relaxed);
    let file = FileMatches {
        path: rel.to_path_buf(),
        lines,
    };
    tx.send(SearchEvent::File(file)).is_ok()
}

fn run_search(
    root: &Path,
    walker: ignore::WalkBuilder,
    globs: &ignore::overrides::Override,
    regex: &Regex,
    query: &SearchQuery,
    cancel: &AtomicBool,
    tx: &Sender<SearchEvent>,
) -> SearchSummary {
    let start = Instant::now();
    let counters = Counters {
        files_searched: AtomicUsize::new(0),
        files_matched: AtomicUsize::new(0),
        matches: AtomicUsize::new(0),
        truncated: AtomicBool::new(false),
    };
    let buffers = normalize_buffers(root, &query.buffers);
    let stop = || cancel.load(Ordering::Relaxed) || counters.truncated.load(Ordering::Relaxed);
    walker.build_parallel().run(|| {
        let counters = &counters;
        let stop = &stop;
        let buffers = &buffers;
        Box::new(move |entry| {
            if stop() {
                return WalkState::Quit;
            }
            let Ok(entry) = entry else {
                return WalkState::Continue;
            };
            if !entry
                .file_type()
                .is_some_and(|t| t.is_file() || t.is_symlink())
            {
                return WalkState::Continue;
            }
            let Ok(rel) = entry.path().strip_prefix(root) else {
                return WalkState::Continue;
            };
            let found = match buffers.get(rel) {
                Some(text) => search_bytes(text.as_bytes(), regex, cancel),
                None => match read_searchable(entry.path(), query.max_file_size) {
                    Some(bytes) => search_bytes(&bytes, regex, cancel),
                    None => return WalkState::Continue,
                },
            };
            counters.files_searched.fetch_add(1, Ordering::Relaxed);
            if found.is_empty() {
                return WalkState::Continue;
            }
            if report(rel, found, query, counters, tx) {
                WalkState::Continue
            } else {
                WalkState::Quit
            }
        })
    });
    // New files that only exist as unsaved buffers.
    let mut unsaved: Vec<_> = buffers
        .iter()
        .filter(|(rel, _)| {
            !rel.as_os_str().is_empty()
                && rel.components().all(|c| {
                    matches!(c, std::path::Component::Normal(name)
                        if !crate::options::is_always_hidden(name))
                })
                && root.join(rel).symlink_metadata().is_err()
                && !excluded_by_globs(globs, root, rel)
        })
        .collect();
    unsaved.sort_by(|a, b| a.0.cmp(b.0));
    for (rel, text) in unsaved {
        if stop() {
            break;
        }
        let found = search_bytes(text.as_bytes(), regex, cancel);
        counters.files_searched.fetch_add(1, Ordering::Relaxed);
        if !found.is_empty() && !report(rel, found, query, &counters, tx) {
            break;
        }
    }
    SearchSummary {
        files_searched: counters.files_searched.load(Ordering::SeqCst),
        files_matched: counters.files_matched.load(Ordering::SeqCst),
        matches: counters.matches.load(Ordering::SeqCst),
        truncated: counters.truncated.load(Ordering::SeqCst),
        cancelled: cancel.load(Ordering::SeqCst),
        elapsed: start.elapsed(),
    }
}

/// True when `rel` or one of its parent directories is excluded by the include/exclude globs
/// (the walker would never have reached it).
fn excluded_by_globs(globs: &ignore::overrides::Override, root: &Path, rel: &Path) -> bool {
    let mut path = root.to_path_buf();
    let count = rel.components().count();
    rel.components().enumerate().any(|(i, component)| {
        path.push(component);
        globs.matched(&path, i + 1 < count).is_ignore()
    })
}

/// Reads a file unless it is too large or binary (NUL in the first 8 KiB).
fn read_searchable(path: &Path, max_size: u64) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > max_size {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let sniff = &bytes[..bytes.len().min(BINARY_SNIFF)];
    if sniff.contains(&0) {
        return None;
    }
    Some(bytes)
}

/// Finds all matches in `bytes`, grouped by line. Linear in the input size even for huge
/// single-line files.
fn search_bytes(bytes: &[u8], regex: &Regex, cancel: &AtomicBool) -> Vec<LineMatch> {
    let mut lines: Vec<LineMatch> = Vec::new();
    let mut line_number = 0u32;
    // Newlines before `counted` are included in `line_number`.
    let mut counted = 0usize;
    // Start of the region where the next line start is searched (always a line start).
    let mut search_from = 0usize;
    // The line being collected: (start, end, ranges relative to start).
    let mut current: Option<(usize, usize, Vec<Range<usize>>)> = None;
    for (i, m) in regex.find_iter(bytes).enumerate() {
        if i % 1024 == 1023 && cancel.load(Ordering::Relaxed) {
            break;
        }
        if m.start() == m.end() {
            continue;
        }
        if let Some((start, end, ranges)) = current.as_mut() {
            if m.start() <= *end {
                let (s, e) = (m.start() - *start, m.end().min(*end) - *start);
                if e > s {
                    ranges.push(s..e);
                }
                continue;
            }
            search_from = *end + 1;
        }
        if let Some((start, end, ranges)) = current.take() {
            lines.push(make_line(bytes, line_number, start, end, ranges));
        }
        let line_start = bytes[search_from..m.start()]
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(search_from, |p| search_from + p + 1);
        line_number = line_number.saturating_add(count_newlines(&bytes[counted..line_start]));
        counted = line_start;
        let line_end = bytes[m.start()..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(bytes.len(), |p| m.start() + p);
        let (s, e) = (m.start() - line_start, m.end().min(line_end) - line_start);
        let mut ranges = Vec::new();
        if e > s {
            ranges.push(s..e);
        }
        current = Some((line_start, line_end, ranges));
    }
    if let Some((start, end, ranges)) = current {
        lines.push(make_line(bytes, line_number, start, end, ranges));
    }
    lines.retain(|l| !l.ranges.is_empty());
    lines
}

fn count_newlines(bytes: &[u8]) -> u32 {
    u32::try_from(bytes.iter().filter(|&&b| b == b'\n').count()).unwrap_or(u32::MAX)
}

/// Builds the display line: strips `\r`, cuts very long lines around the first match, and
/// converts byte ranges when the line is not valid UTF-8.
fn make_line(
    bytes: &[u8],
    line: u32,
    start: usize,
    end: usize,
    ranges: Vec<Range<usize>>,
) -> LineMatch {
    let mut raw = &bytes[start..end];
    if raw.last() == Some(&b'\r') {
        raw = &raw[..raw.len() - 1];
    }
    let mut ranges: Vec<Range<usize>> = ranges
        .into_iter()
        .map(|r| r.start.min(raw.len())..r.end.min(raw.len()))
        .filter(|r| r.start < r.end)
        .collect();
    let mut text_start = 0;
    if raw.len() > MAX_LINE_PREVIEW {
        let first = ranges.first().map_or(0, |r| r.start);
        let mut from = first.saturating_sub(PREVIEW_CONTEXT);
        let mut to = (from + MAX_LINE_PREVIEW).min(raw.len());
        // Snap to UTF-8 boundaries (continuation bytes are 0b10xx_xxxx).
        while from > 0 && (raw[from] & 0xC0) == 0x80 {
            from -= 1;
        }
        while to < raw.len() && (raw[to] & 0xC0) == 0x80 {
            to += 1;
        }
        raw = &raw[from..to];
        text_start = from;
        ranges = ranges
            .into_iter()
            .filter(|r| r.start >= from && r.start < to)
            .map(|r| r.start - from..r.end.min(to) - from)
            .collect();
    }
    let (text, ranges) = match std::str::from_utf8(raw) {
        Ok(text) => (text.to_owned(), ranges),
        Err(_) => {
            // Map byte offsets into the lossy string.
            let lossy_len = |end: usize| String::from_utf8_lossy(&raw[..end]).len();
            let ranges = ranges
                .into_iter()
                .map(|r| lossy_len(r.start)..lossy_len(r.end))
                .collect();
            (String::from_utf8_lossy(raw).into_owned(), ranges)
        }
    };
    // Byte-level regexes (`(?-u:\xA9)`) can match inside a character: widen such ranges to
    // whole characters so slicing `text` with them never panics.
    let ranges = ranges
        .into_iter()
        .map(|r| floor_char_boundary(&text, r.start)..ceil_char_boundary(&text, r.end))
        .filter(|r| r.start < r.end)
        .collect();
    LineMatch {
        line,
        text,
        text_start,
        ranges,
    }
}

fn floor_char_boundary(text: &str, mut i: usize) -> usize {
    i = i.min(text.len());
    while !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn ceil_char_boundary(text: &str, mut i: usize) -> usize {
    i = i.min(text.len());
    while !text.is_char_boundary(i) {
        i += 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn fixture() -> TempDir {
        let tmp = TempDir::new("search");
        tmp.write(".gitignore", "target/\n");
        tmp.write(
            "src/main.rs",
            "fn main() {\n    let foo = 1; // TODO: foo\n    foobar(foo);\n}\n",
        );
        tmp.write("src/lib.rs", "pub fn Foo() {}\r\npub fn other() {}\r\n");
        tmp.write("docs/readme.md", "Nothing to see. foo\n");
        tmp.write("target/out.rs", "foo foo foo\n");
        tmp.write("bin.dat", "foo\0binary");
        tmp
    }

    fn run(tmp: &TempDir, query: SearchQuery) -> (Vec<FileMatches>, SearchSummary) {
        let handle = search(tmp.path(), &ProjectOptions::default(), query).expect("valid");
        let mut files = Vec::new();
        let mut summary = SearchSummary::default();
        for event in handle.events() {
            match event {
                SearchEvent::File(file) => files.push(file),
                SearchEvent::Finished(end) => summary = end,
            }
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let has_match = |file: &FileMatches| !file.lines.is_empty();
        assert!(files.iter().all(has_match), "{files:?}");
        (files, summary)
    }

    /// The lines a query finds in a text: the number of each and its text, with the matches in brackets.
    fn found(query: SearchQuery, text: &[u8]) -> Vec<(u32, String)> {
        let tmp = TempDir::new("search-text");
        std::fs::write(tmp.path().join("text.txt"), text).expect("write");
        let marked = |line: &LineMatch| {
            let mut marked = line.text.clone();
            for range in line.ranges.iter().rev() {
                marked.insert(range.end, ']');
                marked.insert(range.start, '[');
            }
            (line.line, marked)
        };
        let (files, _) = run(&tmp, query);
        files.iter().flat_map(|f| &f.lines).map(marked).collect()
    }

    #[test]
    fn literal_case_insensitive_by_default() {
        let tmp = fixture();
        let (files, summary) = run(&tmp, SearchQuery::new("foo"));
        // Compared as paths: Windows reports `docs\readme.md`.
        let paths: Vec<&Path> = files.iter().map(|f| f.path.as_path()).collect();
        let expected = ["docs/readme.md", "src/lib.rs", "src/main.rs"].map(Path::new);
        assert_eq!(paths, expected);
        let main = &files[2];
        assert_eq!(main.lines.len(), 2);
        assert_eq!(main.lines[0].line, 1);
        assert_eq!(main.lines[0].text, "    let foo = 1; // TODO: foo");
        assert_eq!(main.lines[0].ranges, vec![8..11, 26..29]);
        assert_eq!(main.lines[1].line, 2);
        assert_eq!(main.lines[1].ranges, vec![4..7, 11..14]);
        let lib = &files[1];
        assert_eq!(lib.lines[0].text, "pub fn Foo() {}", "CR stripped");
        assert_eq!(summary.files_matched, 3);
        assert_eq!(summary.matches, 6);
        assert!(!summary.truncated && !summary.cancelled);
        // The three with matches and `.gitignore`.
        assert_eq!(summary.files_searched, 4);
    }

    /// `c` minds the case, `w` finds whole words, `r` reads the pattern as a regular expression.
    #[test]
    fn a_query_matches_by_case_word_and_regex() {
        type Lines = &'static [(u32, &'static str)];
        let cases: &[(&str, &str, &str, Lines)] = &[
            (
                "foo",
                "",
                "Foo\nbar\nfoobar(foo)\n",
                &[(0, "[Foo]"), (2, "[foo]bar([foo])")],
            ),
            ("Foo", "c", "foo\nFoo\n", &[(1, "[Foo]")]),
            ("foo", "w", "foobar(foo)\n", &[(0, "foobar([foo])")]),
            // An edge that is no letter needs no end of a word.
            ("foobar(", "w", "foobar(foo)\n", &[(0, "[foobar(]foo)")]),
            ("fn \\w+", "r", "fn main() {}\n", &[(0, "[fn main]() {}")]),
            ("fo+", "rw", "food foo\n", &[(0, "food [foo]")]),
            // Shown where it starts.
            (
                "\\{\\n\\s+let",
                "r",
                "a\nfn b() {\n  let c;\n",
                &[(1, "fn b() [{]")],
            ),
            // The end of a line is before CRLF as before LF, and no CR is shown.
            (
                "foo$",
                "r",
                "foo\r\nbar foo\r\nfoo bar\r\n",
                &[(0, "[foo]"), (1, "bar [foo]")],
            ),
            (
                "foo$",
                "r",
                "foo\nbar foo\nfoo bar\n",
                &[(0, "[foo]"), (1, "bar [foo]")],
            ),
            ("^foo.*$", "r", "foo bar\r\n", &[(0, "[foo bar]")]),
            // Nothing at all is no match.
            ("^", "r", "a\nb\n", &[]),
            ("$", "r", "a\nb\n", &[]),
            ("x*", "r", "ab\n", &[]),
            ("x*", "r", "axxb\n", &[(0, "a[xx]b")]),
            // Letters of other alphabets have cases and make words too. The last line has no end.
            (
                "über",
                "",
                "ÜBER über Über\n",
                &[(0, "[ÜBER] [über] [Über]")],
            ),
            ("über", "w", "überall über\n", &[(0, "überall [über]")]),
            ("straße", "", "first\nlast Straße", &[(1, "last [Straße]")]),
        ];
        for (pattern, how, text, expected) in cases {
            let query = SearchQuery {
                case_sensitive: how.contains('c'),
                whole_word: how.contains('w'),
                regex: how.contains('r'),
                ..SearchQuery::new(*pattern)
            };
            let found = found(query, text.as_bytes());
            let found: Vec<_> = found.iter().map(|(n, line)| (*n, line.as_str())).collect();
            assert_eq!(found, *expected, "{pattern} ({how}) in {text:?}");
        }
    }

    /// A long line is cut to 400 bytes, 60 of them before the first match, and never inside a character.
    #[test]
    fn a_shown_line_is_cut_and_its_ranges_fit() {
        let (x, y, wide) = ("x".repeat(5000), "y".repeat(5000), "文".repeat(5000));
        let one = |line: String| vec![(0, line)];
        for (what, pattern, text, expected) in [
            (
                "long",
                "needle",
                format!("{x}needle{y}\n").into_bytes(),
                one(format!("{}[needle]{}", &x[..60], &y[..334])),
            ),
            (
                "long, of characters of three bytes",
                "needle",
                format!("{wide} needle{wide}\n").into_bytes(),
                one(format!("{} [needle]{}", "文".repeat(20), "文".repeat(112))),
            ),
            (
                "many matches, the last cut in two",
                "hit",
                format!("{}\nsecond hit\n", "hit    ".repeat(2000)).into_bytes(),
                vec![
                    (0, format!("{}[h]", "[hit]    ".repeat(57))),
                    (1, "second [hit]".to_owned()),
                ],
            ),
            (
                "not UTF-8",
                "needle",
                b"caf\xe9 needle\n".to_vec(),
                one("caf\u{fffd} [needle]".to_owned()),
            ),
            // A pattern of bytes marks the whole character it is in.
            (
                "the last byte of a character",
                r"(?-u:\xA9)",
                "é ü 文\n".into(),
                one("[é] ü 文".to_owned()),
            ),
            (
                "a byte inside a character",
                r"(?-u:\x96)",
                "é ü 文\n".into(),
                one("é ü [文]".to_owned()),
            ),
        ] {
            let query = SearchQuery {
                regex: true,
                ..SearchQuery::new(pattern)
            };
            assert_eq!(found(query, &text), expected, "{what}");
        }
        let tmp = TempDir::new("search-long");
        tmp.write("long.txt", &format!("{x}needle{y}\n"));
        let (files, _) = run(&tmp, SearchQuery::new("needle"));
        assert_eq!(files[0].lines[0].text_start, 4940);
    }

    /// The globs, what is found on disk, and what is found with files changed and made in the editor and not
    /// saved: `lib.rs` lost its match, the new ones have one. Agents' worktrees, `.git` and what is outside
    /// the project are never searched.
    #[test]
    fn globs_and_unsaved_text_decide_what_is_searched() {
        let tmp = fixture();
        for file in [".glint/notes.md", ".glint/worktrees/fix-it/src/main.rs"] {
            tmp.write(file, "foo\n");
        }
        let unsaved = [
            ("src/lib.rs", "nothing"),
            ("src/new.rs", "foo"),
            ("docs/new.md", "foo"),
            (".glint/worktrees/fix-it/src/new.rs", "foo"),
            (".git/COMMIT_EDITMSG", "foo"),
            ("../outside.rs", "foo"),
            ("/elsewhere/x.rs", "foo"),
        ];
        let globs = |globs: &str| globs.split_whitespace().map(str::to_owned).collect();
        for (include, exclude, on_disk, with_unsaved) in [
            (
                "",
                "",
                ".glint/notes.md docs/readme.md src/lib.rs src/main.rs",
                ".glint/notes.md docs/new.md docs/readme.md src/main.rs src/new.rs",
            ),
            (
                "src",
                "",
                "src/lib.rs src/main.rs",
                "src/main.rs src/new.rs",
            ),
            (
                "*.md",
                "",
                ".glint/notes.md docs/readme.md",
                ".glint/notes.md docs/new.md docs/readme.md",
            ),
            (
                "",
                "docs lib.rs",
                ".glint/notes.md src/main.rs",
                ".glint/notes.md src/main.rs src/new.rs",
            ),
            ("src/**", "main.*", "src/lib.rs", "src/new.rs"),
        ] {
            let mut query = SearchQuery {
                include: globs(include),
                exclude: globs(exclude),
                ..SearchQuery::new("foo")
            };
            for expected in [on_disk, with_unsaved] {
                let (files, _) = run(&tmp, query.clone());
                let paths: Vec<&Path> = files.iter().map(|f| f.path.as_path()).collect();
                let expected: Vec<&Path> = expected.split(' ').map(Path::new).collect();
                assert_eq!(paths, expected, "in {include:?}, not in {exclude:?}");
                // A key is a full path or one below the root.
                query.buffers = unsaved
                    .iter()
                    .enumerate()
                    .map(|(n, (path, text))| {
                        let full = tmp.path().join(path);
                        let path = if n % 2 == 0 { full } else { path.into() };
                        (path, Arc::from(*text))
                    })
                    .collect();
            }
        }
    }

    #[test]
    fn limits_and_errors() {
        let tmp = fixture();
        for limit in [2, 0] {
            let mut query = SearchQuery::new("foo");
            query.max_matches = limit;
            let (files, summary) = run(&tmp, query);
            assert!(summary.truncated);
            assert_eq!(summary.matches, limit);
            let lines = files.iter().flat_map(|file| &file.lines);
            let shown: usize = lines.map(|line| line.ranges.len()).sum();
            assert_eq!(shown, limit);
        }
        let refused = |query| search(tmp.path(), &ProjectOptions::default(), query).unwrap_err();
        let empty = refused(SearchQuery::new(""));
        assert!(matches!(empty, Error::EmptyPattern), "{empty}");
        let mut bad = SearchQuery::new("(unclosed");
        bad.regex = true;
        let mut bad_glob = SearchQuery::new("x");
        bad_glob.include = vec!["a[".into()];
        for (query, pattern) in [(bad, "(unclosed"), (bad_glob, "a[")] {
            let error = refused(query);
            assert!(
                matches!(&error, Error::InvalidPattern { pattern: named, .. } if named == pattern),
                "{error}"
            );
        }
        // A plain pattern is no regular expression.
        let (files, _) = run(&tmp, SearchQuery::new("foobar(foo)"));
        assert_eq!(files.len(), 1);
    }

    #[test]
    fn a_cancelled_search_stops_and_says_so() {
        let tmp = fixture();
        let options = ProjectOptions::default();
        let mut query = SearchQuery::new("foo");
        query.buffers.insert("new.rs".into(), Arc::from("foo"));
        let walker = options
            .walk_builder(tmp.path(), tmp.path(), &[], &[])
            .expect("walker");
        let globs = options.overrides(tmp.path(), &[], &[]).expect("globs");
        let regex = query.compile().expect("regex");
        let (tx, found) = crossbeam_channel::unbounded();
        // Before it starts, so that nothing depends on how fast it is.
        let cancel = AtomicBool::new(true);
        let summary = run_search(tmp.path(), walker, &globs, &regex, &query, &cancel, &tx);
        assert!(summary.cancelled);
        assert_eq!(summary.files_searched, 0);
        assert!(found.is_empty());
    }
}
