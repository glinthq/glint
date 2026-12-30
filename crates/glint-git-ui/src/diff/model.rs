//! The UI-independent half of the diff view: rows for the inline and the
//! side-by-side layouts, word-level changes inside modified lines, folded
//! unchanged regions and per-hunk unified patches (for `git apply`).

use std::ops::Range;

use glint_platform::num::saturate;
use glint_project::git::{DiffHunk, HunkKind, diff_hunks};

/// Unchanged lines kept around each hunk; longer unchanged runs fold.
pub const CONTEXT_LINES: u32 = 3;
/// Token limit per line for the word diff (longer lines are marked whole).
const WORD_DIFF_TOKEN_LIMIT: usize = 400;

/// Kind of one diff line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LineKind {
    /// Same in both texts.
    Context,
    /// Only in the new text.
    Added,
    /// Only in the old text.
    Deleted,
}

/// One line of the inline layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    /// Added, deleted or unchanged.
    pub kind: LineKind,
    /// Row in the old text (`None` for added lines).
    pub old_row: Option<u32>,
    /// Row in the new text (`None` for deleted lines).
    pub new_row: Option<u32>,
    /// Changed byte ranges inside the line (word diff of modified lines).
    pub words: Vec<Range<usize>>,
    /// The hunk this line belongs to.
    pub hunk: Option<usize>,
}

/// A row of the inline layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InlineRow {
    /// A hunk header (`@@ −a,b +c,d @@` and hunk actions).
    HunkHeader(usize),
    /// A line.
    Line(DiffLine),
    /// A folded run of unchanged lines.
    Fold {
        /// Fold id (index into the model's folds).
        id: usize,
        /// Number of hidden lines.
        lines: u32,
    },
}

/// One side of a side-by-side row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Half {
    /// The row in that side's text.
    pub row: u32,
    /// Added (right), deleted (left) or unchanged.
    pub kind: LineKind,
    /// Changed byte ranges (word diff).
    pub words: Vec<Range<usize>>,
}

/// A row of the side-by-side layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SplitRow {
    /// A hunk header.
    HunkHeader(usize),
    /// A pair of lines; a missing side is drawn as filler.
    Pair {
        /// Old text.
        left: Option<Half>,
        /// New text.
        right: Option<Half>,
        /// The hunk, if any.
        hunk: Option<usize>,
    },
    /// A folded run of unchanged lines.
    Fold {
        /// Fold id.
        id: usize,
        /// Number of hidden lines.
        lines: u32,
    },
}

/// A diff of two texts with both layouts.
#[derive(Clone, Debug, Default)]
pub struct DiffModel {
    old_lines: Vec<String>,
    new_lines: Vec<String>,
    /// The texts as given, and each line's byte range in them *with* its
    /// terminator (`\n`, `\r\n`, or none on an unterminated last line), so hunk
    /// patches reproduce the files byte for byte (CRLF and mixed endings apply).
    old_text: String,
    new_text: String,
    old_raw: Vec<Range<usize>>,
    new_raw: Vec<Range<usize>>,
    hunks: Vec<DiffHunk>,
    /// Word ranges per (old row) and (new row) of modified hunks.
    old_words: Vec<Vec<Range<usize>>>,
    new_words: Vec<Vec<Range<usize>>>,
    /// Unchanged runs that fold: (old start, new start, length).
    folds: Vec<(u32, u32, u32)>,
}

fn split_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
        .collect()
}

/// Byte ranges of the lines of `text` including their terminators. Same count as
/// `str::lines` (which is what `diff_hunks` and [`split_lines`] use).
fn raw_lines(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    for piece in text.split_inclusive('\n') {
        out.push(start..start + piece.len());
        start += piece.len();
    }
    out
}

/// Maps a row of one side to the other through `(from, to)` blocks in order.
fn map_row(row: f32, blocks: impl Iterator<Item = (Range<u32>, Range<u32>)>) -> f32 {
    // Rows between blocks keep the offset the blocks above them left.
    let mut shift = 0f32;
    for (from, to) in blocks {
        let (fs, fe, ts, te) = (
            from.start as f32,
            from.end as f32,
            to.start as f32,
            to.end as f32,
        );
        if row < fs {
            break;
        }
        if row < fe {
            // Inside the block: spread over the other side's block.
            return ts + (row - fs) / (fe - fs) * (te - ts);
        }
        shift = te - fe;
    }
    row + shift
}

