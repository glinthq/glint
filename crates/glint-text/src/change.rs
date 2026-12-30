//! Change sets: sorted, non-overlapping replacements against an old text.
//!
//! A [`ChangeSet`] is the single edit currency of the crate. It drives rope
//! mutation, undo (its inverse is made as it is applied; [`ChangeSet::compose`]
//! joins two into one step), tree-sitter edits ([`TextEdit`]) and position
//! mapping ([`ChangeSet::map_offset`]).

use glint_platform::num::signed_diff;

use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use ropey::Rope;

use crate::point::{Bias, Point};
use crate::rope_ext::RopeExt;

/// One replacement: `range` of the old text becomes `text`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Edit {
    /// Byte range in the old text.
    pub range: Range<usize>,
    /// Replacement text (already LF-normalized when produced by a buffer).
    pub text: Arc<str>,
}

impl Edit {
    /// Creates an edit.
    pub fn new(range: Range<usize>, text: impl Into<Arc<str>>) -> Self {
        Self {
            range,
            text: text.into(),
        }
    }

    /// Whether the edit changes nothing.
    pub fn is_noop(&self) -> bool {
        self.range.is_empty() && self.text.is_empty()
    }
}

impl fmt::Debug for Edit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} → {:?}", self.range, &*self.text)
    }
}

/// Why a set of edits cannot form a change set or cannot be applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeSetError {
    /// A range has `start > end`.
    InvalidRange(Range<usize>),
    /// Two edits overlap.
    Overlap(Range<usize>, Range<usize>),
    /// A range ends past the end of the text.
    OutOfBounds {
        /// The offending range.
        range: Range<usize>,
        /// Length of the text.
        len: usize,
    },
    /// A range boundary falls inside a multi-byte character.
    NotCharBoundary(usize),
}

impl fmt::Display for ChangeSetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChangeSetError::InvalidRange(r) => write!(f, "invalid edit range {r:?}"),
            ChangeSetError::Overlap(a, b) => write!(f, "edit ranges {a:?} and {b:?} overlap"),
            ChangeSetError::OutOfBounds { range, len } => {
                write!(
                    f,
                    "edit range {range:?} is out of bounds (text length {len})"
                )
            }
            ChangeSetError::NotCharBoundary(o) => {
                write!(f, "byte offset {o} is not on a character boundary")
            }
        }
    }
}

impl std::error::Error for ChangeSetError {}

/// A tree-sitter compatible edit record (fields mirror
/// `tree_sitter::InputEdit`; points are row + byte column).
///
/// The records returned for one change set are in ascending order and must
/// be applied to a syntax tree **in order**: each one is expressed in the
/// coordinates produced by the records before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextEdit {
    /// Start of the edit.
    pub start_byte: usize,
    /// End of the replaced text (before the edit).
    pub old_end_byte: usize,
    /// End of the inserted text (after the edit).
    pub new_end_byte: usize,
    /// Point of `start_byte`.
    pub start_point: Point,
    /// Point of `old_end_byte` before the edit.
    pub old_end_point: Point,
    /// Point of `new_end_byte` after the edit.
    pub new_end_point: Point,
}

/// Sorted, non-overlapping replacements against an old text. Touching edits
/// (one ends where the next starts) are allowed; so are several insertions
/// at the same offset, which apply in order.
///
/// ```
/// use glint_text::ChangeSet;
/// let cs = ChangeSet::from_edits([(6..11, "Glint"), (0..0, "> ")]).unwrap();
/// assert_eq!(cs.apply_to_string("hello world"), "> hello Glint");
/// ```
#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub struct ChangeSet {
    edits: Vec<Edit>,
}

impl fmt::Debug for ChangeSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(&self.edits).finish()
    }
}

impl ChangeSet {
    /// An empty change set.
    pub fn new() -> Self {
        Self::default()
    }

