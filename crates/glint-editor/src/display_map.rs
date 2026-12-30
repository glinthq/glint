//! The editor's display: five layers between the buffer and the screen, from the buffer up:
//!
//! 1. **inlays** ([`InlayMap`]): text shown inside a line that is not in the file;
//! 2. **folds** ([`FoldMap`]): rows hidden behind a header row;
//! 3. **wrap** ([`WrapMap`]): a visible row takes one display row per soft-wrapped
//!    segment, its inlays counted;
//! 4. **line-end notes** (`LineAnnotation`): drawn after a row's last segment, they take no room:
//!    they never move text, never wrap and never widen the scroll width ([`place_note`]);
//! 5. **blocks** ([`BlockMap`]): rows between lines that hold an element.
//!
//! [`DisplayMap`] holds them and converts buffer offsets to display points and back
//! through all of them. Each layer follows an edit through the buffer's change set, as
//! folds always did, and [`DisplayMap::apply_edit`] says which display rows changed.
//!
//! A [`Fold`] hides rows `start_row + 1 ..= end_row` behind its header row `start_row`
//! (which shows a `…` chip). Folds are disjoint and sorted; a fold that contains others
//! absorbs them. Folds are anchored to byte offsets so they follow edits made elsewhere,
//! and an edit inside a hidden region unfolds it. Every query is `O(log folds)`.
//!
//! A [`WrapMap`] adds the third layer: with soft wrap on, a visible buffer row takes one
//! display row per wrapped segment. Its queries take the [`FoldMap`] and combine both.

mod blocks;
mod inlays;

pub use blocks::{Block, BlockId, BlockMap, BlockPlacement, BlockProps, BlockRow, RenderBlock};
use glint_platform::num::{saturate, signed_diff};
pub use inlays::{Inlay, InlayKind, InlayMap, InlaySide, InlayStyle, RowInlay};

use std::cell::RefCell;
use std::ops::{Range, RangeInclusive};

use glint_text::{Bias, ChangeSet, Rope, RopeExt};
use unicode_segmentation::UnicodeSegmentation;

use crate::layout::{MAX_RENDERED_LINE_BYTES, row_text};

/// One folded region.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fold {
    /// The row that stays visible.
    pub start_row: usize,
    /// The last hidden row (`> start_row`).
    pub end_row: usize,
    /// Byte offset where the hidden text starts (end of the header line).
    hidden_start: usize,
    /// Byte offset where the hidden text ends (end of `end_row`).
    hidden_end: usize,
}

impl Fold {
    fn new(start_row: usize, end_row: usize, rope: &Rope) -> Self {
        Self {
            start_row,
            end_row,
            hidden_start: rope.line_end(start_row),
            hidden_end: rope.line_end(end_row),
        }
    }

    /// Number of hidden rows.
    pub fn hidden_rows(&self) -> usize {
        self.end_row - self.start_row
    }

    /// The hidden rows.
    pub fn hidden(&self) -> RangeInclusive<usize> {
        self.start_row + 1..=self.end_row
    }

    /// The byte range of the hidden text (from the end of the header line).
    pub fn hidden_bytes(&self) -> std::ops::Range<usize> {
        self.hidden_start..self.hidden_end
    }
}

/// The folds of one editor view.
#[derive(Clone, Debug, Default)]
pub struct FoldMap {
    folds: Vec<Fold>,
    /// `hidden_before[i]` = rows hidden by `folds[..i]`; one longer than `folds`.
    hidden_before: Vec<usize>,
    /// Bumped on every change (cache key for derived data such as scrollbar markers).
    generation: u64,
}

impl FoldMap {
    /// No folds.
    pub fn new() -> Self {
        Self {
            folds: Vec::new(),
            hidden_before: vec![0],
            generation: 0,
        }
    }

    /// Whether nothing is folded.
    pub fn is_empty(&self) -> bool {
        self.folds.is_empty()
    }

    /// The folds in document order.
    pub fn folds(&self) -> &[Fold] {
        &self.folds
    }

    /// Total hidden rows.
    pub fn hidden_rows(&self) -> usize {
        self.hidden_before.last().copied().unwrap_or(0)
    }

    /// Number of display rows for a buffer with `line_count` rows.
    pub fn display_row_count(&self, line_count: usize) -> usize {
        line_count.saturating_sub(self.hidden_rows()).max(1)
    }

    /// A counter that changes whenever the folds change.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn rebuild(&mut self) {
        self.generation += 1;
        self.folds
            .sort_by_key(|f| (f.start_row, std::cmp::Reverse(f.end_row)));
        // Drop folds nested in (or overlapping) an earlier one.
        let mut kept: Vec<Fold> = Vec::with_capacity(self.folds.len());
        for fold in self.folds.drain(..) {
            match kept.last() {
                Some(last) if fold.start_row <= last.end_row => {}
                _ => kept.push(fold),
            }
        }
        self.folds = kept;
        self.hidden_before.clear();
        self.hidden_before.push(0);
        let mut total = 0;
        for fold in &self.folds {
            total += fold.hidden_rows();
            self.hidden_before.push(total);
        }
    }

    /// Folds rows `start_row + 1 ..= end_row`. Folds inside the new one are absorbed.
    /// Returns `false` (and changes nothing) when the range is empty or its header row is
    /// already hidden.
    pub fn fold(&mut self, start_row: usize, end_row: usize, rope: &Rope) -> bool {
        let last = rope.line_count().saturating_sub(1);
        let end_row = end_row.min(last);
        if end_row <= start_row || self.is_hidden(start_row) {
            return false;
        }
        if self
            .folds
            .iter()
            .any(|f| f.start_row == start_row && f.end_row >= end_row)
        {
            return false;
        }
        self.folds
            .retain(|f| !(f.start_row >= start_row && f.start_row <= end_row));
        self.folds.push(Fold::new(start_row, end_row, rope));
        self.rebuild();
        true
    }

    /// Removes the fold whose header is `row`. Returns whether one was removed.
    pub fn unfold_row(&mut self, row: usize) -> bool {
        let before = self.folds.len();
        self.folds.retain(|f| f.start_row != row);
        let changed = self.folds.len() != before;
        if changed {
            self.rebuild();
        }
        changed
    }

    /// Removes the fold containing `row` (as header or hidden row).
    pub fn unfold_containing(&mut self, row: usize) -> bool {
        let before = self.folds.len();
        self.folds
            .retain(|f| !(f.start_row <= row && row <= f.end_row));
        let changed = self.folds.len() != before;
        if changed {
            self.rebuild();
        }
        changed
    }

    /// Removes every fold that hides `row` (header rows stay folded).
    pub fn reveal_row(&mut self, row: usize) -> bool {
        let before = self.folds.len();
        self.folds.retain(|f| !f.hidden().contains(&row));
        let changed = self.folds.len() != before;
        if changed {
            self.rebuild();
        }
        changed
    }

    /// Removes every fold.
    pub fn clear(&mut self) -> bool {
        let changed = !self.folds.is_empty();
        self.folds.clear();
        self.rebuild();
        changed
    }

    /// The fold whose header is `row`.
    pub fn fold_at(&self, row: usize) -> Option<&Fold> {
        let i = self.folds.partition_point(|f| f.start_row < row);
        self.folds.get(i).filter(|f| f.start_row == row)
    }

    /// Whether `row` is hidden by a fold.
    pub fn is_hidden(&self, row: usize) -> bool {
        let k = self.folds.partition_point(|f| f.start_row < row);
        k > 0 && row <= self.folds[k - 1].end_row
    }

    /// The display row of buffer `row` (a hidden row maps to its fold's header).
    pub fn to_display(&self, row: usize) -> usize {
        let k = self.folds.partition_point(|f| f.start_row < row);
        if k > 0 && row <= self.folds[k - 1].end_row {
            let fold = &self.folds[k - 1];
            return fold.start_row - self.hidden_before[k - 1];
        }
        row - self.hidden_before[k]
    }

    /// The buffer row shown at display row `display_row`.
    pub fn to_buffer(&self, display_row: usize) -> usize {
        // Folds whose header is displayed above `display_row` hide rows before it.
        let (mut lo, mut hi) = (0, self.folds.len());
        while lo < hi {
            let mid = (lo + hi) / 2;
            let header = self.folds[mid].start_row - self.hidden_before[mid];
            if header < display_row {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        display_row + self.hidden_before[lo]
    }

    /// The buffer row displayed after `row` (skipping the rows a fold at `row` hides).
    pub fn next_row(&self, row: usize) -> usize {
        match self.fold_at(row) {
            Some(fold) => fold.end_row + 1,
            None => row + 1,
        }
    }

    /// Maps the folds through an edit. `changes` is in the coordinates of the text before
    /// the edit, `rope` is the text after it. Folds whose hidden text was edited unfold.
    /// Returns whether anything changed.
    pub fn map_through(&mut self, changes: &ChangeSet, rope: &Rope) -> bool {
        if self.folds.is_empty() || changes.is_empty() {
            return false;
        }
        let before = self.folds.clone();
        self.folds.retain_mut(|fold| {
            let touched = changes.edits().iter().any(|e| {
                let r = &e.range;
                if r.is_empty() {
                    fold.hidden_start < r.start && r.start < fold.hidden_end
                } else {
                    // A deletion from the end of the last hidden row takes its line break:
                    // the row after the fold would join a hidden row and go out of sight.
                    r.start <= fold.hidden_end && r.end > fold.hidden_start
                }
            });
            if touched {
                return false;
            }
            // The hidden text always starts at the end of the header line: text typed (or
            // deleted) at the end of the header stays visible on the header.
            let header = rope.row_of(changes.map_offset(fold.hidden_start, Bias::Left));
            fold.hidden_start = rope.line_end(header);
            // Text inserted at the end of the last hidden row stays on that row; what follows
            // a line break in it is a row of its own after the fold, in sight. The hidden text
            // ends where its last row ends, as it starts where the header ends.
            fold.start_row = header;
            fold.end_row = rope.row_of(changes.map_offset(fold.hidden_end, Bias::Left));
            fold.hidden_end = rope.line_end(fold.end_row);
            fold.end_row > fold.start_row
        });
        self.rebuild();
        self.folds != before
    }
}

// ---- The stack --------------------------------------------------------------------------

/// A place on the screen: a display row (blocks counted) and a display byte index in
/// that row's text (tabs expanded, inlays put in), from the start of its segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DisplayPoint {
    /// Display row.
    pub row: usize,
    /// Display byte index from the start of the row's segment.
    pub column: usize,
}

