//! Multi-selection model.
//!
//! A [`SelectionSet`] is never empty, sorted by start, and normalized with
//! VS Code's rules: carets that touch another selection merge into it,
//! non-empty selections merge only when they overlap. One selection is the
//! *primary* (the one that survives "Escape") and one is the *newest* (the
//! one to scroll to after "add cursor" or "select next occurrence").

use std::ops::Range;

use ropey::Rope;
use smallvec::SmallVec;

use crate::change::ChangeSet;
use crate::point::Bias;
use crate::rope_ext::RopeExt;

/// The remembered horizontal position for vertical movement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Goal {
    /// No goal: the next vertical move uses the current display column.
    #[default]
    None,
    /// A display column (tabs expanded, wide characters count 2).
    Column(usize),
}

/// One selection: `anchor` stays put while extending, `head` is where the
/// caret is drawn. Offsets are bytes on char boundaries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Selection {
    /// The fixed end.
    pub anchor: usize,
    /// The moving end (the caret).
    pub head: usize,
    /// Goal column for vertical movement.
    pub goal: Goal,
}

impl Selection {
    /// A selection from `anchor` to `head`.
    pub const fn new(anchor: usize, head: usize) -> Self {
        Self {
            anchor,
            head,
            goal: Goal::None,
        }
    }

    /// An empty selection (a caret) at `offset`.
    pub const fn cursor(offset: usize) -> Self {
        Self::new(offset, offset)
    }

    /// A forward selection covering `range`.
    pub fn from_range(range: Range<usize>) -> Self {
        Self::new(range.start, range.end)
    }

    /// The smaller end.
    #[inline]
    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }

    /// The larger end.
    #[inline]
    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }

    /// `start()..end()`.
    #[inline]
    pub fn range(&self) -> Range<usize> {
        self.start()..self.end()
    }

    /// Whether the selection is a caret.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// Whether the head is before the anchor.
    #[inline]
    pub fn is_reversed(&self) -> bool {
        self.head < self.anchor
    }

    /// The same selection with a goal.
    pub fn with_goal(mut self, goal: Goal) -> Self {
        self.goal = goal;
        self
    }

    /// Covers `range` keeping this selection's direction.
    pub fn with_range(&self, range: Range<usize>) -> Self {
        if self.is_reversed() {
            Self::new(range.end, range.start)
        } else {
            Self::new(range.start, range.end)
        }
    }

    /// Maps the selection through a change set without growing it. A caret goes after
    /// text inserted at it.
    pub fn map(&self, changes: &ChangeSet) -> Self {
        self.map_to_side(changes, Bias::Right)
    }

    /// [`Selection::map`] with the side of text inserted at a caret where the caret stays.
    pub fn map_to_side(&self, changes: &ChangeSet, side: Bias) -> Self {
        if self.is_empty() {
            let o = changes.map_offset(self.head, side);
            return Self::cursor(o).with_goal(self.goal);
        }
        let r = changes.map_range(self.range());
        self.with_range(r).with_goal(self.goal)
    }
}

const PRIMARY: u8 = 1;
const NEWEST: u8 = 2;

/// A normalized, non-empty set of selections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectionSet {
    selections: SmallVec<[Selection; 1]>,
    primary: usize,
    newest: usize,
}

impl Default for SelectionSet {
    fn default() -> Self {
        Self::cursor(0)
    }
}

impl SelectionSet {
    /// A single selection.
    pub fn single(selection: Selection) -> Self {
        Self {
            selections: smallvec::smallvec![selection],
            primary: 0,
            newest: 0,
        }
    }

    /// A single caret.
    pub fn cursor(offset: usize) -> Self {
        Self::single(Selection::cursor(offset))
    }

    /// Builds a normalized set. `primary` indexes into `selections` (clamped);
    /// the last selection is the newest. An empty input yields a caret at 0.
    pub fn from_selections(
        selections: impl IntoIterator<Item = Selection>,
        primary: usize,
    ) -> Self {
        let selections: SmallVec<[Selection; 1]> = selections.into_iter().collect();
        if selections.is_empty() {
            return Self::cursor(0);
        }
        let last = selections.len() - 1;
        let mut set = Self {
            primary: primary.min(last),
            newest: last,
            selections,
        };
        set.normalize();
        set
    }

    /// Builds a normalized set with explicit primary and newest indices into
    /// `selections` (both clamped).
    pub fn from_parts(
        selections: impl IntoIterator<Item = Selection>,
        primary: usize,
        newest: usize,
    ) -> Self {
        let selections: SmallVec<[Selection; 1]> = selections.into_iter().collect();
        if selections.is_empty() {
            return Self::cursor(0);
        }
        let last = selections.len() - 1;
        let mut set = Self {
            primary: primary.min(last),
            newest: newest.min(last),
            selections,
        };
        set.normalize();
        set
    }

    /// Number of selections (≥ 1).
    pub fn len(&self) -> usize {
        self.selections.len()
    }

    /// Always false; a set has at least one selection.
    pub fn is_empty(&self) -> bool {
        false
    }

    /// The selections in document order.
    pub fn as_slice(&self) -> &[Selection] {
        &self.selections
    }