    /// A single replacement.
    pub fn replace(range: Range<usize>, text: impl Into<Arc<str>>) -> Self {
        let edit = Edit::new(range, text);
        if edit.is_noop() || edit.range.start > edit.range.end {
            return Self::new();
        }
        Self { edits: vec![edit] }
    }

    /// A single insertion.
    pub fn insert(offset: usize, text: impl Into<Arc<str>>) -> Self {
        Self::replace(offset..offset, text)
    }

    /// Builds a change set from edits in any order. Edits are sorted by
    /// `(start, end)` (stable, so same-offset insertions keep their order);
    /// no-op edits are dropped; overlapping edits are rejected.
    pub fn from_edits<R, T>(edits: impl IntoIterator<Item = (R, T)>) -> Result<Self, ChangeSetError>
    where
        R: Into<Range<usize>>,
        T: Into<Arc<str>>,
    {
        let mut list: Vec<Edit> = Vec::new();
        for (range, text) in edits {
            let edit = Edit::new(range.into(), text);
            if edit.range.start > edit.range.end {
                return Err(ChangeSetError::InvalidRange(edit.range));
            }
            if !edit.is_noop() {
                list.push(edit);
            }
        }
        Self::from_vec(list)
    }

    /// Builds a change set from a vector of edits (see [`Self::from_edits`]).
    pub fn from_vec(mut edits: Vec<Edit>) -> Result<Self, ChangeSetError> {
        for e in &edits {
            if e.range.start > e.range.end {
                return Err(ChangeSetError::InvalidRange(e.range.clone()));
            }
        }
        edits.retain(|e| !e.is_noop());
        if !edits
            .windows(2)
            .all(|w| (w[0].range.start, w[0].range.end) <= (w[1].range.start, w[1].range.end))
        {
            edits.sort_by_key(|e| (e.range.start, e.range.end));
        }
        for w in edits.windows(2) {
            if w[0].range.end > w[1].range.start {
                return Err(ChangeSetError::Overlap(
                    w[0].range.clone(),
                    w[1].range.clone(),
                ));
            }
        }
        Ok(Self { edits })
    }

    /// Builds a change set from edits that are already sorted and disjoint
    /// (checked in debug builds only).
    pub(crate) fn from_sorted(edits: Vec<Edit>) -> Self {
        let edits: Vec<Edit> = edits.into_iter().filter(|e| !e.is_noop()).collect();
        #[cfg(test)]
        assert!(
            edits.windows(2).all(|w| w[0].range.end <= w[1].range.start),
            "unsorted or overlapping edits: {edits:?}"
        );
        Self { edits }
    }

    /// The edits, sorted by start.
    pub fn edits(&self) -> &[Edit] {
        &self.edits
    }