/// What one display row shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayRow {
    /// Segment `segment` (0 = first) of buffer row `row`.
    Text {
        /// Buffer row.
        row: usize,
        /// Wrapped segment of it.
        segment: usize,
    },
    /// Row `line` (from 0) of a block.
    Block {
        /// Which block.
        id: BlockId,
        /// Its row, from 0.
        line: u32,
    },
}

/// The five display layers of one editor view (see the module docs).
#[derive(Debug, Default)]
pub struct DisplayMap {
    /// Layer 1: text inside lines.
    pub inlays: InlayMap,
    /// Layer 2: folded rows.
    pub folds: FoldMap,
    /// Layer 3: soft wrap.
    pub wraps: WrapMap,
    /// Layer 5: rows between lines.
    pub blocks: BlockMap,
}

impl DisplayMap {
    /// No inlays, folds, wrapping or blocks.
    pub fn new() -> Self {
        Self {
            folds: FoldMap::new(),
            ..Self::default()
        }
    }

    /// The text row (wrap layer, no blocks) of the first segment of buffer `row`.
    pub fn text_row(&self, row: usize) -> usize {
        self.wraps.to_display(&self.folds, row)
    }

    /// Number of display rows of a buffer with `line_count` rows.
    pub fn row_count(&self, line_count: usize) -> usize {
        self.wraps.display_row_count(&self.folds, line_count)
            + self.blocks.rows(&self.folds, &self.wraps)
    }

    /// The display row of the first segment of buffer `row` (a hidden row: its fold's
    /// header).
    pub fn row_to_display(&self, row: usize) -> usize {
        self.blocks
            .to_display(&self.folds, &self.wraps, self.text_row(row))
    }

    /// What display row `display` shows (past the end: the last text row).
    pub fn row_at(&self, display: usize) -> DisplayRow {
        match self.blocks.at(&self.folds, &self.wraps, display) {
            BlockRow::Text(text) => {
                let (row, segment) = self.wraps.to_buffer(&self.folds, text);
                DisplayRow::Text { row, segment }
            }
            BlockRow::Block { id, line } => DisplayRow::Block { id, line },
        }
    }

    /// The display point of buffer `offset` (in a hidden row: the end of its fold's
    /// header). A wrap boundary belongs to the next segment.
    pub fn to_display(&self, rope: &Rope, offset: usize, tab_size: usize) -> DisplayPoint {
        let offset = rope.clip_offset(offset.min(rope.len()), Bias::Left);
        let mut row = rope.row_of(offset);
        let mut offset = offset;
        if self.folds.is_hidden(row) {
            row = self.folds.to_buffer(self.folds.to_display(row));
            offset = rope.line_end(row);
        }
        let column = offset - rope.line_start(row);
        let segment = if self.wraps.is_active() {
            self.wraps.segment_of(row, column, false)
        } else {
            0
        };
        let text = row_text(
            rope,
            row,
            tab_size,
            &self.inlays.row(rope, row, MAX_RENDERED_LINE_BYTES),
        );
        let column = column.min(text.buffer_len);
        let start = match segment {
            0 => 0,
            k => text.tabs.group_start(self.wraps.row(row).0[k - 1] as usize),
        };
        let display =
            self.blocks
                .to_display(&self.folds, &self.wraps, self.text_row(row) + segment);
        DisplayPoint {
            row: display,
            column: text.tabs.to_display(column) - start,
        }
    }

    /// The buffer offset at display `point`. Inside an inlay: its offset. Inside an
    /// expanded tab: its start with [`Bias::Left`], its end with [`Bias::Right`]. Past a
    /// segment's end: that end. On a block's row: the end of the text above it with
    /// `Left`, the start of the text below it with `Right`.
    pub fn to_buffer(
        &self,
        rope: &Rope,
        point: DisplayPoint,
        bias: Bias,
        tab_size: usize,
    ) -> usize {
        let (row, segment) = match self.row_at(point.row) {
            DisplayRow::Text { row, segment } => (row, segment),
            DisplayRow::Block { .. } => {
                // The nearest text row on the bias's side.
                let mut d = point.row;
                let total = self.row_count(rope.line_count());
                loop {
                    let next = match bias {
                        Bias::Left if d == 0 => break,
                        Bias::Left => d - 1,
                        Bias::Right if d + 1 >= total => break,
                        Bias::Right => d + 1,
                    };
                    d = next;
                    if let DisplayRow::Text { row, segment } = self.row_at(d) {
                        let line = rope.line_range(row);
                        return match bias {
                            Bias::Left => {
                                let (breaks, _) = self.wraps.row(row);
                                breaks
                                    .get(segment)
                                    .map_or(line.end, |&b| line.start + b as usize)
                            }
                            Bias::Right => {
                                let (breaks, _) = self.wraps.row(row);
                                match segment {
                                    0 => line.start,
                                    k => line.start + breaks[k - 1] as usize,
                                }
                            }
                        };
                    }
                }
                return match bias {
                    Bias::Left => 0,
                    Bias::Right => rope.len(),
                };
            }
        };
        let line = rope.line_range(row);
        let text = row_text(
            rope,
            row,
            tab_size,
            &self.inlays.row(rope, row, MAX_RENDERED_LINE_BYTES),
        );
        let (breaks, _) = self.wraps.row(row);
        let seg_start = match segment {
            0 => 0,
            k => breaks[k - 1] as usize,
        };
        let seg_end = breaks.get(segment).map_or(line.len(), |&b| b as usize);
        let display = text.tabs.group_start(seg_start) + point.column;
        let column = text
            .tabs
            .to_buffer_biased(display, bias == Bias::Left)
            .min(text.buffer_len)
            .clamp(seg_start, seg_end.max(seg_start));
        rope.clip_offset(line.start + column, Bias::Left)
    }

    /// Replaces the inlays of `kind` with `inlays` for `rope` (the text the map
    /// describes) and re-wraps the rows they touch. Returns the buffer rows whose inlays
    /// changed.
    pub fn replace_inlays(
        &mut self,
        kind: InlayKind,
        inlays: Vec<Inlay>,
        rope: &Rope,
    ) -> Vec<usize> {
        let rows = self.inlays.replace(kind, inlays, rope);
        if !rows.is_empty() && self.wraps.describes(rope) {
            self.wraps.refresh_rows(&rows, &self.inlays);
        }
        rows
    }

