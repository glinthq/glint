//! The top layer of the display map: blocks, rows between lines that hold an element, such as a
//! diagnostic or an agent's comment shown under the line it is about.
//!
//! A block sits above or below a buffer row and takes a whole number of display rows. It
//! scrolls with the text and line numbers skip it. A block whose row a fold hides is
//! hidden with it; a block whose row an edit deletes is removed. The caret never stops in
//! a block: caret motion works on the rows of the layers below, which have no blocks.
//!
//! Display rows here are the rows of the wrap layer ("text rows") plus the rows of the
//! visible blocks. The positions of the visible blocks among the text rows are cached per
//! (fold, wrap, block) generation, so a query is a binary search over them.

use std::cell::RefCell;
use std::rc::Rc;

use glint_platform::num::saturate;
use glint_text::{Bias, ChangeSet, Rope, RopeExt};
use gpui_kit::{AnyElement, App, Window};

use super::{FoldMap, WrapMap};

/// Builds a block's element when it is drawn.
pub type RenderBlock = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// Names one block of a view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockId(pub u64);

/// Which side of its row a block is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BlockPlacement {
    /// Between the row and the one before it.
    Above,
    /// Between the row and the one after it (after all of the row's wrapped segments).
    Below,
}

/// What a block is: where it goes, how tall it is and what it draws.
#[derive(Clone)]
pub struct BlockProps {
    /// The buffer row it belongs to.
    pub row: usize,
    /// Above or below the row.
    pub placement: BlockPlacement,
    /// Height in display rows (at least 1).
    pub height: u32,
    /// Builds its element.
    pub render: RenderBlock,
}

impl std::fmt::Debug for BlockProps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BlockProps")
            .field("row", &self.row)
            .field("placement", &self.placement)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

/// One block, anchored to its row's byte range.
#[derive(Clone)]
pub struct Block {
    /// Its name.
    pub id: BlockId,
    /// The buffer row it belongs to.
    pub row: usize,
    /// Above or below the row.
    pub placement: BlockPlacement,
    /// Height in display rows.
    pub height: u32,
    /// Builds its element.
    pub render: RenderBlock,
    /// Start of the row (it follows edits through this).
    start: usize,
    /// End of the row (without its line break).
    end: usize,
}

impl std::fmt::Debug for Block {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Block")
            .field("id", &self.id)
            .field("row", &self.row)
            .field("placement", &self.placement)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

/// A display row of the block layer: a text row of the layers below, or a row of a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockRow {
    /// The text row (a display row of the wrap layer).
    Text(usize),
    /// Row `line` (from 0) of a block.
    Block {
        /// Which block.
        id: BlockId,
        /// Its row, from 0.
        line: u32,
    },
}

#[derive(Clone, Copy, Debug)]
struct Visible {
    /// The text row the block stands before.
    at: usize,
    /// Index in `blocks`.
    index: usize,
    /// Its first display row.
    start: usize,
    /// Its height in rows.
    height: usize,
}

#[derive(Debug, Default)]
struct BlockSums {
    /// `(fold generation, wrap generation, block generation, wrap active)`.
    key: Option<(u64, u64, u64, bool)>,
    /// Visible blocks in display order.
    visible: Vec<Visible>,
    /// `before[i]`: block rows of `visible[..i]`; one longer than `visible`.
    before: Vec<usize>,
}

/// The blocks of one view.
#[derive(Debug, Default)]
pub struct BlockMap {
    blocks: Vec<Block>,
    /// Where each block is in `blocks`.
    index: std::collections::HashMap<BlockId, usize>,
    next_id: u64,
    generation: u64,
    sums: RefCell<BlockSums>,
}

impl BlockMap {
    /// Every block, by row (above before below).
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// The block named `id`.
    pub fn get(&self, id: BlockId) -> Option<&Block> {
        let index = *self.index.get(&id)?;
        self.blocks.get(index)
    }

    fn reindex(&mut self) {
        self.index.clear();
        for (i, b) in self.blocks.iter().enumerate() {
            self.index.insert(b.id, i);
        }
    }