    /// Whether the change set changes nothing.
    pub fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }

    /// Change in text length (new minus old), in bytes.
    pub fn len_delta(&self) -> isize {
        self.edits
            .iter()
            .map(|e| signed_diff(e.text.len(), e.range.len()))
            .sum()
    }

    /// The ranges the inserted texts occupy in the new text, one per edit.
    pub fn new_ranges(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        let mut delta: isize = 0;
        self.edits.iter().map(move |e| {
            let start = e.range.start.saturating_add_signed(delta);
            delta += signed_diff(e.text.len(), e.range.len());
            start..start + e.text.len()
        })
    }

    /// Checks that every range lies inside a text of `len` bytes.
    pub fn check_bounds(&self, len: usize) -> Result<(), ChangeSetError> {
        match self.edits.last() {
            Some(e) if e.range.end > len => Err(ChangeSetError::OutOfBounds {
                range: e.range.clone(),
                len,
            }),
            _ => Ok(()),
        }
    }

    /// Checks bounds and char boundaries against `rope`.
    pub fn validate(&self, rope: &Rope) -> Result<(), ChangeSetError> {
        self.check_bounds(rope.len())?;
        for e in &self.edits {
            for o in [e.range.start, e.range.end] {
                if !rope.is_char_boundary(o) {
                    return Err(ChangeSetError::NotCharBoundary(o));
                }
            }
        }
        Ok(())
    }

    /// Maps an offset in the old text to the new text.
    ///
    /// Offsets before or after every edit shift with the text. An offset at
    /// the start of, or inside, a replaced range goes to the start of the
    /// replacement with [`Bias::Left`] and to its end with [`Bias::Right`].
    /// An offset at the end of a non-empty replaced range goes to the end of
    /// the replacement.
    pub fn map_offset(&self, offset: usize, bias: Bias) -> usize {
        let mut delta: isize = 0;
        for e in &self.edits {
            if offset < e.range.start {
                break;
            }
            let new_start = e.range.start.saturating_add_signed(delta);
            let new_end = new_start + e.text.len();
            let inside = offset < e.range.end || offset == e.range.start;
            delta += signed_diff(e.text.len(), e.range.len());
            if inside {
                match bias {
                    Bias::Left => return new_start,
                    Bias::Right => {
                        if offset == e.range.end {
                            // An insertion: a following edit at the same
                            // offset may push the position further.
                            continue;
                        }
                        return new_end;
                    }
                }
            }
        }
        offset.saturating_add_signed(delta)
    }

    /// Maps a range so that it does not grow: text inserted exactly at either
    /// edge stays outside. An empty range maps like an offset with
    /// [`Bias::Right`].
    pub fn map_range(&self, range: Range<usize>) -> Range<usize> {
        if range.is_empty() {
            let o = self.map_offset(range.start, Bias::Right);
            return o..o;
        }
        let start = self.map_offset(range.start, Bias::Right);
        let end = self.map_offset(range.end, Bias::Left).max(start);
        start..end
    }

    /// Maps the offset of a character that must survive; returns `None` when
    /// the edits delete it.
    pub fn map_char(&self, offset: usize) -> Option<usize> {
        for e in &self.edits {
            if e.range.start > offset {
                break;
            }
            if e.range.contains(&offset) {
                return None;
            }
        }
        Some(self.map_offset(offset, Bias::Right))
    }

    /// Composes `self` (old → mid) with `next` (mid → new) into one change
    /// set (old → new).
    pub fn compose(&self, next: &ChangeSet) -> ChangeSet {
        compose(self, next)
    }

    /// Applies the change set to a string (handy for tests and for small
    /// texts). Out-of-range edits are clamped.
    pub fn apply_to_string(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len().saturating_add_signed(self.len_delta()));
        let mut pos = 0;
        for e in &self.edits {
            let start = e.range.start.clamp(pos, text.len());
            let end = e.range.end.clamp(start, text.len());
            out.push_str(text.get(pos..start).unwrap_or_default());
            out.push_str(&e.text);
            pos = end;
        }
        out.push_str(text.get(pos..).unwrap_or_default());
        out
    }

    /// Applies the change set to `rope` and returns the tree-sitter edit
    /// records. A change set that is not valid for `rope` (see
    /// [`Self::validate`]) leaves the rope untouched and returns no records,
    /// rather than panicking or applying half of it.
    pub fn apply(&self, rope: &mut Rope) -> Vec<TextEdit> {
        if self.validate(rope).is_err() {
            return Vec::new();
        }
        apply(self, rope, false).0
    }
}