    /// Follows a batch of edits through the inlays, the folds and the blocks: `rope` is the
    /// text after the last one. Returns whether a fold moved or opened. The wraps follow on
    /// their own ([`WrapMap::apply_changes`]): they may be those of a newer text already.
    pub fn follow(&mut self, changes: &[ChangeSet], rope: &Rope) -> bool {
        // Folds find their rows in the text after the edit, and only the text after the whole
        // batch is at hand (a snippet item is two change sets: the word goes, the snippet
        // comes). So they follow the batch as one change.
        let whole = changes
            .iter()
            .skip(1)
            .fold(changes.first().cloned(), |whole, next| {
                whole.map(|whole| whole.compose(next))
            });
        let folds_changed = whole.is_some_and(|whole| self.folds.map_through(&whole, rope));
        for change in changes {
            self.inlays.map_through(change);
            self.blocks.map_offsets(change);
        }
        self.blocks.settle(rope);
        folds_changed
    }

    /// Follows one edit of the text through every layer: `changes` in the coordinates of
    /// the text before it, `rope` the text after it (which the wrap layer must describe
    /// before it, as [`WrapMap::apply_changes`] asks). Returns the display rows, in the
    /// new display, whose content changed, as ascending ranges; rows below them that only
    /// moved are not in them.
    pub fn apply_edit(&mut self, changes: &ChangeSet, rope: &Rope) -> Vec<Range<usize>> {
        if changes.is_empty() {
            return Vec::new();
        }
        self.follow(std::slice::from_ref(changes), rope);
        if !self.wraps.apply_changes(changes, &self.inlays) {
            self.wraps.rebuild(rope, &self.inlays);
        }
        // The buffer rows each edit wrote, in the new text.
        let mut rows: Vec<(usize, usize)> = changes
            .new_ranges()
            .map(|r| {
                (
                    rope.row_of(r.start.min(rope.len())),
                    rope.row_of(r.end.min(rope.len())),
                )
            })
            .collect();
        rows.dedup();
        let mut out: Vec<Range<usize>> = Vec::with_capacity(rows.len());
        for (first, last) in rows {
            let start = self.row_to_display(first);
            // The rows of the last buffer row, its blocks below included, end where the
            // next visible row starts.
            let next = self.folds.next_row(last);
            let end = if next < rope.line_count() {
                self.row_to_display(next)
            } else {
                self.row_count(rope.line_count())
            };
            let range = start..end.max(start + 1);
            match out.last_mut() {
                Some(prev) if range.start <= prev.end => prev.end = prev.end.max(range.end),
                _ => out.push(range),
            }
        }
        out
    }
}

/// Where a line-end note goes (layer 4): it starts `gap` after `line_end`, the x where the row's
/// last segment (and fold chip) ends, and is cut at `right`, the editor's right edge. Returns its x
/// and the width it may take (`None`: no room left). The note takes no room of its own: nothing
/// here feeds the wrap, the text or the scroll width.
pub fn place_note(line_end: f32, gap: f32, width: f32, right: f32) -> Option<(f32, f32)> {
    let x = line_end + gap;
    if x >= right {
        return None;
    }
    Some((x, width.min(right - x)))
}

// ---- Soft wrap ------------------------------------------------------------------------

/// What a [`WrapMap`] breaks rows for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WrapConfig {
    /// Display columns per screen row (at least 1).
    pub width: usize,
    /// Tab width in columns.
    pub tab_size: usize,
}

/// The soft breaks of one buffer row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowWrap {
    /// Byte columns (from the line start) where the continuation rows start, ascending.
    pub breaks: Box<[u32]>,
    /// Indentation of the continuation rows, in display columns.
    pub indent: u32,
}

/// Soft wrap of every buffer row: the second layer of the display map, under the folds.
/// A visible buffer row takes `1 + breaks` display rows.
///
/// Breaks are computed in display columns (tabs expanded at their place in the whole
/// line, wide characters count 2), like VS Code's monospace line breaker: after
/// whitespace and closing punctuation, before opening brackets, around CJK ideographs,
/// and inside a word only when the word alone is longer than the row. Continuation rows
/// keep the line's indentation when a character still fits after it. Only the rendered
/// prefix of a row ([`MAX_RENDERED_LINE_BYTES`]) wraps; the rest stays cut, as without
/// wrapping.
///
/// Queries are `O(log rows)` through a Fenwick tree of continuation rows per buffer row,
/// plus `O(log folds)` with folds (their sums are cached per fold and wrap generation).
/// An edit re-breaks only the rows it touched; a new width re-breaks only the rows wider
/// than it (every row's display width is kept for that).
#[derive(Debug)]
pub struct WrapMap {
    config: Option<WrapConfig>,
    /// The text the breaks describe (a cheap clone; edits are replayed on it to learn
    /// which old rows they replaced).
    rope: Rope,
    /// Display width of each row's rendered prefix (depends on the tab size only).
    widths: Vec<u32>,
    rows: Vec<RowWrap>,
    /// Fenwick tree over `rows[i].breaks.len()`, 1-based (`tree[0]` is unused).
    tree: Vec<usize>,
    /// Continuation rows in total.
    extra: usize,
    generation: u64,
    /// Display rows the folds hide (continuation rows included), rebuilt lazily when the
    /// folds or the breaks change.
    fold_sums: RefCell<FoldSums>,
}

#[derive(Debug, Default)]
struct FoldSums {
    /// `(fold generation, wrap generation)` the sums were computed for.
    key: Option<(u64, u64)>,
    /// Display rows hidden by `folds[..i]`; one longer than the folds.
    hidden_before: Vec<usize>,
    /// Last display row of each fold's header row.
    header_end: Vec<usize>,
}

impl Default for WrapMap {
    fn default() -> Self {
        Self::new()
    }
}

impl WrapMap {
    /// Wrapping off.
    pub fn new() -> Self {
        Self {
            config: None,
            rope: Rope::new(),
            widths: Vec::new(),
            rows: Vec::new(),
            tree: vec![0],
            extra: 0,
            generation: 0,
            fold_sums: RefCell::default(),
        }
    }

    /// Whether rows wrap.
    pub fn is_active(&self) -> bool {
        self.config.is_some()
    }

    /// The configuration in use (`None` when off).
    pub fn config(&self) -> Option<WrapConfig> {
        self.config
    }

    /// A counter that changes whenever the breaks change.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether the map was computed for a text of the shape of `rope` (same length and
    /// line count: a cheap check that catches a text replaced without an edit).
    pub fn describes(&self, rope: &Rope) -> bool {
        self.rope.len() == rope.len() && self.rows.len() == rope.line_count()
    }

    /// Turns wrapping on with `config` (or off with `None`) for `rope` with `inlays`, which
    /// take room in their rows. Returns whether the breaks changed. Reuses the row widths
    /// when only the width changed.
    pub fn set_config(
        &mut self,
        config: Option<WrapConfig>,
        rope: &Rope,
        inlays: &InlayMap,
    ) -> bool {
        let Some(config) = config else {
            if self.config.is_none() {
                return false;
            }
            let generation = self.generation + 1;
            *self = Self::new();
            self.generation = generation;
            return true;
        };
        let config = WrapConfig {
            width: config.width.max(1),
            tab_size: config.tab_size.max(1),
        };
        let same_text = self.config.is_some() && self.describes(rope);
        if same_text && self.config == Some(config) {
            return false;
        }
        let measured = same_text && self.config.is_some_and(|c| c.tab_size == config.tab_size);
        self.compute(config, rope, measured, inlays);
        true
    }

    /// Recomputes everything for a text that changed wholesale (load, reload).
    pub fn rebuild(&mut self, rope: &Rope, inlays: &InlayMap) {
        if let Some(config) = self.config {
            self.compute(config, rope, false, inlays);
        }
    }

    fn compute(&mut self, config: WrapConfig, rope: &Rope, measured: bool, inlays: &InlayMap) {
        self.config = Some(config);
        let mut scratch = String::new();
        if !measured {
            self.rope = rope.clone();
            self.widths = (0..rope.line_count())
                .map(|row| measure_row(rope, row, config.tab_size, inlays, &mut scratch))
                .collect();
        }
        let rope = &self.rope;
        self.rows = self
            .widths
            .iter()
            .enumerate()
            .map(|(row, &width)| {
                if width as usize <= config.width {
                    RowWrap::default()
                } else {
                    wrap_row(rope, row, config, inlays, &mut scratch)
                }
            })
            .collect();
        self.build_tree();
        self.generation += 1;
    }

