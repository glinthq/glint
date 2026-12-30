//! Fuzzy path matching on top of `nucleo-matcher` with file-name aware ranking.
//!
//! Query syntax (fzf style, whitespace separates atoms, all must match):
//! `edtrs` fuzzy, `'exact` substring, `^crates` prefix, `.rs$` suffix, `!test` exclude.
//! Smart case: a query with an uppercase letter is case-sensitive.
//!
//! Ranking: every atom is scored against the whole relative path; atoms without `/` are also
//! scored against the file name and a file-name match adds its score on top, so `edtrs` prefers
//! `.../editor.rs` over a path where the letters are spread across directories. A file whose
//! stem equals the query gets an extra bonus. Ties go to shorter paths, then alphabetical
//! order. An optional [`ScoreBoost`] (e.g. [`RecentFiles`]) is added to the score.

use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, VecDeque};
use std::ops::Range;
use std::sync::Arc;

use nucleo_matcher::pattern::{Atom, AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

/// Bonus for a file whose stem (name up to the first `.`) equals a single-atom query.
const EXACT_STEM_BONUS: u32 = 64;
/// A file-name match whose directory also matches the atom gets `dir_score / this` extra.
const DIR_MATCH_DIVISOR: u32 = 4;
/// Below this many candidates matching runs on the calling thread.
const PARALLEL_THRESHOLD: usize = 8 * 1024;

/// One fuzzy finder result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FuzzyMatch {
    /// Root-relative path with `/` separators.
    pub path: Arc<str>,
    /// Higher is better (includes any boost).
    pub score: u32,
    /// Sorted, unique **char** indices into [`path`](Self::path) of matched characters.
    pub indices: Vec<u32>,
}

impl FuzzyMatch {
    /// Matched characters as merged **byte** ranges into [`path`](Self::path) — ready for
    /// highlighting with styled text runs.
    pub fn highlight_ranges(&self) -> Vec<Range<usize>> {
        char_indices_to_byte_ranges(&self.path, &self.indices)
    }
}

/// Converts sorted char indices into merged byte ranges of `text`.
pub fn char_indices_to_byte_ranges(text: &str, indices: &[u32]) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut wanted = indices.iter().copied().peekable();
    for (char_index, (byte, ch)) in text.char_indices().enumerate() {
        let Some(&next) = wanted.peek() else { break };
        if next as usize != char_index {
            continue;
        }
        wanted.next();
        let end = byte + ch.len_utf8();
        match ranges.last_mut() {
            Some(last) if last.end == byte => last.end = end,
            _ => ranges.push(byte..end),
        }
    }
    ranges
}

/// Adds a score bonus per path — the "recency boost hook".
pub trait ScoreBoost: Sync {
    /// Bonus for `path` (root-relative, `/` separators). 0 = neutral.
    fn boost(&self, path: &str) -> u32;
}

impl<F: Fn(&str) -> u32 + Sync> ScoreBoost for F {
    fn boost(&self, path: &str) -> u32 {
        self(path)
    }
}

/// No boost.
pub(crate) struct NoBoost;

impl ScoreBoost for NoBoost {
    fn boost(&self, _: &str) -> u32 {
        0
    }
}

/// Most-recently-used paths; boosts recent files in the finder (more recent = larger boost).
#[derive(Clone, Debug)]
pub struct RecentFiles {
    paths: VecDeque<Arc<str>>,
    capacity: usize,
    weight: u32,
}

impl Default for RecentFiles {
    fn default() -> Self {
        Self::new(50, 4)
    }
}

impl RecentFiles {
    /// Keeps up to `capacity` paths; the most recent gets `capacity * weight` bonus points,
    /// the oldest `weight`.
    pub fn new(capacity: usize, weight: u32) -> Self {
        Self {
            paths: VecDeque::with_capacity(capacity),
            capacity: capacity.max(1),
            weight,
        }
    }

