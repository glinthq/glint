//! Highlighting: run each layer's highlight query over a byte range and resolve the
//! captures into sorted, non-overlapping spans where the innermost capture wins.

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::ops::Range;

use ropey::Rope;
use tree_sitter::{QueryCursor, StreamingIterator};

use crate::grammar::grammar;
use crate::kind::HighlightKind;
use crate::syntax::{Layer, SyntaxTree};
use crate::text::RopeProvider;

/// Tree-sitter's default in-progress match limit is unbounded; highlight patterns are
/// shallow, so a bound keeps pathological inputs from blowing up query time.
const MATCH_LIMIT: u32 = 1024;

/// A highlighted byte range.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct HighlightSpan {
    /// Byte range in the document.
    pub range: Range<usize>,
    /// Token class.
    pub kind: HighlightKind,
}

/// Which capture wins where captures overlap. Compared lexicographically: deeper injection
/// layers win, then shorter (inner) nodes, then the pattern the query convention prefers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Priority {
    depth: usize,
    inner: Reverse<usize>,
    pattern: u32,
    order: Reverse<usize>,
}

#[derive(Clone, Copy, Debug)]
struct Capture {
    start: usize,
    end: usize,
    kind: HighlightKind,
    priority: Priority,
}

thread_local! {
    static CURSOR: RefCell<QueryCursor> = RefCell::new({
        let mut cursor = QueryCursor::new();
        cursor.set_match_limit(MATCH_LIMIT);
        cursor
    });
}

impl SyntaxTree {
    /// Highlights of `range` (clamped to the text): sorted, non-overlapping spans clipped to
    /// `range`, adjacent spans of the same kind merged. Where captures overlap, the innermost
    /// one wins, and injected languages win over their host. Bytes not covered by a span are
    /// [`HighlightKind::Text`].
    ///
    /// `text` must be the text the tree was parsed or edited to.
    pub fn highlights(&self, text: &Rope, range: Range<usize>) -> Vec<HighlightSpan> {
        let mut out = Vec::new();
        self.highlights_into(text, range, &mut out);
        out
    }

    /// [`SyntaxTree::highlights`] into a reusable buffer (cleared first).
    pub fn highlights_into(&self, text: &Rope, range: Range<usize>, out: &mut Vec<HighlightSpan>) {
        out.clear();
        let end = range.end.min(text.len());
        let start = range.start.min(end);
        if start == end {
            return;
        }
        let range = start..end;
        let mut captures = Vec::new();
        let mut collect = |cursor: &mut QueryCursor| {
            self.root.visit(&range, 0, &mut |layer, depth| {
                collect_layer(cursor, layer, depth, text, &range, &mut captures);
            });
        };
        let collected = CURSOR.try_with(|cell| match cell.try_borrow_mut() {
            Ok(mut cursor) => collect(&mut cursor),
            Err(_) => collect(&mut new_cursor()),
        });
        if collected.is_err() {
            collect(&mut new_cursor());
        }
        resolve(captures, &range, out);
    }
}

fn new_cursor() -> QueryCursor {
    let mut cursor = QueryCursor::new();
    cursor.set_match_limit(MATCH_LIMIT);
    cursor
}

fn collect_layer(
    cursor: &mut QueryCursor,
    layer: &Layer,
    depth: usize,
    text: &Rope,
    range: &Range<usize>,
    out: &mut Vec<Capture>,
) {
    let Some(config) = grammar(layer.grammar).highlights.as_ref() else {
        return;
    };
    cursor.set_byte_range(range.clone());
    let mut captures = cursor.captures(&config.query, layer.root_node(), RopeProvider(text));
    while let Some((m, capture_index)) = captures.next() {
        let Some(capture) = m.captures.get(*capture_index) else {
            continue;
        };
        let Some(Some(kind)) = config.kinds.get(capture.index as usize) else {
            continue;
        };
        let node_range = capture.node.byte_range();
        let start = node_range.start.max(range.start);
        let end = node_range.end.min(range.end);
        if start >= end {
            continue;
        }
        let opaque = config
            .opaque
            .get(capture.index as usize)
            .copied()
            .unwrap_or(false);
        let priority = Priority {
            depth,
            // An opaque capture beats everything nested inside it in the same layer.
            inner: Reverse(if opaque { 0 } else { node_range.len() }),
            pattern: config.pattern_rank(m.pattern_index),
            order: Reverse(out.len()),
        };
        push_clipped(out, layer, start, end, *kind, priority);
    }
}