impl DiffModel {
    /// Diffs `old` against `new` (line endings ignored).
    pub fn new(old: &str, new: &str) -> Self {
        let old_lines = split_lines(old);
        let new_lines = split_lines(new);
        let hunks = diff_hunks(old, new);
        let mut old_words = vec![Vec::new(); old_lines.len()];
        let mut new_words = vec![Vec::new(); new_lines.len()];
        for hunk in &hunks {
            if hunk.kind != HunkKind::Modified {
                continue;
            }
            let old_rows: Vec<&str> = hunk
                .base_rows
                .clone()
                .filter_map(|r| old_lines.get(r as usize).map(String::as_str))
                .collect();
            let new_rows: Vec<&str> = hunk
                .rows
                .clone()
                .filter_map(|r| new_lines.get(r as usize).map(String::as_str))
                .collect();
            for (i, j) in pair_lines(&old_rows, &new_rows) {
                let (wa, wb) = word_diff(old_rows[i], new_rows[j]);
                old_words[hunk.base_rows.start as usize + i] = wa;
                new_words[hunk.rows.start as usize + j] = wb;
            }
        }
        let mut model = Self {
            old_raw: raw_lines(old),
            new_raw: raw_lines(new),
            old_text: old.to_string(),
            new_text: new.to_string(),
            old_lines,
            new_lines,
            hunks,
            old_words,
            new_words,
            folds: Vec::new(),
        };
        model.folds = model.compute_folds();
        model
    }

    /// The hunks, in order.
    pub fn hunks(&self) -> &[DiffHunk] {
        &self.hunks
    }

    /// Changed byte ranges inside old line `row` (word diff of a modified line).
    pub fn old_words(&self, row: usize) -> &[Range<usize>] {
        self.old_words.get(row).map_or(&[], Vec::as_slice)
    }

    /// Changed byte ranges inside new line `row`.
    pub fn new_words(&self, row: usize) -> &[Range<usize>] {
        self.new_words.get(row).map_or(&[], Vec::as_slice)
    }

    /// The new row shown next to old row `row` (fractional), and back with
    /// [`Self::old_row_at`]: unchanged runs shift by the lines the hunks above
    /// added or removed; inside a hunk the rows spread evenly over the other
    /// side's block. Scroll sync of the side-by-side diff uses it.
    pub fn new_row_at(&self, row: f32) -> f32 {
        map_row(
            row,
            self.hunks
                .iter()
                .map(|h| (h.base_rows.clone(), h.rows.clone())),
        )
    }

    /// The old row shown next to new row `row` (see [`Self::new_row_at`]).
    pub fn old_row_at(&self, row: f32) -> f32 {
        map_row(
            row,
            self.hunks
                .iter()
                .map(|h| (h.rows.clone(), h.base_rows.clone())),
        )
    }

    /// The new side as given to [`DiffModel::new`].
    pub fn old_text(&self) -> &str {
        &self.old_text
    }

    /// The new text as given.
    pub fn new_text(&self) -> &str {
        &self.new_text
    }

    /// Reverting hunk `ix` as an edit of the new text: the byte range of its new
    /// lines and the old lines that replace them (line breaks normalized to `\n`, as
    /// editor buffers keep them). Used when the new side is an editor's unsaved
    /// buffer, where `git apply --reverse` on the file would miss.
    pub fn hunk_revert(&self, ix: usize) -> Option<(Range<usize>, String)> {
        let hunk = self.hunks.get(ix)?;
        let byte_at = |raw: &[Range<usize>], text: &str, row: u32| {
            raw.get(row as usize).map_or(text.len(), |r| r.start)
        };
        let span = |raw: &[Range<usize>], text: &str, rows: &Range<u32>| {
            let start = byte_at(raw, text, rows.start);
            let end = if rows.is_empty() {
                start
            } else {
                raw.get(rows.end as usize - 1).map_or(text.len(), |r| r.end)
            };
            start..end
        };
        let new_range = span(&self.new_raw, &self.new_text, &hunk.rows);
        let old_range = span(&self.old_raw, &self.old_text, &hunk.base_rows);
        let mut replacement = self.old_text.get(old_range)?.replace("\r\n", "\n");
        // A hunk at the end of a file without a final newline: keep the buffer's
        // (missing) terminator where the old text had one only between lines.
        if new_range.end == self.new_text.len()
            && !self.new_text.ends_with('\n')
            && replacement.ends_with('\n')
            && !hunk.rows.is_empty()
        {
            replacement.pop();
        }
        Some((new_range, replacement))
    }

