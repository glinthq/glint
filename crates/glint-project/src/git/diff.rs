//! Line diff hunks for the editor gutter, computed with `imara-diff` (histogram + git's
//! indent/slider heuristic, so hunks are anchored where git would anchor them).

use std::ops::Range;

use glint_platform::num::saturate;
use imara_diff::{Algorithm, Diff, InternedInput};

/// What a hunk does to the base text, from the point of view of the current text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HunkKind {
    /// Rows exist only in the current text.
    Added,
    /// Rows replaced base rows.
    Modified,
    /// Base rows were removed; nothing replaces them.
    Deleted,
}

/// One changed region. Rows are 0-based line indices; ranges are half-open.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DiffHunk {
    /// Added, modified or deleted.
    pub kind: HunkKind,
    /// Affected rows of the base text (empty for [`HunkKind::Added`]).
    pub base_rows: Range<u32>,
    /// Affected rows of the current text (empty for [`HunkKind::Deleted`]: the deletion
    /// happened just above row `rows.start`).
    pub rows: Range<u32>,
}

impl DiffHunk {
    /// Number of base lines removed by this hunk.
    pub fn removed(&self) -> u32 {
        saturate(self.base_rows.len())
    }

    /// Number of current lines added by this hunk.
    pub fn added(&self) -> u32 {
        saturate(self.rows.len())
    }
}

/// Lines without terminators (`\n` or `\r\n`, and a `\r` left at the very end). A final
/// newline does not create an extra empty line, so a missing/extra newline at end of file is
/// not reported as a change.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
}

/// Diffs `base` (HEAD or index text) against `current` (the buffer) line by line.
///
/// Line endings are ignored (`\r\n` equals `\n`). Hunks are sorted and non-overlapping.
///
/// ```
/// use glint_project::git::{diff_hunks, HunkKind};
/// let hunks = diff_hunks("a\nb\nc\n", "a\nB\nc\nd\n");
/// assert_eq!(hunks[0].kind, HunkKind::Modified);
/// assert_eq!(hunks[0].rows, 1..2);
/// assert_eq!(hunks[1].kind, HunkKind::Added);
/// assert_eq!(hunks[1].rows, 3..4);
/// ```
pub fn diff_hunks(base: &str, current: &str) -> Vec<DiffHunk> {
    if base == current {
        return Vec::new();
    }
    let mut input: InternedInput<&str> = InternedInput::default();
    input.update_before(lines(base));
    input.update_after(lines(current));
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    diff.hunks()
        .map(|hunk| DiffHunk {
            kind: if hunk.before.is_empty() {
                HunkKind::Added
            } else if hunk.after.is_empty() {
                HunkKind::Deleted
            } else {
                HunkKind::Modified
            },
            base_rows: hunk.before,
            rows: hunk.after,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn hunks_are_the_changed_lines() {
        // Each hunk: `+` added, `~` modified, `-` deleted, its lines in the old text and in the new.
        let hunks = |base: &str, current: &str| {
            let hunks = diff_hunks(base, current).into_iter().map(|hunk| {
                let sign = match hunk.kind {
                    HunkKind::Added => '+',
                    HunkKind::Modified => '~',
                    HunkKind::Deleted => '-',
                };
                let lines = (hunk.removed(), hunk.added());
                assert_eq!(lines.0, hunk.base_rows.end - hunk.base_rows.start);
                assert_eq!(lines.1, hunk.rows.end - hunk.rows.start);
                format!("{sign}{:?}>{:?}", hunk.base_rows, hunk.rows)
            });
            hunks.collect::<Vec<_>>().join(" ")
        };
        for (base, current, expected) in [
            ("", "", ""),
            ("a\nb\n", "a\nb\n", ""),
            // How a line ends is not a change, nor is whether the last one ends.
            ("a\r\nb\r\n", "a\nb\n", ""),
            ("a\nb", "a\nb\n", ""),
            ("a\r\nb\r", "a\nb", ""),
            ("ü\r\n文字\n", "ü\n文字\r\n", ""),
            (
                "one\ntwo\nthree\nfour\nfive\n",
                "zero\none\nTWO\nthree\nfive\n",
                "+0..0>0..1 ~1..2>2..3 -3..4>4..4",
            ),
            ("a\n", "a\n\n", "+1..1>1..2"),
            ("a\n\n\n", "a\n", "-1..3>1..1"),
            ("", "a\nb\n", "+0..0>0..2"),
            ("a\nb\n", "", "-0..2>0..0"),
            // A function between two others starts where git says it does: after the empty line, not
            // in the closing lines of the one before.
            (
                "fn a() {\n}\n\nfn c() {\n}\n",
                "fn a() {\n}\n\nfn b() {\n}\n\nfn c() {\n}\n",
                "+3..3>3..6",
            ),
        ] {
            assert_eq!(hunks(base, current), expected, "{base:?} > {current:?}");
        }
    }

    /// Diffing a 10,000-line file with one changed line and one added.
    ///
    /// Budget (`cargo perf-test`): under 1 s.
    #[glint_perf_macros::perf]
    fn large_file_timing() {
        let base: String = (0..10_000).map(|i| format!("line {i} of code\n")).collect();
        let mut current = base.replace("line 5000 of code", "changed line");
        current.push_str("tail\n");
        let hunks = diff_hunks(&base, &current);
        assert_eq!(hunks.len(), 2);
    }

    fn lines_of_code() -> impl Strategy<Value = Vec<&'static str>> {
        let line = prop::sample::select(vec!["a", "b", "c", "", "}", "fn x"]);
        prop::collection::vec(line, 0..30)
    }

    proptest! {
        /// Every hunk in turn, in order and apart, makes the new text of the old one.
        #[test]
        fn hunks_rebuild_the_current_text(base in lines_of_code(), current in lines_of_code()) {
            let text = |lines: &[&str]| lines.iter().map(|l| format!("{l}\n")).collect::<String>();
            let mut rebuilt: Vec<&str> = Vec::new();
            let mut at = 0;
            for hunk in diff_hunks(&text(&base), &text(&current)) {
                let range = |rows: &Range<u32>| rows.start as usize..rows.end as usize;
                let (old, new) = (range(&hunk.base_rows), range(&hunk.rows));
                let kind = match (old.is_empty(), new.is_empty()) {
                    (true, false) => HunkKind::Added,
                    (false, true) => HunkKind::Deleted,
                    (false, false) => HunkKind::Modified,
                    (true, true) => panic!("an empty hunk"),
                };
                prop_assert_eq!(hunk.kind, kind);
                prop_assert!(at <= old.start, "hunks overlap");
                rebuilt.extend(&base[at..old.start]);
                prop_assert_eq!(rebuilt.len(), new.start);
                rebuilt.extend(&current[new]);
                at = old.end;
            }
            rebuilt.extend(&base[at..]);
            prop_assert_eq!(rebuilt, current);
        }
    }
}