/// Applies `changes`, returning tree-sitter edits and (optionally) the
/// inverse change set computed from the old text.
pub(crate) fn apply(
    changes: &ChangeSet,
    rope: &mut Rope,
    want_inverse: bool,
) -> (Vec<TextEdit>, Option<ChangeSet>) {
    if changes.check_bounds(rope.len()).is_err() {
        return (Vec::new(), want_inverse.then(ChangeSet::new));
    }
    // Old extents first (O(log n) each), before the rope changes.
    struct Old {
        rows: usize,
        end_column: usize,
    }
    let mut olds = Vec::with_capacity(changes.edits.len());
    let mut inverse = want_inverse.then(|| Vec::with_capacity(changes.edits.len()));
    for (e, new_range) in changes.edits.iter().zip(changes.new_ranges()) {
        let start_row = rope.row_of(e.range.start);
        let end = rope.offset_to_point(e.range.end);
        olds.push(Old {
            rows: end.row - start_row,
            end_column: end.column,
        });
        if let Some(inv) = inverse.as_mut() {
            inv.push(Edit::new(new_range, rope.text_in(e.range.clone())));
        }
    }
    // Mutate back to front so earlier offsets stay valid.
    for e in changes.edits.iter().rev() {
        let ok_bounds = rope.is_char_boundary(e.range.start) && rope.is_char_boundary(e.range.end);
        if !ok_bounds {
            continue;
        }
        if !e.range.is_empty() {
            rope.remove(e.range.clone());
        }
        if !e.text.is_empty() {
            rope.insert(e.range.start, &e.text);
        }
    }
    // Points in the new text.
    let mut out = Vec::with_capacity(changes.edits.len());
    for ((e, new_range), old) in changes.edits.iter().zip(changes.new_ranges()).zip(olds) {
        let start_point = rope.offset_to_point(new_range.start);
        let old_end_point = if old.rows == 0 {
            Point::new(start_point.row, start_point.column + e.range.len())
        } else {
            Point::new(start_point.row + old.rows, old.end_column)
        };
        let new_end_point = rope.offset_to_point(new_range.end);
        out.push(TextEdit {
            start_byte: new_range.start,
            old_end_byte: new_range.start + e.range.len(),
            new_end_byte: new_range.end,
            start_point,
            old_end_point,
            new_end_point,
        });
    }
    (out, inverse.map(|edits| ChangeSet { edits }))
}

// ---------------------------------------------------------------------------
// Composition

#[derive(Clone, Copy, Debug)]
enum Op<'a> {
    Retain(usize),
    Delete(usize),
    Insert(&'a str),
    RetainRest,
}

struct Ops<'a> {
    edits: &'a [Edit],
    idx: usize,
    pos: usize,
    stage: u8,
}

impl<'a> Ops<'a> {
    fn new(cs: &'a ChangeSet) -> Self {
        Self {
            edits: &cs.edits,
            idx: 0,
            pos: 0,
            stage: 0,
        }
    }

    fn next_op(&mut self) -> Op<'a> {
        loop {
            let Some(e) = self.edits.get(self.idx) else {
                return Op::RetainRest;
            };
            match self.stage {
                0 => {
                    self.stage = 1;
                    if e.range.start > self.pos {
                        let n = e.range.start - self.pos;
                        self.pos = e.range.start;
                        return Op::Retain(n);
                    }
                }
                1 => {
                    self.stage = 2;
                    if !e.range.is_empty() {
                        self.pos = e.range.end;
                        return Op::Delete(e.range.len());
                    }
                }
                _ => {
                    self.stage = 0;
                    self.idx += 1;
                    if !e.text.is_empty() {
                        return Op::Insert(&e.text);
                    }
                }
            }
        }
    }
}

#[derive(Default)]
struct Builder {
    edits: Vec<Edit>,
    old_pos: usize,
    cur: Option<(usize, usize, String)>,
}

impl Builder {
    fn flush(&mut self) {
        if let Some((start, end, text)) = self.cur.take() {
            self.edits.push(Edit::new(start..end, text));
        }
    }

    fn retain(&mut self, n: usize) {
        if n > 0 {
            self.flush();
            self.old_pos += n;
        }
    }

    fn delete(&mut self, n: usize) {
        let pos = self.old_pos;
        let cur = self.cur.get_or_insert((pos, pos, String::new()));
        cur.1 += n;
        self.old_pos += n;
    }

    fn insert(&mut self, s: &str) {
        let pos = self.old_pos;
        self.cur
            .get_or_insert((pos, pos, String::new()))
            .2
            .push_str(s);
    }
}