    /// Lines of the old text.
    pub fn old_lines(&self) -> &[String] {
        &self.old_lines
    }

    /// Lines of the new text.
    pub fn new_lines(&self) -> &[String] {
        &self.new_lines
    }

    /// Whether `text` is the new side, line for line (line ends aside).
    pub fn new_side_is(&self, text: &str) -> bool {
        let mut lines = text.lines().map(|l| l.strip_suffix('\r').unwrap_or(l));
        self.new_lines
            .iter()
            .all(|line| lines.next() == Some(line.as_str()))
            && lines.next().is_none()
    }

    /// Added and removed line counts.
    pub fn stats(&self) -> (u32, u32) {
        self.hunks
            .iter()
            .fold((0, 0), |(a, r), h| (a + h.added(), r + h.removed()))
    }

    /// Number of foldable unchanged runs.
    pub fn fold_count(&self) -> usize {
        self.folds.len()
    }

    /// Unchanged runs (between hunks and at both ends) longer than the context
    /// that would otherwise be shown: `(old start, new start, len)` of the hidden part.
    /// Without any change nothing folds: the file shows as it is (as VS Code and
    /// Cursor show a diff whose sides agree), not as one "N unchanged lines" row.
    fn compute_folds(&self) -> Vec<(u32, u32, u32)> {
        let mut folds = Vec::new();
        if self.hunks.is_empty() {
            return folds;
        }
        let mut old_pos = 0u32;
        let mut new_pos = 0u32;
        let n_hunks = self.hunks.len();
        let gaps = self
            .hunks
            .iter()
            .map(|h| (h.base_rows.start, h.rows.start, h.base_rows.end, h.rows.end))
            .chain(std::iter::once((
                saturate::<u32>(self.old_lines.len()),
                saturate::<u32>(self.new_lines.len()),
                0,
                0,
            )));
        for (ix, (old_start, _new_start, old_end, new_end)) in gaps.enumerate() {
            let gap = old_start.saturating_sub(old_pos);
            let lead = if ix == 0 { 0 } else { CONTEXT_LINES };
            let trail = if ix == n_hunks { 0 } else { CONTEXT_LINES };
            if gap > lead + trail + 1 {
                let hidden = gap - lead - trail;
                folds.push((old_pos + lead, new_pos + lead, hidden));
            }
            old_pos = old_end;
            new_pos = new_end;
        }
        folds
    }

    /// The fold that hides row `row` of the old side (`old`) or of the new one, if any.
    pub fn fold_containing(&self, old: bool, row: u32) -> Option<usize> {
        self.folds.iter().position(|&(old_start, new_start, len)| {
            let start = if old { old_start } else { new_start };
            (start..start + len).contains(&row)
        })
    }

    fn fold_at_old(&self, old_row: u32) -> Option<(usize, &(u32, u32, u32))> {
        // Folds are sorted by their old start and never overlap.
        let ix = self.folds.binary_search_by_key(&old_row, |f| f.0).ok()?;
        Some((ix, &self.folds[ix]))
    }

    fn context_line(&self, old_row: u32, new_row: u32) -> DiffLine {
        DiffLine {
            kind: LineKind::Context,
            old_row: Some(old_row),
            new_row: Some(new_row),
            words: Vec::new(),
            hunk: None,
        }
    }

