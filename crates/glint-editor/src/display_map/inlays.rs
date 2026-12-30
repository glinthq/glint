//! The first layer of the display map: inlays, text Glint shows inside a line that is not in the
//! file (an inlay hint from a language server).
//!
//! An inlay sits at a byte offset of the buffer, on one side of it: [`InlaySide::Before`]
//! is drawn left of the caret at that offset (a parameter name before an argument: typing
//! there goes after it), [`InlaySide::After`] right of it (a type after a variable's name:
//! typing there pushes it on). At one offset the `Before` inlays come first, then the
//! caret's place, then the `After` inlays, then the character at the offset.
//!
//! Inlays are owned by kinds: whoever shows them replaces all of its own at once
//! ([`InlayMap::replace`]), so two owners never clash. They follow edits the way folds
//! do, by mapping their offsets through each change set; an edit that deletes an
//! inlay's offset removes it.

use std::ops::Range;

use glint_text::{Bias, ChangeSet, Rope, RopeExt};
use gpui_kit::SharedString;

/// Who owns a set of inlays (`"hint"` for a language server's inlay hints).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InlayKind(pub &'static str);

/// Which side of its offset an inlay is drawn on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InlaySide {
    /// Left of the caret at the offset; text typed there goes after the inlay.
    Before,
    /// Right of the caret at the offset; text typed there pushes the inlay on.
    After,
}

/// How an inlay looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum InlayStyle {
    /// Faint text on a rounded background, as VS Code's inlay hints.
    #[default]
    Hint,
}

/// Text shown inside a line that is not part of the file.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Inlay {
    /// Byte offset in the buffer.
    pub offset: usize,
    /// Which side of the offset it is drawn on.
    pub side: InlaySide,
    /// What it says (one line: line breaks are shown as spaces).
    pub text: SharedString,
    /// How it looks.
    pub style: InlayStyle,
}

impl Inlay {
    /// A hint that says `text` on `side` of `offset`.
    pub fn hint(offset: usize, side: InlaySide, text: impl Into<SharedString>) -> Self {
        let text: SharedString = text.into();
        let text = if text.contains(['\n', '\r', '\t']) {
            SharedString::from(text.replace(['\n', '\r', '\t'], " "))
        } else {
            text
        };
        Self {
            offset,
            side,
            text,
            style: InlayStyle::Hint,
        }
    }
}

/// One inlay as a row's layout sees it: its byte column in the row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowInlay {
    /// Byte column (from the line start).
    pub column: usize,
    /// Side of the column.
    pub side: InlaySide,
    /// What it says.
    pub text: SharedString,
    /// How it looks.
    pub style: InlayStyle,
}

/// The inlays of one view, sorted by offset (then side, then kind).
#[derive(Clone, Debug, Default)]
pub struct InlayMap {
    inlays: Vec<(InlayKind, Inlay)>,
    generation: u64,
}

fn order(kind: InlayKind, inlay: &Inlay) -> (usize, InlaySide, InlayKind) {
    (inlay.offset, inlay.side, kind)
}

impl InlayMap {
    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.inlays.is_empty()
    }

    /// A counter that changes whenever the inlays change.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Every inlay with its kind, in display order.
    pub fn iter(&self) -> impl Iterator<Item = (InlayKind, &Inlay)> + '_ {
        self.inlays.iter().map(|(k, i)| (*k, i))
    }

    /// The inlays whose offsets are in `range` (both ends included), in display order.
    pub fn in_range(&self, range: Range<usize>) -> &[(InlayKind, Inlay)] {
        let start = self.inlays.partition_point(|(_, i)| i.offset < range.start);
        let end = self.inlays.partition_point(|(_, i)| i.offset <= range.end);
        &self.inlays[start..end.max(start)]
    }

    /// The inlays of buffer `row`, by column, cut at `max_column` (the rendered prefix).
    pub fn row(&self, rope: &Rope, row: usize, max_column: usize) -> Vec<RowInlay> {
        if self.inlays.is_empty() || row >= rope.line_count() {
            return Vec::new();
        }
        let line = rope.line_range(row);
        let end = line.start + (line.end - line.start).min(max_column);
        self.in_range(line.start..end)
            .iter()
            .map(|(_, i)| RowInlay {
                column: i.offset - line.start,
                side: i.side,
                text: i.text.clone(),
                style: i.style,
            })
            .collect()
    }

    /// Replaces every inlay of `kind` with `inlays` (clipped into `rope`, the text they
    /// are for). Inlays of other kinds stay. Returns the buffer rows whose inlays changed,
    /// ascending.
    pub fn replace(&mut self, kind: InlayKind, inlays: Vec<Inlay>, rope: &Rope) -> Vec<usize> {
        let mut rows: Vec<usize> = Vec::new();
        let len = rope.len();
        let mut old: Vec<(InlayKind, Inlay)> = Vec::new();
        self.inlays.retain(|(k, i)| {
            if *k == kind {
                old.push((*k, i.clone()));
                false
            } else {
                true
            }
        });
        let mut new: Vec<(InlayKind, Inlay)> = inlays
            .into_iter()
            .filter(|i| !i.text.is_empty())
            .map(|mut i| {
                i.offset = rope.clip_offset(i.offset.min(len), Bias::Left);
                (kind, i)
            })
            .collect();
        new.sort_by_key(|a| order(a.0, &a.1));
        if old == new {
            self.inlays.extend(old);
            self.inlays.sort_by_key(|a| order(a.0, &a.1));
            return rows;
        }
        for (_, i) in old.iter().chain(new.iter()) {
            rows.push(rope.row_of(i.offset.min(len)));
        }
        self.inlays.extend(new);
        self.inlays.sort_by_key(|a| order(a.0, &a.1));
        self.generation += 1;
        rows.sort_unstable();
        rows.dedup();
        rows
    }

    /// Removes every inlay.
    pub fn clear(&mut self) -> bool {
        let changed = !self.inlays.is_empty();
        self.inlays.clear();
        if changed {
            self.generation += 1;
        }
        changed
    }

    /// Maps the inlays through an edit (`changes` in the coordinates of the text before
    /// it). An inlay whose offset an edit deletes (strictly inside a replaced range) is
    /// removed; text inserted at its offset goes on the side the caret is drawn. Returns
    /// whether anything changed. Inlays before the first edit are not visited.
    pub fn map_through(&mut self, changes: &ChangeSet) -> bool {
        let Some(first) = changes.edits().first() else {
            return false;
        };
        let from = self
            .inlays
            .partition_point(|(_, i)| i.offset < first.range.start);
        if from == self.inlays.len() {
            return false;
        }
        let edits = changes.edits();
        let mut tail: Vec<(InlayKind, Inlay)> = self.inlays.split_off(from);
        let before = tail.len();
        let mut moved = false;
        tail.retain_mut(|(_, inlay)| {
            let o = inlay.offset;
            let deleted = edits.iter().any(|e| e.range.start < o && o < e.range.end);
            if deleted {
                return false;
            }
            let bias = match inlay.side {
                InlaySide::Before => Bias::Left,
                InlaySide::After => Bias::Right,
            };
            let mapped = changes.map_offset(o, bias);
            moved |= mapped != o;
            inlay.offset = mapped;
            true
        });
        let removed = tail.len() != before;
        // Offsets keep their order through a change set, except for inlays of one offset
        // split by an insertion there (`After` ones move on): sort what moved.
        tail.sort_by_key(|a| order(a.0, &a.1));
        self.inlays.append(&mut tail);
        if removed || moved {
            self.generation += 1;
        }
        removed || moved
    }
}