    /// Records that `path` was opened (moves it to the front).
    pub fn touch(&mut self, path: &str) {
        if let Some(pos) = self.paths.iter().position(|p| &**p == path) {
            self.paths.remove(pos);
        }
        self.paths.push_front(Arc::from(path));
        self.paths.truncate(self.capacity);
    }
}

impl ScoreBoost for RecentFiles {
    fn boost(&self, path: &str) -> u32 {
        self.paths
            .iter()
            .position(|p| &**p == path)
            .map_or(0, |rank| {
                u32::try_from(self.capacity - rank)
                    .unwrap_or(u32::MAX)
                    .saturating_mul(self.weight)
            })
    }
}

/// A path prepared for matching (char-segmented once, reused for every query).
#[derive(Clone, Debug)]
pub(crate) struct PathEntry {
    pub(crate) path: Arc<str>,
    /// `Some` when the path is not pure ASCII.
    chars: Option<Box<[char]>>,
    /// Char index where the file name starts.
    name_start: u32,
    /// Byte index where the file name starts.
    name_byte: u32,
    /// Lowercased file stem for the exact-stem bonus.
    stem_len: u32,
}

impl PathEntry {
    pub(crate) fn new(path: Arc<str>) -> Self {
        let name_byte = path.rfind('/').map_or(0, |slash| slash + 1);
        let (chars, name_start) = if path.is_ascii() {
            (None, name_byte)
        } else {
            let chars: Box<[char]> = path.chars().collect();
            let name_start = path[..name_byte].chars().count();
            (Some(chars), name_start)
        };
        let name = &path[name_byte..];
        let stem_len = match name.find('.') {
            Some(0) | None => name.len(),
            Some(dot) => dot,
        };
        Self {
            chars,
            name_start: u32::try_from(name_start).unwrap_or(u32::MAX),
            name_byte: u32::try_from(name_byte).unwrap_or(u32::MAX),
            stem_len: u32::try_from(stem_len).unwrap_or(u32::MAX),
            path,
        }
    }

    fn haystack(&self) -> Utf32Str<'_> {
        match &self.chars {
            None => Utf32Str::Ascii(self.path.as_bytes()),
            Some(chars) => Utf32Str::Unicode(chars),
        }
    }

    /// The directory part (without the trailing `/`); empty for files in the root.
    fn dir_haystack(&self) -> Utf32Str<'_> {
        match &self.chars {
            None => Utf32Str::Ascii(
                &self.path.as_bytes()[..(self.name_byte as usize).saturating_sub(1)],
            ),
            Some(chars) => {
                Utf32Str::Unicode(&chars[..(self.name_start as usize).saturating_sub(1)])
            }
        }
    }

    fn name_haystack(&self) -> Utf32Str<'_> {
        match &self.chars {
            None => Utf32Str::Ascii(&self.path.as_bytes()[self.name_byte as usize..]),
            Some(chars) => Utf32Str::Unicode(&chars[self.name_start as usize..]),
        }
    }

    fn stem(&self) -> &str {
        let start = self.name_byte as usize;
        &self.path[start..start + self.stem_len as usize]
    }
}

/// A parsed query.
pub(crate) struct Query {
    atoms: Vec<QueryAtom>,
    /// Lowercased query when it is a single plain fuzzy atom (for the exact-stem bonus).
    single: Option<String>,
}

struct QueryAtom {
    atom: Atom,
    /// Also score against the file name.
    name_eligible: bool,
}

impl Query {
    pub(crate) fn parse(text: &str) -> Self {
        let pattern = Pattern::parse(text, CaseMatching::Smart, Normalization::Smart);
        let atoms: Vec<QueryAtom> = pattern
            .atoms
            .into_iter()
            .map(|atom| {
                let needle = atom.needle_text().to_string();
                let name_eligible = !atom.negative
                    && !needle.contains('/')
                    && matches!(
                        atom.kind,
                        AtomKind::Fuzzy | AtomKind::Substring | AtomKind::Postfix
                    );
                QueryAtom {
                    atom,
                    name_eligible,
                }
            })
            .collect();
        let single = match atoms.as_slice() {
            [only] if only.name_eligible => {
                Some(only.atom.needle_text().to_string().to_lowercase())
            }
            _ => None,
        };
        Self { atoms, single }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.atoms.is_empty()
    }