    /// The inline rows. `expanded(fold_id)` says whether a fold is open.
    pub fn inline_rows(&self, expanded: impl Fn(usize) -> bool) -> Vec<InlineRow> {
        let mut rows = Vec::with_capacity(self.old_lines.len().max(self.new_lines.len()) + 8);
        let mut old = 0u32;
        let mut new = 0u32;
        let push_context = |rows: &mut Vec<InlineRow>, old: &mut u32, new: &mut u32, until: u32| {
            while *old < until {
                if let Some((id, &(_, _, len))) = self.fold_at_old(*old)
                    && !expanded(id)
                {
                    rows.push(InlineRow::Fold { id, lines: len });
                    *old += len;
                    *new += len;
                    continue;
                }
                rows.push(InlineRow::Line(self.context_line(*old, *new)));
                *old += 1;
                *new += 1;
            }
        };
        for (ix, hunk) in self.hunks.iter().enumerate() {
            push_context(&mut rows, &mut old, &mut new, hunk.base_rows.start);
            rows.push(InlineRow::HunkHeader(ix));
            for row in hunk.base_rows.clone() {
                rows.push(InlineRow::Line(DiffLine {
                    kind: LineKind::Deleted,
                    old_row: Some(row),
                    new_row: None,
                    words: self
                        .old_words
                        .get(row as usize)
                        .cloned()
                        .unwrap_or_default(),
                    hunk: Some(ix),
                }));
            }
            for row in hunk.rows.clone() {
                rows.push(InlineRow::Line(DiffLine {
                    kind: LineKind::Added,
                    old_row: None,
                    new_row: Some(row),
                    words: self
                        .new_words
                        .get(row as usize)
                        .cloned()
                        .unwrap_or_default(),
                    hunk: Some(ix),
                }));
            }
            old = hunk.base_rows.end;
            new = hunk.rows.end;
        }
        push_context(
            &mut rows,
            &mut old,
            &mut new,
            saturate::<u32>(self.old_lines.len()),
        );
        rows
    }

    /// The side-by-side rows. `expanded(fold_id)` says whether a fold is open.
    pub fn split_rows(&self, expanded: impl Fn(usize) -> bool) -> Vec<SplitRow> {
        let mut rows = Vec::new();
        for row in self.inline_rows(&expanded) {
            match row {
                InlineRow::HunkHeader(ix) => {
                    rows.push(SplitRow::HunkHeader(ix));
                    let Some(hunk) = self.hunks.get(ix) else {
                        continue;
                    };
                    let left: Vec<u32> = hunk.base_rows.clone().collect();
                    let right: Vec<u32> = hunk.rows.clone().collect();
                    for i in 0..left.len().max(right.len()) {
                        rows.push(SplitRow::Pair {
                            left: left.get(i).map(|&r| Half {
                                row: r,
                                kind: LineKind::Deleted,
                                words: self.old_words.get(r as usize).cloned().unwrap_or_default(),
                            }),
                            right: right.get(i).map(|&r| Half {
                                row: r,
                                kind: LineKind::Added,
                                words: self.new_words.get(r as usize).cloned().unwrap_or_default(),
                            }),
                            hunk: Some(ix),
                        });
                    }
                }
                InlineRow::Line(line) if line.kind == LineKind::Context => {
                    rows.push(SplitRow::Pair {
                        left: line.old_row.map(|row| Half {
                            row,
                            kind: LineKind::Context,
                            words: Vec::new(),
                        }),
                        right: line.new_row.map(|row| Half {
                            row,
                            kind: LineKind::Context,
                            words: Vec::new(),
                        }),
                        hunk: None,
                    });
                }
                // Changed lines were emitted with their hunk header.
                InlineRow::Line(_) => {}
                InlineRow::Fold { id, lines } => rows.push(SplitRow::Fold { id, lines }),
            }
        }
        rows
    }

    /// `@@ -a,b +c,d @@` for hunk `ix` (1-based starts, as in unified diffs).
    pub fn hunk_label(&self, ix: usize) -> String {
        let Some(h) = self.hunks.get(ix) else {
            return String::new();
        };
        let start = |range: &Range<u32>| {
            if range.is_empty() {
                range.start
            } else {
                range.start + 1
            }
        };
        format!(
            "@@ −{},{} +{},{} @@",
            start(&h.base_rows),
            h.base_rows.len(),
            start(&h.rows),
            h.rows.len()
        )
    }