    /// Follows one change set applied to the text this map describes: re-breaks the rows
    /// it touched and shifts the others. `inlays` are already mapped through it. Returns
    /// `false` when the change set does not fit that text (the caller then calls
    /// [`Self::rebuild`]).
    pub fn apply_changes(&mut self, changes: &ChangeSet, inlays: &InlayMap) -> bool {
        let Some(config) = self.config else {
            return true;
        };
        if changes.is_empty() {
            return true;
        }
        if changes.validate(&self.rope).is_err() || self.rows.len() != self.rope.line_count() {
            return false;
        }
        // Rows each edit spans before and after, merged where edits share a row.
        let old_rows: Vec<(usize, usize)> = changes
            .edits()
            .iter()
            .map(|e| {
                (
                    self.rope.row_of(e.range.start),
                    self.rope.row_of(e.range.end),
                )
            })
            .collect();
        let mut rope = self.rope.clone();
        changes.apply(&mut rope);
        let mut groups: Vec<[usize; 4]> = Vec::new();
        for ((old_start, old_end), new) in old_rows.into_iter().zip(changes.new_ranges()) {
            let (new_start, new_end) = (rope.row_of(new.start), rope.row_of(new.end));
            match groups.last_mut() {
                Some(g) if old_start <= g[1] => {
                    g[1] = g[1].max(old_end);
                    g[3] = g[3].max(new_end);
                }
                _ => groups.push([old_start, old_end, new_start, new_end]),
            }
        }
        let reshaped = groups.iter().any(|g| g[1] - g[0] != g[3] - g[2]);
        let mut scratch = String::new();
        // Back to front, so the row indices of earlier groups stay valid.
        for &[old_start, old_end, new_start, new_end] in groups.iter().rev() {
            let old_end = old_end.min(self.rows.len().saturating_sub(1));
            let mut widths = Vec::with_capacity(new_end + 1 - new_start);
            let mut rows = Vec::with_capacity(new_end + 1 - new_start);
            for row in new_start..=new_end {
                let width = measure_row(&rope, row, config.tab_size, inlays, &mut scratch);
                widths.push(width);
                rows.push(if width as usize <= config.width {
                    RowWrap::default()
                } else {
                    wrap_row(&rope, row, config, inlays, &mut scratch)
                });
            }
            if !reshaped {
                for (i, new) in rows.iter().enumerate() {
                    let old = self.rows[old_start + i].breaks.len();
                    let delta = signed_diff(new.breaks.len(), old);
                    if delta != 0 {
                        self.tree_add(old_start + i, delta);
                    }
                }
            }
            self.widths.splice(old_start..=old_end, widths);
            self.rows.splice(old_start..=old_end, rows);
        }
        if reshaped {
            self.build_tree();
        }
        self.rope = rope;
        self.generation += 1;
        true
    }

    /// Takes `rope` as the described text after edits were applied (shares its storage).
    pub fn adopt(&mut self, rope: &Rope) {
        if self.describes(rope) {
            self.rope = rope.clone();
        }
    }

    /// Re-breaks buffer `rows` of the described text (their inlays changed). Returns
    /// whether any row's breaks changed.
    pub fn refresh_rows(&mut self, rows: &[usize], inlays: &InlayMap) -> bool {
        let Some(config) = self.config else {
            return false;
        };
        let mut scratch = String::new();
        let mut changed = false;
        for &row in rows {
            if row >= self.rows.len() {
                continue;
            }
            let width = measure_row(&self.rope, row, config.tab_size, inlays, &mut scratch);
            let wrap = if width as usize <= config.width {
                RowWrap::default()
            } else {
                wrap_row(&self.rope, row, config, inlays, &mut scratch)
            };
            self.widths[row] = width;
            if wrap != self.rows[row] {
                let delta = signed_diff(wrap.breaks.len(), self.rows[row].breaks.len());
                if delta != 0 {
                    self.tree_add(row, delta);
                }
                self.rows[row] = wrap;
                changed = true;
            }
        }
        if changed {
            self.generation += 1;
            self.fold_sums.borrow_mut().key = None;
        }
        changed
    }

    /// The breaks of `row` (byte columns where continuation rows start) and the indent of
    /// its continuation rows in display columns.
    pub fn row(&self, row: usize) -> (&[u32], usize) {
        match self.rows.get(row) {
            Some(wrap) => (&wrap.breaks, wrap.indent as usize),
            None => (&[], 0),
        }
    }

    /// Continuation rows of `row`.
    pub fn row_extra(&self, row: usize) -> usize {
        self.rows.get(row).map_or(0, |w| w.breaks.len())
    }

    /// The segment of `row` that shows byte column `column`: a wrap boundary belongs to
    /// the next segment, or with `upstream` to the end of the previous one.
    pub fn segment_of(&self, row: usize, column: usize, upstream: bool) -> usize {
        let (breaks, _) = self.row(row);
        let k = breaks.partition_point(|&b| b as usize <= column);
        if upstream && k > 0 && breaks[k - 1] as usize == column {
            k - 1
        } else {
            k
        }
    }

    /// Number of display rows for a buffer with `line_count` rows and `folds`.
    pub fn display_row_count(&self, folds: &FoldMap, line_count: usize) -> usize {
        if !self.is_active() {
            return folds.display_row_count(line_count);
        }
        let hidden = if folds.is_empty() {
            0
        } else {
            self.with_fold_sums(folds, |s| s.hidden_before.last().copied().unwrap_or(0))
        };
        (self.rows.len() + self.extra).saturating_sub(hidden).max(1)
    }

    /// The first display row of buffer `row` (a hidden row maps to its fold's header).
    pub fn to_display(&self, folds: &FoldMap, row: usize) -> usize {
        if !self.is_active() {
            return folds.to_display(row);
        }
        if folds.is_empty() {
            return self.unfolded(row);
        }
        let list = folds.folds();
        let mut k = list.partition_point(|f| f.start_row < row);
        let mut row = row;
        if k > 0 && row <= list[k - 1].end_row {
            k -= 1;
            row = list[k].start_row;
        }
        let hidden = self.with_fold_sums(folds, |s| s.hidden_before.get(k).copied().unwrap_or(0));
        self.unfolded(row).saturating_sub(hidden)
    }

    /// The buffer row shown at `display` and which of its segments (0 = first). Past the
    /// end: the last segment of the last visible row.
    pub fn to_buffer(&self, folds: &FoldMap, display: usize) -> (usize, usize) {
        if !self.is_active() {
            return (folds.to_buffer(display), 0);
        }
        let display = display.min(self.display_row_count(folds, 0) - 1);
        let unfolded = if folds.is_empty() {
            display
        } else {
            self.with_fold_sums(folds, |s| {
                // Folds whose header ends above `display` hide rows before it.
                let lo = s.header_end.partition_point(|&end| end < display);
                display + s.hidden_before.get(lo).copied().unwrap_or(0)
            })
        };
        self.locate(unfolded)
    }

    /// The display row of `row` without folds.
    fn unfolded(&self, row: usize) -> usize {
        let row = row.min(self.rows.len());
        row + self.prefix(row)
    }

    fn with_fold_sums<R>(&self, folds: &FoldMap, f: impl FnOnce(&FoldSums) -> R) -> R {
        let key = (folds.generation(), self.generation);
        let mut sums = self.fold_sums.borrow_mut();
        if sums.key != Some(key) {
            let sums = &mut *sums;
            sums.key = Some(key);
            sums.hidden_before.clear();
            sums.header_end.clear();
            sums.hidden_before.push(0);
            let mut hidden = 0;
            for fold in folds.folds() {
                let after_header = fold.start_row + 1;
                sums.header_end
                    .push(self.unfolded(after_header).saturating_sub(1 + hidden));
                hidden +=
                    fold.hidden_rows() + self.prefix(fold.end_row + 1) - self.prefix(after_header);
                sums.hidden_before.push(hidden);
            }
        }
        f(&sums)
    }

    fn build_tree(&mut self) {
        let n = self.rows.len();
        self.tree.clear();
        self.tree.resize(n + 1, 0);
        let mut total = 0;
        for i in 1..=n {
            let count = self.rows[i - 1].breaks.len();
            total += count;
            self.tree[i] += count;
            let parent = i + i.isolate_lowest_one();
            if parent <= n {
                let value = self.tree[i];
                self.tree[parent] += value;
            }
        }
        self.extra = total;
        self.fold_sums.borrow_mut().key = None;
    }

    fn tree_add(&mut self, row: usize, delta: isize) {
        let n = self.rows.len();
        let mut i = row + 1;
        while i <= n {
            self.tree[i] = self.tree[i].saturating_add_signed(delta);
            i += i.isolate_lowest_one();
        }
        self.extra = self.extra.saturating_add_signed(delta);
    }

    /// Continuation rows of `rows[..row]`.
    fn prefix(&self, row: usize) -> usize {
        let mut i = row.min(self.rows.len());
        let mut sum = 0;
        while i > 0 {
            sum += self.tree[i];
            i &= i - 1;
        }
        sum
    }