    /// Score of `entry`, or `None` when it does not match.
    fn score(&self, entry: &PathEntry, matcher: &mut Matcher) -> Option<u32> {
        let mut total = 0u32;
        for qa in &self.atoms {
            let path_score = u32::from(qa.atom.score(entry.haystack(), matcher)?);
            let mut name_score = 0;
            if qa.name_eligible
                && let Some(score) = qa.atom.score(entry.name_haystack(), matcher)
            {
                name_score = u32::from(score);
                // The file name matches and so does its directory (`edtrs` in
                // `glint-editor/src/editor.rs`): the file lives in a module about the query.
                if let Some(dir) = qa.atom.score(entry.dir_haystack(), matcher) {
                    name_score += u32::from(dir) / DIR_MATCH_DIVISOR;
                }
            }
            total = total.saturating_add(path_score).saturating_add(name_score);
        }
        if let Some(single) = &self.single
            && stem_matches(entry.stem(), single)
        {
            total = total.saturating_add(EXACT_STEM_BONUS);
        }
        Some(total)
    }

    /// Matched char indices of `entry` (sorted, unique).
    fn indices(&self, entry: &PathEntry, matcher: &mut Matcher) -> Vec<u32> {
        let mut out = Vec::new();
        let mut scratch = Vec::new();
        for qa in &self.atoms {
            if qa.atom.negative {
                continue;
            }
            scratch.clear();
            if qa.name_eligible
                && qa
                    .atom
                    .indices(entry.name_haystack(), matcher, &mut scratch)
                    .is_some()
            {
                out.extend(scratch.iter().map(|i| i + entry.name_start));
                continue;
            }
            scratch.clear();
            if qa
                .atom
                .indices(entry.haystack(), matcher, &mut scratch)
                .is_some()
            {
                out.extend_from_slice(&scratch);
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// Case-insensitive `stem == query` (`query` is already lowercase).
fn stem_matches(stem: &str, query: &str) -> bool {
    if stem.is_ascii() {
        stem.eq_ignore_ascii_case(query)
    } else {
        stem.chars().flat_map(char::to_lowercase).eq(query.chars())
    }
}

/// Ranking key: "better" compares greater.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rank {
    score: u32,
    len: u32,
    idx: u32,
}

impl Ord for Rank {
    fn cmp(&self, other: &Self) -> Ordering {
        self.score
            .cmp(&other.score)
            .then_with(|| other.len.cmp(&self.len))
            .then_with(|| other.idx.cmp(&self.idx))
    }
}

impl PartialOrd for Rank {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

pub(crate) fn new_matcher() -> Matcher {
    Matcher::new(Config::DEFAULT.match_paths())
}

/// Best `limit` entries for `query`, best first.
pub(crate) fn top_matches(
    entries: &[PathEntry],
    query: &Query,
    limit: usize,
    boost: &dyn ScoreBoost,
) -> Vec<FuzzyMatch> {
    if limit == 0 || entries.is_empty() {
        return Vec::new();
    }
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(8);
    let ranks = if entries.len() < PARALLEL_THRESHOLD || threads == 1 {
        collect_top(entries, 0, query, limit, boost)
    } else {
        let chunk = entries.len().div_ceil(threads);
        let per_thread: Vec<Vec<Rank>> = std::thread::scope(|scope| {
            let handles: Vec<_> = entries
                .chunks(chunk)
                .enumerate()
                .map(|(i, part)| {
                    scope.spawn(move || collect_top(part, i * chunk, query, limit, boost))
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_default())
                .collect()
        });
        let mut all: Vec<Rank> = per_thread.into_iter().flatten().collect();
        all.sort_unstable_by(|a, b| b.cmp(a));
        all.truncate(limit);
        all
    };
    let mut matcher = new_matcher();
    ranks
        .into_iter()
        .filter_map(|rank| {
            let entry = entries.get(rank.idx as usize)?;
            let indices = if query.is_empty() {
                Vec::new()
            } else {
                query.indices(entry, &mut matcher)
            };
            Some(FuzzyMatch {
                path: entry.path.clone(),
                score: rank.score,
                indices,
            })
        })
        .collect()
}

/// Top `limit` ranks of one chunk (sorted best first). `offset` = index of `part[0]`.
fn collect_top(
    part: &[PathEntry],
    offset: usize,
    query: &Query,
    limit: usize,
    boost: &dyn ScoreBoost,
) -> Vec<Rank> {
    let mut matcher = new_matcher();
    let mut heap: BinaryHeap<Reverse<Rank>> = BinaryHeap::with_capacity(limit + 1);
    for (i, entry) in part.iter().enumerate() {
        let Some(score) = query.score(entry, &mut matcher) else {
            continue;
        };
        let rank = Rank {
            score: score.saturating_add(boost.boost(&entry.path)),
            len: u32::try_from(entry.path.len()).unwrap_or(u32::MAX),
            idx: u32::try_from(offset + i).unwrap_or(u32::MAX),
        };
        if heap.len() < limit {
            heap.push(Reverse(rank));
        } else if heap.peek().is_some_and(|worst| rank > worst.0) {
            heap.pop();
            heap.push(Reverse(rank));
        }
    }
    let mut ranks: Vec<Rank> = heap.into_iter().map(|r| r.0).collect();
    ranks.sort_unstable_by(|a, b| b.cmp(a));
    ranks
}

/// Fuzzy-matches a small list of paths (open buffers, recent files) on the calling thread.
///
/// ```
/// let results = glint_project::fuzzy_match_paths(
///     ["src/main.rs", "src/lib.rs", "README.md"],
///     "mai",
///     10,
/// );
/// assert_eq!(&*results[0].path, "src/main.rs");
/// ```
pub fn fuzzy_match_paths<I, S>(paths: I, query: &str, limit: usize) -> Vec<FuzzyMatch>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let entries: Vec<PathEntry> = paths
        .into_iter()
        .map(|p| PathEntry::new(Arc::from(p.as_ref())))
        .collect();
    top_matches(&entries, &Query::parse(query), limit, &NoBoost)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A realistic project layout (modelled on this repository) with deliberate decoys:
    /// several `edit.rs`, `editors.md`, `editor/` directories.
    const PATHS: &[&str] = &[
        "Cargo.toml",
        "Cargo.lock",
        "README.md",
        "docs/ARCHITECTURE.md",
        "docs/DESIGN.md",
        "docs/editors.md",
        "docs/research/editor-core.md",
        "docs/design/mockups/FleetMain.dc.html",
        "crates/glint-app/src/main.rs",
        "crates/glint-shot/src/main.rs",
        "crates/glint-ui/examples/gallery/main.rs",
        "crates/glint-editor/Cargo.toml",
        "crates/glint-editor/src/lib.rs",
        "crates/glint-editor/src/editor.rs",
        "crates/glint-editor/src/element.rs",
        "crates/glint-editor/src/display_map.rs",
        "crates/glint-editor/tests/rendering_suite.rs",
        "crates/glint-text/src/buffer.rs",
        "crates/glint-text/src/editor/mod.rs",
        "crates/glint-text/src/editor/edit.rs",
        "crates/glint-text/src/selection.rs",
        "crates/glint-text/src/history.rs",
        "crates/glint-text/src/search.rs",
        "crates/glint-settings/src/edit.rs",
        "crates/glint-settings/src/watch.rs",
        "crates/glint-syntax/src/edit.rs",
        "crates/glint-syntax/src/highlight.rs",
        "crates/glint-syntax/queries/rust/highlights.scm",
        "crates/glint-project/src/lib.rs",
        "crates/glint-project/src/tree.rs",
        "crates/glint-project/src/fuzzy.rs",
        "crates/glint-project/src/search.rs",
        "crates/glint-project/src/git/status.rs",
        "crates/glint-terminal/src/element.rs",
        "crates/glint-ui/src/tree_row.rs",
        "crates/glint-ui/src/kbd.rs",
        "crates/glint-ui/src/kind_badge.rs",
        "crates/glint-ui/src/domain.rs",
        "crates/glint-theme/src/lib.rs",
        "crates/glint-app/Cargo.toml",
        "crates/glint-editor/src/editor_element.rs",
        "src/lib.rs",
        "src/Über.rs",
        "docs/über/überall.md",
        "src/ubermodule/uber_tools.rs",
        "target/debug/build/editor-test.d",
    ];

    const EDITOR: &str = "crates/glint-editor/src/editor.rs";

    fn top(query: &str, n: usize) -> Vec<String> {
        fuzzy_match_paths(PATHS, query, n)
            .into_iter()
            .map(|m| m.path.to_string())
            .collect()
    }

    #[test]
    fn a_query_ranks_the_file_a_person_means_first() {
        for (query, first) in [
            // Three `edit.rs` match better by name alone; here the folder matches too.
            ("edtrs", EDITOR),
            ("  edtrs  ", EDITOR),
            ("editor", EDITOR),
            ("editor rs", EDITOR),
            ("editor.rs", EDITOR),
            ("glint-editor/src/editor.rs", EDITOR),
            ("glint-editor lib", "crates/glint-editor/src/lib.rs"),
            ("git status", "crates/glint-project/src/git/status.rs"),
            ("project/tree", "crates/glint-project/src/tree.rs"),
            ("treerow", "crates/glint-ui/src/tree_row.rs"),
            // The whole name, then the shorter path.
            ("tree", "crates/glint-project/src/tree.rs"),
            ("main", "crates/glint-app/src/main.rs"),
            ("lib", "src/lib.rs"),
            ("src/lib", "src/lib.rs"),
            ("kbd", "crates/glint-ui/src/kbd.rs"),
            ("hist", "crates/glint-text/src/history.rs"),
            ("Cargo.toml", "Cargo.toml"),
            ("über", "src/Über.rs"),
            // A capital counts.
            ("archi", "docs/ARCHITECTURE.md"),
            ("ARCH", "docs/ARCHITECTURE.md"),
            ("Archi", ""),
            ("", "README.md"),
            ("zzzzqqq", ""),
        ] {
            assert_eq!(top(query, 1).join(" "), first, "{query}");
        }
        for (query, all) in [
            (
                "lib.rs$ !theme",
                &[
                    "src/lib.rs",
                    "crates/glint-editor/src/lib.rs",
                    "crates/glint-project/src/lib.rs",
                ][..],
            ),
            ("^crates 'buffer", &["crates/glint-text/src/buffer.rs"]),
        ] {
            assert_eq!(top(query, 10), all, "{query}");
        }
        assert_eq!(top("", 3).len(), 3);
    }

    #[test]
    fn the_marked_letters_are_the_matched_ones() {
        for (query, marked) in [
            ("edtrs", "crates/glint-editor/src/[ed]i[t]or.[rs]"),
            // In the name, not in the folder of the same name.
            ("tools", "tools/[tools].rs"),
            // Words in any order.
            ("status git", "src/[git]/[status].rs"),
            ("lib !theme", "src/[lib].rs"),
            ("src/lib", "[src/lib].rs"),
            // Letters of two bytes, before the marks and in them.
            ("uberstra", "docs/[über]/[stra]ße.md"),
            ("ße", "docs/über/stra[ße].md"),
        ] {
            let path = marked.replace(['[', ']'], "");
            let found = fuzzy_match_paths([&path], query, 1);
            let mut got = path;
            for range in found[0].highlight_ranges().into_iter().rev() {
                got.insert(range.end, ']');
                got.insert(range.start, '[');
            }
            assert_eq!(got, marked, "{query}");
        }
    }

    #[test]
    fn recency_boost() {
        let entries: Vec<PathEntry> = PATHS
            .iter()
            .map(|p| PathEntry::new(Arc::from(*p)))
            .collect();
        let query = Query::parse("lib");
        let plain = top_matches(&entries, &query, 1, &NoBoost);
        let mut recent = RecentFiles::new(10, 50);
        recent.touch("crates/glint-project/src/lib.rs");
        let boosted = top_matches(&entries, &query, 1, &recent);
        assert_ne!(plain[0].path, boosted[0].path);
        assert_eq!(&*boosted[0].path, "crates/glint-project/src/lib.rs");

        // The last of ten gets ten times the weight, each before it one time less.
        recent.touch("a");
        recent.touch("b");
        recent.touch("a");
        let boosts = ["a", "b", &boosted[0].path, "never"].map(|path| recent.boost(path));
        assert_eq!(boosts, [500, 450, 400, 0]);
        for path in 0..9 {
            recent.touch(&path.to_string());
        }
        assert_eq!(["a", "b"].map(|path| recent.boost(path)), [50, 0]);

        let closure = |path: &str| if path.ends_with("README.md") { 1000 } else { 0 };
        let empty = top_matches(&entries, &Query::parse(""), 1, &closure);
        assert_eq!(&*empty[0].path, "README.md");
    }

    thread_local! {
        /// The paths of a 100,000-file tree, made once a process.
        static TREE_100K: Vec<PathEntry> = tree_100k();
    }

    /// 100,000 realistic-looking paths and the one the queries look for.
    fn tree_100k() -> Vec<PathEntry> {
        let mut paths: Vec<String> = Vec::with_capacity(100_001);
        let dirs = [
            "src",
            "tests",
            "benches",
            "examples",
            "src/util",
            "src/model/view",
        ];
        let stems = [
            "buffer", "element", "render", "layout", "state", "history", "parser",
        ];
        for i in 0..100_000 {
            paths.push(format!(
                "crates/crate-{}/{}/{}_{i}.rs",
                i % 211,
                dirs[i % dirs.len()],
                stems[i % stems.len()]
            ));
        }
        paths.push("crates/glint-editor/src/editor.rs".into());
        paths.sort();
        paths
            .iter()
            .map(|p| PathEntry::new(Arc::from(p.as_str())))
            .collect()
    }

    /// Fuzzy-finding in a tree of 100,000 files: three queries, each for its best 50.
    ///
    /// Budget (`cargo perf-test`): under 50 ms a query, so a list follows typing.
    #[glint_perf_macros::perf(important)]
    fn query_timing_100k_paths() {
        TREE_100K.with(|entries| {
            for (query, expect_first) in [
                ("edtrs", Some("crates/glint-editor/src/editor.rs")),
                ("rndr", None),
                ("crate-42 model view state", None),
            ] {
                let parsed = Query::parse(query);
                let results = top_matches(entries, &parsed, 50, &NoBoost);
                assert!(!results.is_empty());
                if let Some(first) = expect_first {
                    assert_eq!(&*results[0].path, first);
                }
            }
        });
    }

    #[test]
    fn parallel_matches_serial() {
        // Enough entries to take the threaded path; result must equal a serial scan.
        let mut paths = Vec::new();
        for i in 0..(PARALLEL_THRESHOLD * 2) {
            paths.push(format!("crates/module{}/src/file{i}.rs", i % 97));
        }
        paths.push("crates/glint-editor/src/editor.rs".into());
        let entries: Vec<PathEntry> = paths
            .iter()
            .map(|p| PathEntry::new(Arc::from(p.as_str())))
            .collect();
        let query = Query::parse("edtrs");
        let parallel = top_matches(&entries, &query, 20, &NoBoost);
        let serial = collect_top(&entries, 0, &query, 20, &NoBoost);
        let serial_paths: Vec<_> = serial
            .iter()
            .map(|r| entries[r.idx as usize].path.clone())
            .collect();
        let parallel_paths: Vec<_> = parallel.iter().map(|m| m.path.clone()).collect();
        assert_eq!(parallel_paths, serial_paths);
        assert_eq!(&*parallel[0].path, "crates/glint-editor/src/editor.rs");
    }
}