/// Pushes a capture, clipped to the layer's included ranges (an injected node can span the
/// gaps between them, e.g. Markdown `> ` continuation markers).
fn push_clipped(
    out: &mut Vec<Capture>,
    layer: &Layer,
    start: usize,
    end: usize,
    kind: HighlightKind,
    priority: Priority,
) {
    if layer.ranges.len() <= 1 {
        let (start, end) = match layer.ranges.first() {
            Some(r) => (start.max(r.start_byte), end.min(r.end_byte)),
            None => (start, end),
        };
        if start < end {
            out.push(Capture {
                start,
                end,
                kind,
                priority,
            });
        }
        return;
    }
    let first = layer.ranges.partition_point(|r| r.end_byte <= start);
    for r in &layer.ranges[first..] {
        if r.start_byte >= end {
            break;
        }
        let (s, e) = (start.max(r.start_byte), end.min(r.end_byte));
        if s < e {
            out.push(Capture {
                start: s,
                end: e,
                kind,
                priority,
            });
        }
    }
}

/// Sweeps over capture boundaries keeping the active captures in a max-heap by priority.
fn resolve(mut captures: Vec<Capture>, range: &Range<usize>, out: &mut Vec<HighlightSpan>) {
    if captures.is_empty() {
        return;
    }
    captures.sort_unstable_by_key(|capture| capture.start);
    let mut bounds: Vec<usize> = Vec::with_capacity(captures.len() * 2);
    for capture in &captures {
        bounds.push(capture.start);
        bounds.push(capture.end);
    }
    bounds.sort_unstable();
    bounds.dedup();

    let mut active: BinaryHeap<(Priority, usize, HighlightKind)> = BinaryHeap::new();
    let mut next = 0;
    for pair in bounds.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        while let Some(capture) = captures.get(next).filter(|c| c.start <= a) {
            active.push((capture.priority, capture.end, capture.kind));
            next += 1;
        }
        while active.peek().is_some_and(|&(_, end, _)| end <= a) {
            active.pop();
        }
        let Some(&(_, _, kind)) = active.peek() else {
            continue;
        };
        if kind == HighlightKind::Text || a < range.start || b > range.end {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.kind == kind && last.range.end == a => last.range.end = b,
            _ => out.push(HighlightSpan { range: a..b, kind }),
        }
    }
}

/// Fills the gaps between `spans` (as returned by [`SyntaxTree::highlights`] for `range`)
/// with [`HighlightKind::Text`], yielding contiguous runs covering all of `range` — the
/// shape a text shaper wants.
pub fn fill_gaps(range: Range<usize>, spans: &[HighlightSpan]) -> Vec<HighlightSpan> {
    let mut out = Vec::with_capacity(spans.len() * 2 + 1);
    let mut cursor = range.start;
    for span in spans {
        let start = span.range.start.max(cursor);
        let end = span.range.end.min(range.end);
        if start >= end {
            continue;
        }
        if start > cursor {
            out.push(HighlightSpan {
                range: cursor..start,
                kind: HighlightKind::Text,
            });
        }
        out.push(HighlightSpan {
            range: start..end,
            kind: span.kind,
        });
        cursor = end;
    }
    if cursor < range.end {
        out.push(HighlightSpan {
            range: cursor..range.end,
            kind: HighlightKind::Text,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::HighlightKind as K;
    use super::*;

    /// Each capture as its range, its kind, the depth of its layer and its pattern.
    #[test]
    fn who_wins_where_captures_overlap() {
        for (captures, want) in [
            // The inner one. `Text` takes the color of what is around it away.
            (
                vec![
                    (0..20, K::String, 0, 3),
                    (5..7, K::StringEscape, 0, 2),
                    (10..15, K::Text, 0, 1),
                    (11..12, K::Variable, 0, 0),
                ],
                vec![
                    (0..5, K::String),
                    (5..7, K::StringEscape),
                    (7..10, K::String),
                    (11..12, K::Variable),
                    (15..20, K::String),
                ],
            ),
            // Of one node the later pattern, and the first capture of one pattern.
            (
                vec![(0..4, K::Function, 0, 5), (0..4, K::Variable, 0, 1)],
                vec![(0..4, K::Function)],
            ),
            (
                vec![(0..4, K::Function, 0, 5), (0..4, K::Variable, 0, 5)],
                vec![(0..4, K::Function)],
            ),
            // An injected language before all that.
            (
                vec![(1..2, K::Function, 0, 9), (0..4, K::String, 1, 0)],
                vec![(0..4, K::String)],
            ),
        ] {
            let capture =
                |(order, (range, kind, depth, pattern)): (usize, (Range<usize>, _, _, _))| {
                    Capture {
                        start: range.start,
                        end: range.end,
                        kind,
                        priority: Priority {
                            depth,
                            inner: Reverse(range.len()),
                            pattern,
                            order: Reverse(order),
                        },
                    }
                };
            let captures = captures.into_iter().enumerate().map(capture).collect();
            let mut spans = Vec::new();
            resolve(captures, &(0..20), &mut spans);
            let got: Vec<_> = spans
                .into_iter()
                .map(|span| (span.range, span.kind))
                .collect();
            assert_eq!(got, want);
        }
    }
}