    /// The row and segment at unfolded display row `display` (clamped to the last).
    fn locate(&self, display: usize) -> (usize, usize) {
        let n = self.rows.len();
        if n == 0 {
            return (0, 0);
        }
        // Fenwick descent over row heights (1 + continuation rows).
        let (mut pos, mut rest) = (0, display);
        let mut step = 1 << (usize::BITS - 1 - n.leading_zeros());
        while step > 0 {
            let next = pos + step;
            if next <= n {
                let height = step + self.tree[next];
                if height <= rest {
                    pos = next;
                    rest -= height;
                }
            }
            step >>= 1;
        }
        if pos >= n {
            return (n - 1, self.rows[n - 1].breaks.len());
        }
        (pos, rest)
    }
}

/// The rendered prefix of `row` (as the layout cuts it), copied into `scratch` when the
/// rope stores it in pieces.
fn row_prefix<'a>(rope: &'a Rope, row: usize, scratch: &'a mut String) -> &'a str {
    let range = rope.line_range(row);
    let end = rope.clip_offset(
        range.start + range.len().min(MAX_RENDERED_LINE_BYTES),
        Bias::Left,
    );
    let slice = rope.slice(range.start..end);
    match slice.as_str() {
        Some(s) => s,
        None => {
            scratch.clear();
            for chunk in slice.chunks() {
                scratch.push_str(chunk);
            }
            scratch
        }
    }
}

fn measure_row(
    rope: &Rope,
    row: usize,
    tab_size: usize,
    inlays: &InlayMap,
    scratch: &mut String,
) -> u32 {
    let row_inlays = inlays.row(rope, row, MAX_RENDERED_LINE_BYTES);
    let line = row_prefix(rope, row, scratch);
    let width = if row_inlays.is_empty() {
        glint_text::chars::display_width(line, tab_size)
    } else {
        let mut combined = String::new();
        line_with_inlays(line, &row_inlays, &mut combined);
        glint_text::chars::display_width(&combined, tab_size)
    };
    saturate(width)
}

fn wrap_row(
    rope: &Rope,
    row: usize,
    config: WrapConfig,
    inlays: &InlayMap,
    scratch: &mut String,
) -> RowWrap {
    let row_inlays = inlays.row(rope, row, MAX_RENDERED_LINE_BYTES);
    let line = row_prefix(rope, row, scratch);
    if row_inlays.is_empty() {
        return compute_breaks(line, config.tab_size, config.width);
    }
    breaks_with_inlays(line, &row_inlays, config.tab_size, config.width)
}

/// Where one inlay's text went in a line with inlays put in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Inserted {
    /// Byte position in the combined line.
    pub at: usize,
    /// Byte length of the inlay's text.
    pub len: usize,
    /// Buffer column of the inlay.
    pub column: usize,
}

/// Writes `line` (a row's rendered prefix) into `out` with the text of `inlays` (sorted
/// by column, then side) put in at their columns. Returns where each one went.
pub(crate) fn line_with_inlays(line: &str, inlays: &[RowInlay], out: &mut String) -> Vec<Inserted> {
    out.clear();
    out.reserve(line.len() + inlays.iter().map(|i| i.text.len()).sum::<usize>());
    let mut inserted = Vec::with_capacity(inlays.len());
    let mut copied = 0;
    for inlay in inlays {
        let column = inlay.column.min(line.len());
        if !line.is_char_boundary(column) {
            continue;
        }
        out.push_str(&line[copied..column]);
        copied = column;
        inserted.push(Inserted {
            at: out.len(),
            len: inlay.text.len(),
            column,
        });
        out.push_str(&inlay.text);
    }
    out.push_str(&line[copied..]);
    inserted
}

/// Soft breaks of a row with inlays: the breaks of the combined line, as buffer columns.
/// A break inside an inlay, or between inlays of one column, moves before the first inlay
/// of that column: the inlays of a column always go to the screen row of the character
/// they stand before. A break that would leave inlays alone on the last row is dropped.
pub(crate) fn breaks_with_inlays(
    line: &str,
    inlays: &[RowInlay],
    tab_size: usize,
    width: usize,
) -> RowWrap {
    let mut combined = String::new();
    let inserted = line_with_inlays(line, inlays, &mut combined);
    let wrap = compute_breaks(&combined, tab_size, width);
    let mut breaks: Vec<u32> = Vec::with_capacity(wrap.breaks.len());
    for &b in wrap.breaks.iter() {
        let b = b as usize;
        // Text before `b` that is not inlay text.
        let mut shift = 0;
        let mut column = None;
        for ins in &inserted {
            if b < ins.at {
                break;
            }
            if b < ins.at + ins.len || b == ins.at {
                column = Some(ins.column);
                break;
            }
            shift += ins.len;
        }
        let column = column.unwrap_or(b - shift);
        let last = breaks.last().map_or(0, |&l| l as usize);
        if column > last && column < line.len() {
            breaks.push(saturate(column));
        }
    }
    RowWrap {
        indent: if breaks.is_empty() { 0 } else { wrap.indent },
        breaks: breaks.into_boxed_slice(),
    }
}

/// Line-breaking class of a character (VS Code's `wordWrapBreakBeforeCharacters` and
/// `wordWrapBreakAfterCharacters` defaults, CJK ideographs break anywhere).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BreakClass {
    None,
    Before,
    After,
    Ideographic,
}

fn break_class(ch: char) -> BreakClass {
    match ch {
        ' ' | '\t' | '}' | ')' | ']' | '?' | '|' | '/' | '&' | '.' | ',' | ';' => BreakClass::After,
        '(' | '[' | '{' | '+' => BreakClass::Before,
        c if c.is_ascii() => BreakClass::None,
        '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' => {
            BreakClass::Ideographic
        }
        '‘' | '“' | '〈' | '《' | '「' | '『' | '【' | '〔' | '（' | '［' | '｛' | '｢' | '£'
        | '¥' | '＄' | '￡' | '￥' | '＋' => BreakClass::Before,
        '¢'
        | '°'
        | '′'
        | '″'
        | '‰'
        | '℃'
        | '、'
        | '。'
        | '｡'
        | '､'
        | '￠'
        | '，'
        | '．'
        | '：'
        | '；'
        | '？'
        | '！'
        | '％'
        | '･'
        | 'ㇰ'..='ㇿ'
        | '々'
        | '〻'
        | 'ｧ'..='ｰ'
        | '”'
        | '〉'
        | '》'
        | '」'
        | '』'
        | '】'
        | '〕'
        | '）'
        | '］'
        | '｝'
        | '｣' => BreakClass::After,
        _ => BreakClass::None,
    }
}

/// Whether a row may break between a character of class `prev` and `ch` (never before
/// a space: spaces stay at the end of the row they follow).
fn can_break(prev: BreakClass, ch: char, class: BreakClass) -> bool {
    use BreakClass as C;
    ch != ' '
        && ((prev == C::After && class != C::After)
            || (prev != C::Before && class == C::Before)
            || (prev == C::Ideographic && class != C::After)
            || (class == C::Ideographic && prev != C::Before))
}