    /// A counter that changes whenever the blocks change.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn sort(&mut self) {
        self.blocks.sort_by_key(|b| (b.row, b.placement, b.id));
        self.reindex();
        self.generation += 1;
    }

    /// Adds a block for `rope`'s text (its row clamped into it). Returns its name.
    pub fn insert(&mut self, props: BlockProps, rope: &Rope) -> BlockId {
        let row = props.row.min(rope.line_count().saturating_sub(1));
        self.next_id += 1;
        let id = BlockId(self.next_id);
        self.blocks.push(Block {
            id,
            row,
            placement: props.placement,
            height: props.height.max(1),
            render: props.render,
            start: rope.line_start(row),
            end: rope.line_end(row),
        });
        self.sort();
        id
    }

    /// Removes the blocks named in `ids`. Returns the rows they were on, ascending.
    pub fn remove(&mut self, ids: &[BlockId]) -> Vec<usize> {
        let mut rows = Vec::new();
        self.blocks.retain(|b| {
            let keep = !ids.contains(&b.id);
            if !keep {
                rows.push(b.row);
            }
            keep
        });
        if !rows.is_empty() {
            self.reindex();
            self.generation += 1;
        }
        rows.dedup();
        rows
    }

    /// Removes every block.
    pub fn clear(&mut self) -> bool {
        let changed = !self.blocks.is_empty();
        self.blocks.clear();
        self.index.clear();
        if changed {
            self.generation += 1;
        }
        changed
    }

    /// Maps the blocks through an edit (`changes` in the coordinates of the text before it).
    /// A block whose row the edit deletes (the row and its line break, or the row's start
    /// inside a replaced range) is removed. There is no text to find rows in yet: once a
    /// batch of edits is through, [`Self::settle`] does that.
    pub fn map_offsets(&mut self, changes: &ChangeSet) {
        let Some(first) = changes.edits().first() else {
            return;
        };
        let edits = changes.edits();
        let before = self.blocks.len();
        let mut mapped = false;
        self.blocks.retain_mut(|block| {
            // Rows that end before the first edit stay as they are.
            if block.end < first.range.start {
                return true;
            }
            let deleted = edits.iter().any(|e| {
                let r = &e.range;
                (r.start < block.start && block.start < r.end)
                    || (r.start <= block.start && r.end > block.end)
            });
            if deleted {
                return false;
            }
            // Text inserted at the row's start (a new line typed above it) pushes it on.
            block.start = changes.map_offset(block.start, Bias::Right);
            block.end = changes.map_offset(block.end, Bias::Left).max(block.start);
            mapped = true;
            true
        });
        if self.blocks.len() != before {
            self.reindex();
            self.generation += 1;
        }
        if mapped {
            self.sums.borrow_mut().key = None;
        }
    }

    /// Puts every block on the row its start offset is in, in `rope` (the text the
    /// offsets were mapped to, or a text that replaced it: rows past its end clamp to the
    /// last row).
    pub fn settle(&mut self, rope: &Rope) {
        let last = rope.line_count().saturating_sub(1);
        let mut moved = false;
        for block in &mut self.blocks {
            let row = rope.row_of(block.start.min(rope.len())).min(last);
            moved |= row != block.row;
            block.row = row;
            block.start = rope.line_start(row);
            block.end = rope.line_end(row);
        }
        if moved {
            self.sort();
        }
    }

    fn with_sums<R>(&self, folds: &FoldMap, wraps: &WrapMap, f: impl FnOnce(&BlockSums) -> R) -> R {
        let key = (
            folds.generation(),
            wraps.generation(),
            self.generation,
            wraps.is_active(),
        );
        let mut sums = self.sums.borrow_mut();
        if sums.key != Some(key) {
            let sums = &mut *sums;
            sums.key = Some(key);
            sums.visible.clear();
            sums.before.clear();
            sums.before.push(0);
            let mut total = 0;
            for (index, block) in self.blocks.iter().enumerate() {
                if folds.is_hidden(block.row) {
                    continue;
                }
                let first = wraps.to_display(folds, block.row);
                let at = match block.placement {
                    BlockPlacement::Above => first,
                    BlockPlacement::Below => first + 1 + wraps.row_extra(block.row),
                };
                let height = block.height as usize;
                sums.visible.push(Visible {
                    at,
                    index,
                    start: at + total,
                    height,
                });
                total += height;
                sums.before.push(total);
            }
        }
        f(&sums)
    }

    /// Display rows taken by the visible blocks.
    pub fn rows(&self, folds: &FoldMap, wraps: &WrapMap) -> usize {
        if self.blocks.is_empty() {
            return 0;
        }
        self.with_sums(folds, wraps, |s| s.before.last().copied().unwrap_or(0))
    }

    /// The display row of text row `text` (block rows above it counted).
    pub fn to_display(&self, folds: &FoldMap, wraps: &WrapMap, text: usize) -> usize {
        if self.blocks.is_empty() {
            return text;
        }
        self.with_sums(folds, wraps, |s| {
            let k = s.visible.partition_point(|v| v.at <= text);
            text + s.before[k]
        })
    }

    /// What display row `display` shows: a text row or a row of a block.
    pub fn at(&self, folds: &FoldMap, wraps: &WrapMap, display: usize) -> BlockRow {
        if self.blocks.is_empty() {
            return BlockRow::Text(display);
        }
        self.with_sums(folds, wraps, |s| {
            // Blocks that end at or above `display`.
            let k = s.visible.partition_point(|v| v.start + v.height <= display);
            if let Some(v) = s.visible.get(k)
                && v.start <= display
            {
                return BlockRow::Block {
                    id: self.blocks[v.index].id,
                    line: saturate::<u32>(display - v.start),
                };
            }
            BlockRow::Text(display - s.before[k])
        })
    }

    /// The visible blocks that take display rows in `range`, with the display row each
    /// starts at.
    pub fn in_display_range(
        &self,
        folds: &FoldMap,
        wraps: &WrapMap,
        range: std::ops::Range<usize>,
    ) -> Vec<(usize, &Block)> {
        if self.blocks.is_empty() {
            return Vec::new();
        }
        self.with_sums(folds, wraps, |s| {
            let mut out = Vec::new();
            let first = s
                .visible
                .partition_point(|v| v.start + v.height <= range.start);
            for v in &s.visible[first..] {
                if v.start >= range.end {
                    break;
                }
                out.push((v.start, &self.blocks[v.index]));
            }
            out
        })
    }
}