    /// Iterates the selections in document order.
    pub fn iter(&self) -> std::slice::Iter<'_, Selection> {
        self.selections.iter()
    }

    /// The primary selection.
    pub fn primary(&self) -> Selection {
        self.selections[self.primary]
    }

    /// Index of the primary selection.
    pub fn primary_index(&self) -> usize {
        self.primary
    }

    /// The most recently added selection.
    pub fn newest(&self) -> Selection {
        self.selections[self.newest]
    }

    /// Index of the newest selection.
    pub fn newest_index(&self) -> usize {
        self.newest
    }

    /// Whether every selection is a caret.
    pub fn all_empty(&self) -> bool {
        self.selections.iter().all(Selection::is_empty)
    }

    /// The selection ranges in document order.
    pub fn ranges(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.selections.iter().map(Selection::range)
    }

    /// Adds a selection that becomes the newest.
    pub fn push(&mut self, selection: Selection) {
        self.selections.push(selection);
        self.newest = self.selections.len() - 1;
        self.normalize();
    }

    /// Keeps only the primary selection.
    pub fn retain_primary(&mut self) {
        let p = self.primary();
        *self = Self::single(p);
    }

    /// Replaces every selection with `f(selection)` and renormalizes; the
    /// primary and newest follow their selections.
    pub fn map_each(&mut self, mut f: impl FnMut(Selection) -> Selection) {
        for s in self.selections.iter_mut() {
            *s = f(*s);
        }
        self.normalize();
    }

    /// Maps every selection through a change set.
    pub fn map_through(&mut self, changes: &ChangeSet) {
        self.map_through_to_side(changes, Bias::Right);
    }

    /// Maps every selection with [`Selection::map_to_side`].
    pub fn map_through_to_side(&mut self, changes: &ChangeSet, side: Bias) {
        self.map_each(|s| s.map_to_side(changes, side));
    }

    /// Clamps every offset to a char boundary inside `rope`.
    pub fn clip(&mut self, rope: &Rope) {
        self.map_each(|s| Selection {
            anchor: rope.clip_offset(s.anchor, Bias::Left),
            head: rope.clip_offset(s.head, Bias::Left),
            goal: s.goal,
        });
    }

    /// Sorts and merges (VS Code rules: a caret merges with anything it
    /// touches; two non-empty selections merge only when they overlap).
    fn normalize(&mut self) {
        let n = self.selections.len();
        if n <= 1 {
            self.primary = 0;
            self.newest = 0;
            return;
        }
        let mut items: Vec<(Selection, u8)> = self
            .selections
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let mut flags = 0;
                if i == self.primary {
                    flags |= PRIMARY;
                }
                if i == self.newest {
                    flags |= NEWEST;
                }
                (*s, flags)
            })
            .collect();
        let sorted = items
            .windows(2)
            .all(|w| (w[0].0.start(), w[0].0.end()) <= (w[1].0.start(), w[1].0.end()));
        if !sorted {
            items.sort_by_key(|(s, _)| (s.start(), s.end()));
        }
        let mut out: SmallVec<[(Selection, u8); 1]> = SmallVec::with_capacity(items.len());
        for (sel, flags) in items {
            if let Some((last, last_flags)) = out.last_mut() {
                let touches = if last.is_empty() || sel.is_empty() {
                    sel.start() <= last.end()
                } else {
                    sel.start() < last.end()
                };
                if touches {
                    let start = last.start();
                    let end = last.end().max(sel.end());
                    let winner = if *last_flags & PRIMARY != 0 {
                        *last
                    } else if flags & PRIMARY != 0 {
                        sel
                    } else if *last_flags & NEWEST != 0 {
                        *last
                    } else {
                        sel
                    };
                    let mut merged = winner.with_range(start..end);
                    merged.goal = winner.goal;
                    *last = merged;
                    *last_flags |= flags;
                    continue;
                }
            }
            out.push((sel, flags));
        }
        self.primary = out.iter().position(|(_, f)| f & PRIMARY != 0).unwrap_or(0);
        self.newest = out.iter().position(|(_, f)| f & NEWEST != 0).unwrap_or(0);
        self.selections = out.into_iter().map(|(s, _)| s).collect();
    }
}

impl<'a> IntoIterator for &'a SelectionSet {
    type Item = &'a Selection;
    type IntoIter = std::slice::Iter<'a, Selection>;

    fn into_iter(self) -> Self::IntoIter {
        self.selections.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selection_set_sorts_merges_and_tracks() {
        let at = Selection::cursor;
        let sel = Selection::new;
        // The selections in the order they are made and which is the primary one, then the set,
        // its primary and its newest.
        for (made, primary, want, want_primary, newest) in [
            (
                vec![at(10), at(0), sel(5, 7)],
                0,
                vec![at(0), sel(5, 7), at(10)],
                at(10),
                sel(5, 7),
            ),
            // Carets at one offset are one, and a caret at the edge of a selection is part of it.
            (vec![at(3), at(3)], 0, vec![at(3)], at(3), at(3)),
            (
                vec![sel(0, 3), at(3)],
                0,
                vec![sel(0, 3)],
                sel(0, 3),
                sel(0, 3),
            ),
            // Selections that only touch stay apart.
            (
                vec![sel(0, 3), sel(3, 5)],
                0,
                vec![sel(0, 3), sel(3, 5)],
                sel(0, 3),
                sel(3, 5),
            ),
            // Those that overlap are one, in the direction of the primary.
            (
                vec![sel(0, 4), sel(6, 2)],
                1,
                vec![sel(6, 0)],
                sel(6, 0),
                sel(6, 0),
            ),
        ] {
            let set = SelectionSet::from_selections(made.clone(), primary);
            assert_eq!(set.as_slice(), want, "{made:?}");
            assert_eq!(set.primary(), want_primary, "{made:?}");
            assert_eq!(set.newest(), newest, "{made:?}");
        }

        let mut set = SelectionSet::cursor(1);
        set.push(at(9));
        set.push(at(5));
        assert_eq!(set.as_slice(), [at(1), at(5), at(9)]);
        assert_eq!((set.primary(), set.newest()), (at(1), at(5)));
        set.retain_primary();
        assert_eq!(set.as_slice(), [at(1)]);
    }
}