/// Soft breaks of one line (without its line break) at `width` display columns.
pub fn compute_breaks(line: &str, tab_size: usize, width: usize) -> RowWrap {
    let tab = tab_size.max(1);
    let width = width.max(1);
    // Continuation rows keep the line's indentation when a wide character still fits
    // after it (VS Code's `wrappingIndent: "same"`).
    let rest = line.trim_start_matches([' ', '\t']).len();
    let mut indent = 0;
    if rest > 0 {
        indent = glint_text::chars::display_width(&line[..line.len() - rest], tab);
        if indent + 2 > width {
            indent = 0;
        }
    }
    let row_width = width - indent;
    let mut breaks: Vec<u32> = Vec::new();
    // The last break opportunity on the current row (0 = none) and its column.
    let (mut candidate, mut candidate_column) = (0usize, 0usize);
    let mut limit = width;
    let mut column = 0usize;
    let mut prev = BreakClass::None;
    let mut step = |offset: usize, grapheme: &str| {
        let ch = grapheme.chars().next().unwrap_or(' ');
        let class = break_class(ch);
        let w = if grapheme == "\t" {
            tab - column % tab
        } else {
            glint_text::chars::grapheme_width(grapheme)
        };
        // The first character always stays on the first row.
        if offset > 0 {
            if can_break(prev, ch, class) {
                candidate = offset;
                candidate_column = column;
            }
            if column + w > limit {
                // Break before this character at the latest; at the last opportunity
                // when the rest of the word fits on the next row.
                if candidate == 0 || column + w - candidate_column > row_width {
                    candidate = offset;
                    candidate_column = column;
                }
                breaks.push(saturate(candidate));
                limit = candidate_column + row_width;
                candidate = 0;
            }
        }
        column += w;
        prev = class;
    };
    if line.is_ascii() {
        for (i, _) in line.char_indices() {
            step(i, &line[i..i + 1]);
        }
    } else {
        for (i, g) in line.grapheme_indices(true) {
            step(i, g);
        }
    }
    RowWrap {
        indent: if breaks.is_empty() {
            0
        } else {
            saturate::<u32>(indent)
        },
        breaks: breaks.into_boxed_slice(),
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use glint_platform::seeds::{self, Rng};
    use gpui_kit::IntoElement as _;

    use super::*;

    const TAB: usize = 4;
    const HINT: InlayKind = InlayKind("hint");
    const OTHER: InlayKind = InlayKind("other");

    fn rope(lines: usize) -> Rope {
        let lines: String = (0..lines).map(|i| format!("line {i}\n")).collect();
        Rope::from_str(&lines)
    }

    fn config(width: usize) -> Option<WrapConfig> {
        Some(WrapConfig {
            width,
            tab_size: TAB,
        })
    }

    fn block(row: usize, placement: BlockPlacement, height: u32) -> BlockProps {
        BlockProps {
            row,
            placement,
            height,
            render: Rc::new(|_, _| gpui_kit::Empty.into_any_element()),
        }
    }

    /// Applies one edit to the rope and to every layer; the display rows it changed.
    fn edit(
        map: &mut DisplayMap,
        rope: &mut Rope,
        range: Range<usize>,
        text: &str,
    ) -> Vec<Range<usize>> {
        let changes = ChangeSet::replace(range, text);
        changes.apply(rope);
        map.apply_edit(&changes, rope)
    }

    /// The header and the last hidden row of every fold.
    fn folded(folds: &FoldMap) -> Vec<(usize, usize)> {
        let folds = folds.folds().iter();
        folds.map(|fold| (fold.start_row, fold.end_row)).collect()
    }

    #[test]
    fn folds_absorb_reject_and_map_rows() {
        let rope = rope(30);
        let mut folds = FoldMap::new();
        type Step = fn(&mut FoldMap, &Rope) -> bool;
        type Rows = [(usize, usize)];
        let steps: &[(Step, bool, &Rows)] = &[
            (|folds, rope| folds.fold(4, 6, rope), true, &[(4, 6)]),
            // Nothing to hide, or a header that is hidden itself.
            (|folds, rope| folds.fold(3, 3, rope), false, &[(4, 6)]),
            (|folds, rope| folds.fold(5, 7, rope), false, &[(4, 6)]),
            // The outer fold takes the inner one in; the same header only takes more.
            (|folds, rope| folds.fold(2, 8, rope), true, &[(2, 8)]),
            (|folds, rope| folds.fold(2, 7, rope), false, &[(2, 8)]),
            (|folds, rope| folds.fold(2, 9, rope), true, &[(2, 9)]),
            // The text ends at row 30.
            (
                |folds, rope| folds.fold(20, 99, rope),
                true,
                &[(2, 9), (20, 30)],
            ),
            (
                |folds, rope| folds.fold(10, 12, rope),
                true,
                &[(2, 9), (10, 12), (20, 30)],
            ),
            (|folds, _| folds.unfold_row(20), true, &[(2, 9), (10, 12)]),
            (|folds, _| folds.unfold_row(11), false, &[(2, 9), (10, 12)]),
            (|folds, _| folds.unfold_containing(9), true, &[(10, 12)]),
            // The header is in sight already.
            (|folds, _| folds.reveal_row(10), false, &[(10, 12)]),
            (|folds, _| folds.reveal_row(12), true, &[]),
        ];
        for (number, (step, changes, want)) in steps.iter().enumerate() {
            assert_eq!(step(&mut folds, &rope), *changes, "step {number}");
            assert_eq!(folded(&folds), *want, "step {number}");
        }
        folds.fold(2, 5, &rope);
        folds.fold(10, 12, &rope);
        let shown = std::iter::successors(Some(0), |&row| Some(folds.next_row(row)));
        let shown: Vec<usize> = shown.take(10).collect();
        assert_eq!(shown, [0, 1, 2, 6, 7, 8, 9, 10, 13, 14]);
    }

    /// A fold moves with its text and stays closed while its header is typed in. An edit of what it
    /// hides opens it, and so does one that would take the row after it out of sight (found by a
    /// random test).
    #[test]
    fn what_an_edit_does_to_a_fold() {
        let before = rope(20);
        let header = before.line_end(5);
        let hidden = before.line_start(7);
        let last = before.line_end(8);
        for (what, range, text, want) in [
            ("lines above", 0..0, "a\nb\n", Some((7, 10))),
            (
                "typing at the header's end",
                header..header,
                " {",
                Some((5, 8)),
            ),
            ("Backspace there", header - 1..header, "", Some((5, 8))),
            (
                "Enter in the header",
                header - 2..header - 2,
                "\n",
                Some((6, 9)),
            ),
            ("typing in a hidden row", hidden..hidden, "x", None),
            ("Delete at the header's end", header..header + 1, "", None),
            // The row after the fold would join a hidden one.
            ("Backspace in the row after it", last..last + 1, "", None),
            // What follows the line break is a row of its own, in sight.
            (
                "text put at the last row's end",
                last..last,
                "x\ny",
                Some((5, 8)),
            ),
            (
                "typing in the row after it",
                last + 1..last + 2,
                "x",
                Some((5, 8)),
            ),
        ] {
            let mut rope = before.clone();
            let mut map = DisplayMap::new();
            assert!(map.folds.fold(5, 8, &rope));
            edit(&mut map, &mut rope, range, text);
            assert_eq!(folded(&map.folds), Vec::from_iter(want), "{what}");
            // Its hidden text starts where the header ends now, so the next letter typed there
            // stays in sight too.
            for fold in map.folds.folds() {
                let rows = rope.line_end(fold.start_row)..rope.line_end(fold.end_row);
                assert_eq!(fold.hidden_bytes(), rows, "{what}");
            }
        }
    }

    /// Where a line breaks and how far its continuation rows are indented: after a space or
    /// punctuation, before an opening bracket, between ideographs (two columns each), and inside
    /// a word only when it is longer than a row.
    #[test]
    fn a_long_line_breaks_as_in_vs_code() {
        let cases: &[(&str, usize, usize, &[&str])] = &[
            ("short", 4, 10, &["short"]),
            ("x", 4, 1, &["x"]),
            ("hello world foo", 4, 8, &["hello ", "world ", "foo"]),
            ("foo.bar.baz.qux", 4, 8, &["foo.bar.", "baz.qux"]),
            ("call(argument)", 4, 6, &["call", "(argum", "ent)"]),
            // A space never starts a break: a full row pushes it to the next one.
            ("aaaaaaaaaa bbb", 4, 10, &["aaaaaaaaaa", " bbb"]),
            ("日本語のテキスト", 4, 6, &["日本語", "のテキ", "スト"]),
            // An accent stays with its letter.
            (
                "e\u{301}e\u{301}e\u{301}",
                4,
                2,
                &["e\u{301}e\u{301}", "e\u{301}"],
            ),
            ("abcdefghijklmnop", 4, 5, &["abcde", "fghij", "klmno", "p"]),
            ("ab cdefgh", 4, 6, &["ab ", "cdefgh"]),
            ("a日b", 4, 1, &["a", "日", "b"]),
            // A tab goes to the next stop, here three columns on.
            ("a\tbcdefgh", 4, 6, &["a\t", "bcdefg", "h"]),
            // Continuation rows keep the indent, a tab's columns too, if it leaves room.
            (
                "    alpha beta gamma",
                4,
                12,
                &["    alpha ", "    beta ", "    gamma"],
            ),
            ("\t\tfoo bar", 4, 12, &["\t\tfoo ", "        bar"]),
            ("\t\tfoo bar", 8, 24, &["\t\tfoo bar"]),
            (
                "        x yyyyyyyyyy",
                4,
                9,
                &["        ", "x ", "yyyyyyyyy", "y"],
            ),
            // A blank line has no indent of its own.
            ("            ", 4, 5, &["     ", "     ", "  "]),
        ];
        for &(line, tab, width, want) in cases {
            let wrap = compute_breaks(line, tab, width);
            let mut rows = Vec::new();
            let mut start = 0;
            for end in wrap
                .breaks
                .iter()
                .map(|&at| at as usize)
                .chain([line.len()])
            {
                let indent = if start == 0 { 0 } else { wrap.indent as usize };
                rows.push(format!("{}{}", " ".repeat(indent), &line[start..end]));
                start = end;
            }
            assert_eq!(rows, want, "{line:?}, tab {tab}, width {width}");
        }
    }

    /// One model inlay: its place, side, kind and text, in the order they are drawn.
    type ModelInlay = (usize, InlaySide, InlayKind, String);

    fn random_text(rng: &mut Rng, most: usize) -> String {
        const PIECES: [&str; 10] = [
            "alpha ", "b", "(", ")", "\t", " ", "\n", "dd\n", "日本", "é",
        ];
        let pieces = 0..rng.below(most + 1);
        pieces.map(|_| PIECES[rng.below(PIECES.len())]).collect()
    }

    /// One edit of `text`, sometimes two apart from each other. Every fourth is at a line break,
    /// where folds begin and end.
    fn random_edits(rng: &mut Rng, text: &str) -> Vec<(Range<usize>, String)> {
        let ends = text.char_indices().map(|(at, _)| at).chain([text.len()]);
        let mut places: Vec<usize> = ends.collect();
        let mut edits = Vec::new();
        while !places.is_empty() && (edits.is_empty() || (edits.len() < 2 && rng.chance(20))) {
            let is_break = |&place: &usize| text[places[place]..].starts_with('\n');
            let breaks: Vec<usize> = (0..places.len()).filter(is_break).collect();
            let start = match rng.pick(&breaks) {
                Some(&place) if rng.chance(25) => place,
                _ => rng.below(places.len()),
            };
            let taken = if rng.chance(40) { 0 } else { rng.below(8) };
            let end = (start + taken).min(places.len() - 1);
            edits.push((places[start]..places[end], random_text(rng, 2)));
            places.drain(..=end);
        }
        edits
    }

    /// Where an edit takes an inlay, the plain way: `None` when its place is deleted, and on its
    /// own side of the text that is put there.
    fn moved(offset: usize, side: InlaySide, edits: &[(Range<usize>, String)]) -> Option<usize> {
        let (mut old, mut new) = (0, 0);
        for (range, text) in edits {
            if offset < range.start || (offset == range.start && side == InlaySide::Before) {
                break;
            }
            if range.start < offset && offset < range.end {
                return None;
            }
            new += range.start - old + text.len();
            old = range.end;
            if offset <= range.end {
                return Some(new);
            }
        }
        Some(new + offset - old)
    }

    /// What each display row shows and where each line breaks, row by row from the layers' own
    /// lists, with no index of any kind: the plain model the stack must match.
    fn model_rows(map: &DisplayMap, rope: &Rope) -> (Vec<DisplayRow>, Vec<RowWrap>) {
        let mut rows = Vec::new();
        let mut wraps = Vec::new();
        for row in 0..rope.line_count() {
            let line = rope.text_in(rope.line_range(row));
            let inlays = map.inlays.row(rope, row, MAX_RENDERED_LINE_BYTES);
            let wrap = match map.wraps.config() {
                None => RowWrap::default(),
                Some(config) if inlays.is_empty() => compute_breaks(&line, TAB, config.width),
                Some(config) => breaks_with_inlays(&line, &inlays, TAB, config.width),
            };
            let blocks = |placement| {
                let here = map.blocks.blocks().iter();
                let here = here.filter(move |b| b.row == row && b.placement == placement);
                here.flat_map(|b| (0..b.height).map(|line| DisplayRow::Block { id: b.id, line }))
            };
            if !map.folds.folds().iter().any(|f| f.hidden().contains(&row)) {
                rows.extend(blocks(BlockPlacement::Above));
                let segments = 0..=wrap.breaks.len();
                rows.extend(segments.map(|segment| DisplayRow::Text { row, segment }));
                rows.extend(blocks(BlockPlacement::Below));
            }
            wraps.push(wrap);
        }
        (rows, wraps)
    }

    /// What every display row shows.
    fn shown(map: &DisplayMap, rope: &Rope) -> Vec<DisplayRow> {
        let rows = 0..map.row_count(rope.line_count());
        rows.map(|row| map.row_at(row)).collect()
    }

    fn check_layers(map: &DisplayMap, rope: &Rope, inlays: &[ModelInlay], steps: &[String]) {
        let context = || format!("{:?} after {steps:#?}", rope.to_string());
        // Folds are in order and apart, and each hides whole rows.
        let mut from = 0;
        for fold in map.folds.folds() {
            let rows = rope.line_end(fold.start_row)..rope.line_end(fold.end_row);
            assert_eq!(fold.hidden_bytes(), rows, "{}", context());
            let apart = from <= fold.start_row && fold.start_row < fold.end_row;
            assert!(apart, "{:?} {}", folded(&map.folds), context());
            from = fold.end_row + 1;
        }
        let drawn = map.inlays.iter();
        let drawn = drawn.map(|(kind, i)| (i.offset, i.side, kind, i.text.to_string()));
        let mut drawn: Vec<ModelInlay> = drawn.collect();
        let order = |inlay: &ModelInlay| (inlay.0, inlay.1, inlay.2);
        assert!(drawn.is_sorted_by_key(order), "{drawn:?} {}", context());
        drawn.sort();
        let mut want = inlays.to_vec();
        want.sort();
        assert_eq!(drawn, want, "{}", context());

        let (rows, wraps) = model_rows(map, rope);
        assert_eq!(shown(map, rope), rows, "{}", context());
        if map.wraps.is_active() {
            // A place below the text is on its last row.
            let is_text = |row: &&DisplayRow| matches!(row, DisplayRow::Text { .. });
            let last = rows.iter().rfind(is_text).expect("a row in sight");
            assert_eq!(map.row_at(rows.len() + 5), *last, "{}", context());
        }

        for (row, wrap) in wraps.iter().enumerate() {
            let breaks: Vec<usize> = wrap.breaks.iter().map(|&at| at as usize).collect();
            let (own, indent) = map.wraps.row(row);
            assert_eq!(
                (own, indent),
                (&*wrap.breaks, wrap.indent as usize),
                "{}",
                context()
            );
            // A hidden row is where its fold's header is.
            let mut folds = map.folds.folds().iter();
            let fold = folds.find(|fold| fold.hidden().contains(&row));
            let header = fold.map_or(row, |fold| fold.start_row);
            let first = DisplayRow::Text {
                row: header,
                segment: 0,
            };
            let first = rows.iter().position(|shown| *shown == first);
            assert_eq!(
                Some(map.row_to_display(row)),
                first,
                "row {row} {}",
                context()
            );

            let line = rope.line_range(row);
            for offset in line.start..=line.end {
                if !rope.is_char_boundary(offset) {
                    continue;
                }
                let point = map.to_display(rope, offset, TAB);
                if fold.is_some() {
                    let end = map.to_display(rope, rope.line_end(header), TAB);
                    assert_eq!(point, end, "{offset} {}", context());
                    continue;
                }
                let column = offset - line.start;
                let segment = breaks.iter().filter(|&&at| at <= column).count();
                let shown = rows.get(point.row);
                let own = DisplayRow::Text { row, segment };
                assert_eq!(shown, Some(&own), "{offset} at {point:?} {}", context());
                for bias in [Bias::Left, Bias::Right] {
                    let back = map.to_buffer(rope, point, bias, TAB);
                    assert_eq!(back, offset, "from {point:?} {bias:?} {}", context());
                }
                // At a break, the end of the row above it.
                let upstream = breaks.iter().filter(|&&at| at < column).count();
                assert_eq!(map.wraps.segment_of(row, column, true), upstream);
            }
        }
    }

    /// After random edits, folds, inlays, blocks and widths the five layers are what a plain model
    /// of them gives, and every place in the text goes to the screen and back. A few lines are
    /// enough for every way that two layers meet.
    #[test]
    fn random_layers_match_a_plain_model() {
        seeds::run("glint-editor", "random_layers", 1000, |rng| {
            let mut rope = Rope::from_str(&random_text(rng, 30));
            let mut map = DisplayMap::new();
            let mut inlays: Vec<ModelInlay> = Vec::new();
            let mut steps = Vec::new();
            for _ in 0..16 {
                let row = rng.below(rope.line_count());
                match rng.weighted(&[4, 1, 2, 1, 1, 1, 2]) {
                    0 => {
                        let edits = random_edits(rng, &rope.to_string());
                        steps.push(format!("edit {edits:?}"));
                        inlays.retain_mut(|(offset, side, ..)| {
                            let to = moved(*offset, *side, &edits);
                            *offset = to.unwrap_or(0);
                            to.is_some()
                        });
                        let changes = ChangeSet::from_edits(edits).expect("edits in order");
                        changes.apply(&mut rope);
                        let folds = map.folds.folds().to_vec();
                        let refolded = map.follow(std::slice::from_ref(&changes), &rope);
                        assert_eq!(refolded, map.folds.folds() != folds, "{steps:#?}");
                        // The lines it touched are broken again, not the whole text.
                        let followed = map.wraps.apply_changes(&changes, &map.inlays);
                        assert!(followed, "{steps:#?}");
                        // An edit past the end is of another text: it changes nothing here.
                        let other = ChangeSet::insert(rope.len() + 1, "x");
                        let followed = map.wraps.apply_changes(&other, &map.inlays);
                        assert_eq!(followed, !map.wraps.is_active(), "{steps:#?}");
                        map.wraps.adopt(&rope);
                    }
                    1 => {
                        let kind = if rng.chance(50) { HINT } else { OTHER };
                        let text = rope.to_string();
                        let places = text.char_indices().map(|(at, _)| at);
                        let places: Vec<usize> = places.chain([text.len()]).collect();
                        inlays.retain(|inlay| inlay.2 != kind);
                        let mut new = Vec::new();
                        for _ in 0..rng.below(4) {
                            let offset = places[rng.below(places.len())];
                            let side = if rng.chance(50) {
                                InlaySide::Before
                            } else {
                                InlaySide::After
                            };
                            let hint = [": i32", "x:", "…"][rng.below(3)];
                            new.push(Inlay::hint(offset, side, hint));
                            inlays.push((offset, side, kind, hint.to_string()));
                        }
                        steps.push(format!("{kind:?} {new:?}"));
                        map.replace_inlays(kind, new, &rope);
                    }
                    2 => {
                        let end = row + 1 + rng.below(4);
                        steps.push(format!("fold {row}..={end}"));
                        map.folds.fold(row, end, &rope);
                    }
                    3 => {
                        steps.push(format!("unfold {row}"));
                        map.folds.unfold_containing(row);
                    }
                    4 => {
                        let placement = if rng.chance(50) {
                            BlockPlacement::Above
                        } else {
                            BlockPlacement::Below
                        };
                        let height = if rng.chance(50) { 1 } else { 2 };
                        steps.push(format!("{height} rows {placement:?} {row}"));
                        map.blocks.insert(block(row, placement, height), &rope);
                    }
                    5 => {
                        steps.push("the first block removed".into());
                        let first = map.blocks.blocks().first().map(|block| block.id);
                        map.blocks.remove(&Vec::from_iter(first));
                    }
                    _ => {
                        let config = config(2 + rng.below(20)).filter(|_| rng.chance(80));
                        steps.push(format!("{config:?}"));
                        map.wraps.set_config(config, &rope, &map.inlays);
                    }
                }
                check_layers(&map, &rope, &inlays, &steps);
            }
        });
    }

    /// An inlay takes room in its line and in the wrapping. The caret at its place is drawn on the
    /// side it was given for, and a click on it goes to that place: it is no text of the file.
    #[test]
    fn inlays_take_room_but_are_not_text() {
        let rope = Rope::from_str("let x = 1;\nfoo(a, b);");
        let mut map = DisplayMap::new();
        map.wraps.set_config(config(12), &rope, &map.inlays);
        assert_eq!(map.row_count(2), 2, "both rows fit in 12 columns");
        let hints = vec![
            Inlay::hint(5, InlaySide::After, ": i32"),
            Inlay::hint(15, InlaySide::Before, "a: "),
        ];
        assert_eq!(map.replace_inlays(HINT, hints.clone(), &rope), [0, 1]);
        let again = map.replace_inlays(HINT, hints, &rope);
        assert!(again.is_empty(), "the same hints change no row");
        assert_eq!(map.row_count(2), 4, "the hints made both rows wrap");
        map.wraps.set_config(None, &rope, &map.inlays);
        for (row, want) in [(0, "let x: i32 = 1;"), (1, "foo(a: a, b);")] {
            let inlays = map.inlays.row(&rope, row, MAX_RENDERED_LINE_BYTES);
            assert_eq!(row_text(&rope, row, TAB, &inlays).text, want);
        }
        for (offset, column) in [(5, 5), (6, 6 + 5), (15, 4 + 3)] {
            assert_eq!(map.to_display(&rope, offset, TAB).column, column);
        }
        let inside = DisplayPoint { row: 0, column: 7 };
        for bias in [Bias::Left, Bias::Right] {
            assert_eq!(map.to_buffer(&rope, inside, bias, TAB), 5);
        }
    }

    /// A note takes what is left of the row after a gap, and none is drawn where nothing is.
    #[test]
    fn notes_never_reach_past_the_edge() {
        // The text ends at 100, the editor at 160.
        for (gap, width, want) in [
            (32., 20., Some((132., 20.))),
            (32., 300., Some((132., 28.))),
            (60., 20., None),
        ] {
            assert_eq!(place_note(100., gap, width, 160.), want, "{gap} {width}");
        }
    }

    #[test]
    fn blocks_take_rows_and_follow_folds() {
        let mut rope = rope(6);
        let mut map = DisplayMap::new();
        let above = map.blocks.insert(block(2, BlockPlacement::Above, 2), &rope);
        let below = map.blocks.insert(block(3, BlockPlacement::Below, 1), &rope);
        // 7 rows (6 lines and the empty one after the last line break) + 3 block rows.
        let text = |row| DisplayRow::Text { row, segment: 0 };
        assert_eq!(
            shown(&map, &rope),
            vec![
                text(0),
                text(1),
                DisplayRow::Block { id: above, line: 0 },
                DisplayRow::Block { id: above, line: 1 },
                text(2),
                text(3),
                DisplayRow::Block { id: below, line: 0 },
                text(4),
                text(5),
                text(6),
            ]
        );
        // Line numbers skip it: buffer row 2 is on display row 4.
        assert_eq!(map.row_to_display(2), 4);
        // A fold above it hides it with its row.
        assert!(map.folds.fold(1, 3, &rope));
        assert_eq!(
            shown(&map, &rope),
            vec![text(0), text(1), text(4), text(5), text(6)]
        );
        assert!(map.folds.unfold_row(1));
        assert_eq!(map.row_count(rope.line_count()), 10);
        // Typing a new line above row 2 moves the block with its row.
        let start = rope.line_start(2);
        edit(&mut map, &mut rope, start..start, "new\n");
        assert_eq!(map.blocks.get(above).map(|b| b.row), Some(3));
        // Deleting its row (with its line break) removes it; the other one stays.
        let row = rope.line_start(3)..rope.line_start(4);
        edit(&mut map, &mut rope, row, "");
        assert!(map.blocks.get(above).is_none());
        assert_eq!(map.blocks.get(below).map(|b| b.row), Some(3));
        assert_eq!(map.row_count(rope.line_count()), 8);
        // A caret never lands in a block: a point on one goes to the text around it.
        let on_block = DisplayPoint {
            row: map.row_to_display(3) + 1,
            column: 0,
        };
        assert_eq!(
            map.to_buffer(&rope, on_block, Bias::Left, 4),
            rope.line_end(3)
        );
        assert_eq!(
            map.to_buffer(&rope, on_block, Bias::Right, 4),
            rope.line_start(4)
        );
    }

    #[test]
    fn edits_report_changed_rows() {
        let mut rope = rope(100);
        let mut map = DisplayMap::new();
        map.wraps.set_config(config(8), &rope, &map.inlays);
        map.replace_inlays(
            HINT,
            vec![Inlay::hint(rope.line_start(80), InlaySide::Before, "»")],
            &rope,
        );
        map.blocks
            .insert(block(10, BlockPlacement::Below, 2), &rope);
        map.blocks
            .insert(block(60, BlockPlacement::Above, 1), &rope);
        assert!(map.folds.fold(20, 25, &rope));
        // One character typed on row 50 changes its rows only.
        let at = rope.line_start(50) + 2;
        let changed = edit(&mut map, &mut rope, at..at, "x");
        let first = map.row_to_display(50);
        let next = map.row_to_display(51);
        assert_eq!(changed, vec![first..next]);
        assert!(next - first <= 2, "row 50 and its wrapped segment");
        // A line break typed there changes rows 50 and 51, not the 49 rows below them that
        // only moved down.
        let changed = edit(&mut map, &mut rope, at..at, "\n");
        assert_eq!(
            changed,
            vec![map.row_to_display(50)..map.row_to_display(52)]
        );
        // An edit on a row with a block below reports the block's rows with it.
        let at = rope.line_start(10);
        let changed = edit(&mut map, &mut rope, at..at, "y");
        assert_eq!(
            changed,
            vec![map.row_to_display(10)..map.row_to_display(11)]
        );
        assert_eq!(
            map.row_to_display(11) - map.row_to_display(10),
            1 + map.wraps.row_extra(10) + 2
        );
    }
}