    /// A unified-diff patch of hunk `ix` alone (with up to [`CONTEXT_LINES`] of
    /// context that does not overlap neighbouring hunks), for `git apply` on
    /// `path` (repository-relative, `/`-separated).
    pub fn hunk_patch(&self, ix: usize, path: &str) -> Option<String> {
        let hunk = self.hunks.get(ix)?;
        let prev_end = ix
            .checked_sub(1)
            .and_then(|p| self.hunks.get(p))
            .map_or(0, |p| p.base_rows.end);
        let next_start = self
            .hunks
            .get(ix + 1)
            .map_or(saturate::<u32>(self.old_lines.len()), |n| n.base_rows.start);
        let before = CONTEXT_LINES.min(hunk.base_rows.start.saturating_sub(prev_end));
        let after = CONTEXT_LINES.min(next_start.saturating_sub(hunk.base_rows.end));
        let old_start = hunk.base_rows.start - before;
        let new_start = hunk.rows.start - before;
        let old_count = before + saturate::<u32>(hunk.base_rows.len()) + after;
        let new_count = before + saturate::<u32>(hunk.rows.len()) + after;
        let header_start = |start: u32, count: u32| if count == 0 { start } else { start + 1 };
        let mut out = format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{},{} +{},{} @@\n",
            header_start(old_start, old_count),
            old_count,
            header_start(new_start, new_count),
            new_count
        );
        // Lines are written exactly as they are in the texts (terminators
        // included), so `git apply` matches CRLF and mixed line endings.
        let push = |out: &mut String, prefix: char, raw: &str| {
            out.push(prefix);
            out.push_str(raw);
            if !raw.ends_with('\n') {
                out.push_str("\n\\ No newline at end of file\n");
            }
        };
        let old_line = |row: u32| {
            self.old_raw
                .get(row as usize)
                .and_then(|r| self.old_text.get(r.clone()))
                .unwrap_or("\n")
        };
        let new_line = |row: u32| {
            self.new_raw
                .get(row as usize)
                .and_then(|r| self.new_text.get(r.clone()))
                .unwrap_or("\n")
        };
        for row in old_start..hunk.base_rows.start {
            push(&mut out, ' ', old_line(row));
        }
        for row in hunk.base_rows.clone() {
            push(&mut out, '-', old_line(row));
        }
        for row in hunk.rows.clone() {
            push(&mut out, '+', new_line(row));
        }
        for k in 0..after {
            push(&mut out, ' ', old_line(hunk.base_rows.end + k));
        }
        Some(out)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TokenClass {
    Word,
    Space,
    Other,
}

fn class(ch: char) -> TokenClass {
    if ch.is_alphanumeric() || ch == '_' {
        TokenClass::Word
    } else if ch.is_whitespace() {
        TokenClass::Space
    } else {
        TokenClass::Other
    }
}

/// Splits a line into word, whitespace-run and single-symbol tokens (byte ranges).
fn tokenize(text: &str) -> Vec<Range<usize>> {
    let mut tokens: Vec<Range<usize>> = Vec::new();
    let mut prev: Option<TokenClass> = None;
    for (ix, ch) in text.char_indices() {
        let c = class(ch);
        match (prev, tokens.last_mut()) {
            (Some(p), Some(last)) if p == c && c != TokenClass::Other => {
                last.end = ix + ch.len_utf8()
            }
            _ => tokens.push(ix..ix + ch.len_utf8()),
        }
        prev = Some(c);
    }
    tokens
}

/// Merges adjacent ranges, and ranges separated only by whitespace, so a
/// changed phrase reads as one block instead of a row of fragments.
fn merge(text: &str, ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for r in ranges {
        match out.last_mut() {
            Some(last)
                if last.end == r.start
                    || text
                        .get(last.end..r.start)
                        .is_some_and(|gap| gap.chars().all(char::is_whitespace)) =>
            {
                last.end = r.end
            }
            _ => out.push(r),
        }
    }
    out
}

/// Longest common subsequence length of two token lists.
fn lcs_len(a: &[&str], b: &[&str]) -> usize {
    let mut prev = vec![0usize; b.len() + 1];
    let mut cur = vec![0usize; b.len() + 1];
    for x in a {
        for (j, y) in b.iter().enumerate() {
            cur[j + 1] = if x == y {
                prev[j] + 1
            } else {
                cur[j].max(prev[j + 1])
            };
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Similarity of two lines in `0.0..=1.0`: the mean of the Dice coefficient and
/// the containment of the shorter line, over non-space tokens.
fn similarity(a: &str, b: &str) -> f32 {
    let words = |s: &str| -> Vec<String> {
        tokenize(s)
            .into_iter()
            .map(|r| s[r].to_string())
            .filter(|t| !t.trim().is_empty())
            .collect()
    };
    let (ta, tb) = (words(a), words(b));
    if ta.is_empty() && tb.is_empty() {
        return 1.0;
    }
    if ta.len() > WORD_DIFF_TOKEN_LIMIT || tb.len() > WORD_DIFF_TOKEN_LIMIT {
        return 0.0;
    }
    let ra: Vec<&str> = ta.iter().map(String::as_str).collect();
    let rb: Vec<&str> = tb.iter().map(String::as_str).collect();
    let common = lcs_len(&ra, &rb) as f32;
    let dice = 2.0 * common / (ra.len() + rb.len()) as f32;
    // How much of the shorter line survives (an edit that only appends keeps it all).
    let containment = common / ra.len().min(rb.len()).max(1) as f32;
    (dice + containment) / 2.0
}

/// Pairs deleted with added lines of a modified hunk for the word diff: in
/// order, each deleted line with the most similar of the next added lines,
/// when they are similar enough. Large hunks are not paired.
fn pair_lines(old: &[&str], new: &[&str]) -> Vec<(usize, usize)> {
    const MAX_LINES: usize = 64;
    const LOOKAHEAD: usize = 8;
    const MIN_SIMILARITY: f32 = 0.55;
    if old.len() > MAX_LINES || new.len() > MAX_LINES {
        return Vec::new();
    }
    let mut pairs = Vec::new();
    let mut next = 0;
    for (i, a) in old.iter().enumerate() {
        let best = (next..new.len().min(next + LOOKAHEAD))
            .map(|j| (j, similarity(a, new[j])))
            .filter(|&(_, score)| score >= MIN_SIMILARITY)
            .max_by(|x, y| x.1.total_cmp(&y.1));
        if let Some((j, _)) = best {
            pairs.push((i, j));
            next = j + 1;
        }
    }
    pairs
}

/// Changed byte ranges of `old` and `new` (token LCS). Whitespace-only
/// differences between otherwise equal tokens still count. Very long lines are
/// marked as changed entirely.
pub fn word_diff(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    if old == new {
        return (Vec::new(), Vec::new());
    }
    let a = tokenize(old);
    let b = tokenize(new);
    if a.len() > WORD_DIFF_TOKEN_LIMIT || b.len() > WORD_DIFF_TOKEN_LIMIT {
        let whole = |s: &str| {
            if s.is_empty() {
                Vec::new()
            } else {
                std::iter::once(0..s.len()).collect()
            }
        };
        return (whole(old), whole(new));
    }
    let tok_a: Vec<&str> = a.iter().map(|r| &old[r.clone()]).collect();
    let tok_b: Vec<&str> = b.iter().map(|r| &new[r.clone()]).collect();
    // LCS table, (n+1)×(m+1).
    let (n, m) = (tok_a.len(), tok_b.len());
    let mut table = vec![0u16; (n + 1) * (m + 1)];
    let at = |i: usize, j: usize| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[at(i, j)] = if tok_a[i] == tok_b[j] {
                table[at(i + 1, j + 1)] + 1
            } else {
                table[at(i + 1, j)].max(table[at(i, j + 1)])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut changed_a = Vec::new();
    let mut changed_b = Vec::new();
    while i < n && j < m {
        if tok_a[i] == tok_b[j] {
            i += 1;
            j += 1;
        } else if table[at(i + 1, j)] >= table[at(i, j + 1)] {
            changed_a.push(a[i].clone());
            i += 1;
        } else {
            changed_b.push(b[j].clone());
            j += 1;
        }
    }
    changed_a.extend(a[i..].iter().cloned());
    changed_b.extend(b[j..].iter().cloned());
    (merge(old, changed_a), merge(new, changed_b))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `line` with its changed words between « and ».
    fn marked(line: &str, words: &[Range<usize>]) -> String {
        let mut line = line.to_string();
        for word in words.iter().rev() {
            line.insert(word.end, '»');
            line.insert(word.start, '«');
        }
        line
    }

    /// The rows of the inline layout as text: a line's numbers in both texts, its sign and what
    /// it says.
    fn inline(model: &DiffModel, open: bool) -> Vec<String> {
        let number = |row: Option<u32>| row.map(|row| (row + 1).to_string()).unwrap_or_default();
        let line = |line: &DiffLine| {
            let (sign, text) = match (line.kind, line.old_row, line.new_row) {
                (LineKind::Context, Some(old), Some(_)) => (" ", &model.old_lines[old as usize]),
                (LineKind::Deleted, Some(old), None) => ("-", &model.old_lines[old as usize]),
                (LineKind::Added, None, Some(new)) => ("+", &model.new_lines[new as usize]),
                _ => panic!("{line:?}"),
            };
            let (old, new) = (number(line.old_row), number(line.new_row));
            format!("{old}|{new}{sign}{}", marked(text, &line.words))
        };
        let rows = model.inline_rows(|_| open);
        let rows = rows.iter().map(|row| match row {
            InlineRow::HunkHeader(ix) => model.hunk_label(*ix),
            InlineRow::Fold { id, lines } => format!("{id}: {lines} lines"),
            InlineRow::Line(shown) => line(shown),
        });
        rows.collect()
    }

    /// The rows of the side-by-side layout as text.
    fn split(model: &DiffModel, open: bool) -> Vec<String> {
        let half = |half: &Option<Half>, lines: &[String]| {
            let Some(Half { row, kind, words }) = half else {
                return String::new();
            };
            let sign = match kind {
                LineKind::Context => " ",
                LineKind::Deleted => "-",
                LineKind::Added => "+",
            };
            format!("{}{sign}{}", row + 1, marked(&lines[*row as usize], words))
        };
        let rows = model.split_rows(|_| open);
        let rows = rows.iter().map(|row| match row {
            SplitRow::HunkHeader(ix) => model.hunk_label(*ix),
            SplitRow::Fold { id, lines } => format!("{id}: {lines} lines"),
            SplitRow::Pair { left, right, .. } => {
                let (left, right) = (half(left, &model.old_lines), half(right, &model.new_lines));
                format!("{left} ~ {right}")
            }
        });
        rows.collect()
    }

    /// Three lines stay around a change and longer runs fold, but for a run that would hide one
    /// line. A removed line has no number in the new text, an added one none in the old. Side by
    /// side the lines of a change stand in pairs, and the shorter side is filled. Texts that agree
    /// are shown whole.
    #[test]
    #[rustfmt::skip]
    fn a_diffs_rows_in_both_layouts() {
        let old = "a\nb\nc\nd\ne\nf\ncall(old)\nh\ni\nj\nk\nl\nm\nn\no\ngone\nq\nr\ns\nt\nu\n";
        let new = "a\nb\nc\nd\ne\nf\ncall(new)\nh\ni\nj\nk\nl\nm\nn\no\nq\nr\ns\nt\nu\n";
        for (old, new, open, inline_rows, split_rows) in [
            (old, new, false, &[
                "0: 3 lines", "4|4 d", "5|5 e", "6|6 f",
                "@@ −7,1 +7,1 @@", "7|-call(«old»)", "|7+call(«new»)",
                "8|8 h", "9|9 i", "10|10 j", "1: 2 lines", "13|13 m", "14|14 n", "15|15 o",
                "@@ −16,1 +15,0 @@", "16|-gone",
                "17|16 q", "18|17 r", "19|18 s", "2: 2 lines",
            ][..], &[
                "0: 3 lines", "4 d ~ 4 d", "5 e ~ 5 e", "6 f ~ 6 f",
                "@@ −7,1 +7,1 @@", "7-call(«old») ~ 7+call(«new»)",
                "8 h ~ 8 h", "9 i ~ 9 i", "10 j ~ 10 j", "1: 2 lines",
                "13 m ~ 13 m", "14 n ~ 14 n", "15 o ~ 15 o",
                "@@ −16,1 +15,0 @@", "16-gone ~ ",
                "17 q ~ 16 q", "18 r ~ 17 r", "19 s ~ 18 s", "2: 2 lines",
            ][..]),
            ("a\nb\nc\nd\ne\nx", "a\nb\nc\nd\ne\ny", true, &[
                "1|1 a", "2|2 b", "3|3 c", "4|4 d", "5|5 e", "@@ −6,1 +6,1 @@", "6|-x", "|6+y",
            ], &[
                "1 a ~ 1 a", "2 b ~ 2 b", "3 c ~ 3 c", "4 d ~ 4 d", "5 e ~ 5 e",
                "@@ −6,1 +6,1 @@", "6-x ~ 6+y",
            ]),
            ("a\nb\nc\nd\nx", "a\nb\nc\nd\ny\nz", false, &[
                "1|1 a", "2|2 b", "3|3 c", "4|4 d", "@@ −5,1 +5,2 @@", "5|-x", "|5+y", "|6+z",
            ], &[
                "1 a ~ 1 a", "2 b ~ 2 b", "3 c ~ 3 c", "4 d ~ 4 d",
                "@@ −5,1 +5,2 @@", "5-x ~ 5+y", " ~ 6+z",
            ]),
            ("a\nb\nc\nd\ne\n", "a\nb\nc\nd\ne\n", false,
                &["1|1 a", "2|2 b", "3|3 c", "4|4 d", "5|5 e"],
                &["1 a ~ 1 a", "2 b ~ 2 b", "3 c ~ 3 c", "4 d ~ 4 d", "5 e ~ 5 e"]),
            ("", "x", false, &["@@ −0,0 +1,1 @@", "|1+x"], &["@@ −0,0 +1,1 @@", " ~ 1+x"]),
        ] {
            let model = DiffModel::new(old, new);
            assert_eq!(inline(&model, open), inline_rows);
            assert_eq!(split(&model, open), split_rows);
        }
        assert_eq!(DiffModel::new(old, new).stats(), (1, 2));
    }

    /// An edited line is compared with the new line most like it, and only what changed in it is
    /// marked, changed words side by side as one. A line like none of the new ones has no marks.
    #[test]
    #[rustfmt::skip]
    fn the_words_that_changed_are_marked() {
        for (old, new) in [
            ("foo(«bar»)", "foo(«baz»)"),
            ("let «a» = b;", "let «x y »= b;"),
            ("Self { style }", "Self { style«, animation: CaretAnimation::default() »}"),
            ("let origin = caret.to;", "// 70 ms ease-out glide between positions.\n\
                let glide = self.animation.progress();\n\
                let origin = caret.«from.lerp(caret.»to«, ease_out_cubic(glide))»;"),
            ("alpha beta", "gamma delta"),
        ] {
            let plain = |text: &str| text.replace(['«', '»'], "");
            let model = DiffModel::new(&plain(old), &plain(new));
            let lines = |lines: &[String], words: &[Vec<Range<usize>>]| {
                let lines = lines.iter().zip(words);
                lines.map(|(line, words)| marked(line, words)).collect::<Vec<_>>().join("\n")
            };
            assert_eq!(lines(&model.old_lines, &model.old_words), old);
            assert_eq!(lines(&model.new_lines, &model.new_words), new);
        }
    }

    #[test]
    fn rows_map_between_the_sides() {
        // `b` became two lines: the hunk is old 1..2 ↔ new 1..3.
        let model = DiffModel::new("a\nb\nc\nd\ne\n", "a\nX\nY\nc\nd\ne\n");
        // Above the hunk rows stay; below it they shift by the added line.
        assert_eq!(model.new_row_at(0.), 0.);
        assert_eq!(model.new_row_at(3.), 4.);
        assert_eq!(model.old_row_at(4.), 3.);
        // Inside the hunk rows spread over the other side's block.
        assert_eq!(model.new_row_at(1.), 1.);
        assert_eq!(model.new_row_at(1.5), 2.);
        assert_eq!(model.old_row_at(2.), 1.5);
        // No change: the identity.
        let same = DiffModel::new("a\nb\n", "a\nb\n");
        assert_eq!(same.new_row_at(1.25), 1.25);
    }

    /// Reverting a hunk in an editor's text puts its old lines back, with the editor's line
    /// breaks, and touches no other hunk; whatever the texts hold.
    #[test]
    #[rustfmt::skip]
    fn reverting_a_hunk_gives_back_the_old_lines() {
        for (old, new, reverted) in [
            ("1\n2\n3\n", "X\n2\nY\n", &["1\n2\nY\n", "X\n2\n3\n"][..]),
            ("1\n2\n3\n", "1\n2\nX\n3\n", &["1\n2\n3\n"]),
            ("1\n2\n3\n", "1\n3\n", &["1\n2\n3\n"]),
            ("a\r\nb\r\n", "a\nB\n", &["a\nb\n"]),
            // An end without a line break: an added line goes whole, a changed one stays without.
            ("a\nb\n", "a\nb\nc", &["a\nb\n"]),
            ("a\nb\n", "a\nB", &["a\nb"]),
            ("", "", &[]),
            ("", "x", &[""]),
            ("x", "", &["x"]),
            ("\n\n\n", "", &["\n\n\n"]),
            ("a\rb\rc", "a\rB\rc", &["a\rb\rc"]),
            ("\u{feff}é\u{301}\t🌍\n", "e\u{301}\t🌍 \n", &["\u{feff}é\u{301}\t🌍\n"]),
        ] {
            let model = DiffModel::new(old, new);
            let hunks = 0..model.hunks().len();
            let after: Vec<String> = hunks.map(|ix| {
                let (lines, theirs) = model.hunk_revert(ix).expect("a hunk");
                let mut text = new.to_string();
                text.replace_range(lines, &theirs);
                text
            }).collect();
            assert_eq!(after, reverted, "{old:?}, {new:?}");
        }
    }
}