fn split_str(s: &str, n: usize) -> (&str, &str) {
    let mut n = n.min(s.len());
    while !s.is_char_boundary(n) {
        n += 1;
    }
    s.split_at(n)
}

fn compose(a: &ChangeSet, b: &ChangeSet) -> ChangeSet {
    if a.is_empty() {
        return b.clone();
    }
    if b.is_empty() {
        return a.clone();
    }
    let mut ia = Ops::new(a);
    let mut ib = Ops::new(b);
    let mut out = Builder::default();
    let mut op_a = ia.next_op();
    let mut op_b = ib.next_op();
    loop {
        match (op_a, op_b) {
            (Op::RetainRest, Op::RetainRest) => break,
            (Op::Delete(n), _) => {
                out.delete(n);
                op_a = ia.next_op();
            }
            (_, Op::Insert(s)) => {
                out.insert(s);
                op_b = ib.next_op();
            }
            (Op::RetainRest, Op::Retain(m)) => {
                out.retain(m);
                op_b = ib.next_op();
            }
            (Op::RetainRest, Op::Delete(m)) => {
                out.delete(m);
                op_b = ib.next_op();
            }
            (Op::Retain(n), Op::RetainRest) => {
                out.retain(n);
                op_a = ia.next_op();
            }
            (Op::Insert(s), Op::RetainRest) => {
                out.insert(s);
                op_a = ia.next_op();
            }
            (Op::Retain(n), Op::Retain(m)) => {
                let k = n.min(m);
                out.retain(k);
                op_a = if n > k {
                    Op::Retain(n - k)
                } else {
                    ia.next_op()
                };
                op_b = if m > k {
                    Op::Retain(m - k)
                } else {
                    ib.next_op()
                };
            }
            (Op::Retain(n), Op::Delete(m)) => {
                let k = n.min(m);
                out.delete(k);
                op_a = if n > k {
                    Op::Retain(n - k)
                } else {
                    ia.next_op()
                };
                op_b = if m > k {
                    Op::Delete(m - k)
                } else {
                    ib.next_op()
                };
            }
            (Op::Insert(s), Op::Retain(m)) => {
                let (head, tail) = split_str(s, m);
                out.insert(head);
                op_a = if tail.is_empty() {
                    ia.next_op()
                } else {
                    Op::Insert(tail)
                };
                op_b = if m > head.len() {
                    Op::Retain(m - head.len())
                } else {
                    ib.next_op()
                };
            }
            (Op::Insert(s), Op::Delete(m)) => {
                // Inserted by `a`, deleted by `b`: cancels out.
                let (head, tail) = split_str(s, m);
                op_a = if tail.is_empty() {
                    ia.next_op()
                } else {
                    Op::Insert(tail)
                };
                op_b = if m > head.len() {
                    Op::Delete(m - head.len())
                } else {
                    ib.next_op()
                };
            }
        }
    }
    out.flush();
    ChangeSet::from_sorted(out.edits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Buffer, EditKind, Editor};

    fn cs(edits: &[(Range<usize>, &str)]) -> ChangeSet {
        ChangeSet::from_edits(edits.iter().map(|(r, t)| (r.clone(), *t))).unwrap()
    }

    #[test]
    fn change_sets_are_checked() {
        // Edits in any order become one sorted set, without those that change nothing.
        let sorted = cs(&[(5..5, "x"), (0..1, ""), (3..3, "")]);
        assert_eq!(sorted.edits(), [Edit::new(0..1, ""), Edit::new(5..5, "x")]);
        for (text, set, want) in [
            ("abcdef", sorted, "bcdexf"),
            // Two insertions at one offset keep their order.
            ("ab", cs(&[(1..1, "x"), (1..1, "y")]), "axyb"),
            // Edits that touch.
            ("ab", cs(&[(0..1, "X"), (1..2, "Y")]), "XY"),
        ] {
            assert_eq!(set.apply_to_string(text), want);
        }

        // Edits that make no set.
        let reversed = Range { start: 3, end: 1 };
        for (edits, want) in [
            (
                vec![(reversed.clone(), "x")],
                ChangeSetError::InvalidRange(reversed.clone()),
            ),
            (
                vec![(0..3, "a"), (2..4, "b")],
                ChangeSetError::Overlap(0..3, 2..4),
            ),
        ] {
            assert_eq!(ChangeSet::from_edits(edits), Err(want));
        }
        assert!(ChangeSet::replace(reversed, "x").is_empty());

        // A set that does not fit the text is an error, and nothing of it is applied.
        for (set, want) in [
            (
                cs(&[(0..1, "X"), (9..99, "")]),
                ChangeSetError::OutOfBounds {
                    range: 9..99,
                    len: 6,
                },
            ),
            (
                cs(&[(0..1, "X"), (2..3, "Y")]),
                ChangeSetError::NotCharBoundary(2),
            ),
        ] {
            let mut b = Buffer::from_str("héllo");
            assert_eq!(b.edit(set.clone()), Err(want.clone()));
            assert_eq!((b.version(), b.is_dirty()), (0, false));
            let mut e = Editor::from_str("héllo");
            assert_eq!(e.apply_changes(set.clone(), EditKind::Other), Err(want));
            let mut rope = Rope::from_str("héllo");
            assert!(set.apply(&mut rope).is_empty());
            for text in [b.text(), e.buffer().text(), &rope] {
                assert_eq!(text, "héllo");
            }
        }
    }

    #[test]
    fn mapping() {
        let c = cs(&[(2..4, "xyz"), (6..6, "!")]);
        // "ab|cd|ef" → "abxyzef" with "!" at old 6.
        assert_eq!(c.map_offset(0, Bias::Left), 0);
        assert_eq!(c.map_offset(2, Bias::Left), 2);
        assert_eq!(c.map_offset(2, Bias::Right), 5);
        assert_eq!(c.map_offset(3, Bias::Left), 2);
        assert_eq!(c.map_offset(3, Bias::Right), 5);
        assert_eq!(c.map_offset(4, Bias::Left), 5);
        assert_eq!(c.map_offset(5, Bias::Left), 6);
        assert_eq!(c.map_offset(6, Bias::Left), 7);
        assert_eq!(c.map_offset(6, Bias::Right), 8);
        assert_eq!(c.map_offset(7, Bias::Right), 9);
        assert_eq!(c.map_char(3), None);
        assert_eq!(c.map_char(4), Some(5));
        // Insertions stacked at one offset.
        let c = cs(&[(1..1, "x"), (1..1, "y")]);
        assert_eq!(c.map_offset(1, Bias::Left), 1);
        assert_eq!(c.map_offset(1, Bias::Right), 3);
        assert_eq!(c.map_range(0..1), 0..1);
    }

    /// The rule tree-sitter needs, spelled out: every record is in the text as the edits before
    /// it left it.
    #[test]
    fn tree_sitter_edits_for_line_joins_and_splits() {
        let mut b = Buffer::from_str("ab\ncd\nef");
        // Joins the first two lines and splits the third.
        let applied = b.edit(cs(&[(2..3, ""), (7..7, "\n")])).unwrap();
        assert_eq!(b.text(), "abcd\ne\nf");
        assert_eq!(
            applied.edits,
            [
                TextEdit {
                    start_byte: 2,
                    old_end_byte: 3,
                    new_end_byte: 2,
                    start_point: Point::new(0, 2),
                    old_end_point: Point::new(1, 0),
                    new_end_point: Point::new(0, 2),
                },
                TextEdit {
                    start_byte: 6,
                    old_end_byte: 6,
                    new_end_byte: 7,
                    start_point: Point::new(1, 1),
                    old_end_point: Point::new(1, 1),
                    new_end_point: Point::new(2, 0),
                },
            ]
        );
    }
}
