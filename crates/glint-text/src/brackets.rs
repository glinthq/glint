//! Bracket matching by bounded plain-text scan.
//!
//! Without a syntax tree, brackets inside strings and comments are counted
//! too; the syntax layer can offer tree-based matching on top. Scans stop
//! after `limit` bytes in each direction.

use std::ops::Range;

use ropey::Rope;

use crate::config::AutoPair;
use crate::point::Bias;
use crate::rope_ext::RopeExt;

/// A matched bracket pair.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BracketMatch {
    /// Range of the opening bracket.
    pub open: Range<usize>,
    /// Range of the closing bracket.
    pub close: Range<usize>,
}

/// Finds the bracket matching the bracket just before `offset`, or else the
/// one just after it. Only pairs with `open != close` are considered.
///
/// ```
/// use glint_text::{matching_bracket, AutoPair, Rope};
/// let rope = Rope::from_str("f(a[1], b)");
/// let pairs = [AutoPair::new('(', ')'), AutoPair::new('[', ']')];
/// let m = matching_bracket(&rope, 10, &pairs, 1000).unwrap();
/// assert_eq!((m.open, m.close), (1..2, 9..10));
/// ```
pub fn matching_bracket(
    rope: &Rope,
    offset: usize,
    pairs: &[AutoPair],
    limit: usize,
) -> Option<BracketMatch> {
    let offset = rope.clip_offset(offset, Bias::Left);
    let candidates = [
        rope.char_before(offset).map(|c| (offset - c.len_utf8(), c)),
        rope.char_at(offset).map(|c| (offset, c)),
    ];
    // An unbalanced bracket on one side does not hide a match on the other.
    candidates.into_iter().flatten().find_map(|(pos, ch)| {
        let pair = pairs
            .iter()
            .find(|p| !p.is_symmetric() && (p.open == ch || p.close == ch))?;
        if ch == pair.open {
            let close = scan_forward(rope, pos + ch.len_utf8(), *pair, limit)?;
            Some(BracketMatch {
                open: pos..pos + ch.len_utf8(),
                close: close..close + pair.close.len_utf8(),
            })
        } else {
            let open = scan_backward(rope, pos, *pair, limit)?;
            Some(BracketMatch {
                open: open..open + pair.open.len_utf8(),
                close: pos..pos + ch.len_utf8(),
            })
        }
    })
}

/// Finds the closer of `pair` that balances an opener ending at `from`.
pub fn scan_forward(rope: &Rope, from: usize, pair: AutoPair, limit: usize) -> Option<usize> {
    let from = rope.clip_offset(from, Bias::Left);
    let stop = from.saturating_add(limit);
    let mut depth = 0usize;
    let mut pos = from;
    for ch in rope.chars_at(from) {
        if pos >= stop {
            return None;
        }
        if ch == pair.close {
            if depth == 0 {
                return Some(pos);
            }
            depth -= 1;
        } else if ch == pair.open {
            depth += 1;
        }
        pos += ch.len_utf8();
    }
    None
}

/// Finds the opener of `pair` that is not closed before `from` (the opener
/// balancing a closer at `from`).
pub fn scan_backward(rope: &Rope, from: usize, pair: AutoPair, limit: usize) -> Option<usize> {
    let from = rope.clip_offset(from, Bias::Left);
    let stop = from.saturating_sub(limit);
    let mut depth = 0usize;
    let mut pos = from;
    let mut chars = rope.chars_at(from);
    while let Some(ch) = chars.prev() {
        pos -= ch.len_utf8();
        if pos < stop {
            return None;
        }
        if ch == pair.open {
            if depth == 0 {
                return Some(pos);
            }
            depth -= 1;
        } else if ch == pair.close {
            depth += 1;
        }
    }
    None
}

/// The innermost bracket pair of any of `pairs` that encloses `offset`
/// (brackets adjacent to `offset` count as enclosing when they are outside
/// of it: `(|)` is enclosed).
pub fn enclosing_brackets(
    rope: &Rope,
    offset: usize,
    pairs: &[AutoPair],
    limit: usize,
) -> Option<BracketMatch> {
    let offset = rope.clip_offset(offset, Bias::Left);
    let pairs: Vec<AutoPair> = pairs
        .iter()
        .copied()
        .filter(|p| !p.is_symmetric())
        .collect();
    if pairs.is_empty() {
        return None;
    }
    let stop = offset.saturating_sub(limit);
    let mut depths = vec![0usize; pairs.len()];
    let mut pos = offset;
    let mut chars = rope.chars_at(offset);
    while let Some(ch) = chars.prev() {
        pos -= ch.len_utf8();
        if pos < stop {
            return None;
        }
        for (i, pair) in pairs.iter().enumerate() {
            if ch == pair.close {
                depths[i] += 1;
            } else if ch == pair.open {
                if depths[i] == 0 {
                    let close = scan_forward(rope, offset, *pair, limit)?;
                    return Some(BracketMatch {
                        open: pos..pos + ch.len_utf8(),
                        close: close..close + pair.close.len_utf8(),
                    });
                }
                depths[i] -= 1;
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EditConfig, Editor};

    #[test]
    fn matching_and_enclosing_brackets() {
        let editor_at = |text: &str, caret, bracket_scan_limit| {
            let config = EditConfig {
                bracket_scan_limit,
                ..EditConfig::default()
            };
            let mut editor = Editor::new(crate::Buffer::from_str(text), config);
            editor.set_cursor(caret);
            editor
        };
        let found = |pair: Option<BracketMatch>| pair.map(|pair| (pair.open, pair.close));
        // The text, the caret, how far to look, the pair of the bracket at the caret.
        for (text, caret, limit, want) in [
            ("{ a(b[c]) }", 0, 100, Some((0..1, 10..11))),
            ("{ a(b[c]) }", 11, 100, Some((0..1, 10..11))),
            ("{ a(b[c]) }", 4, 100, Some((3..4, 8..9))),
            ("{ a(b[c]) }", 6, 100, Some((5..6, 7..8))),
            ("{ a(b[c]) }", 2, 100, None),
            ("(😀中(é))", 0, 100, Some((0..1, 12..13))),
            ("(😀中(é))", 0, 3, None),
            ("", 0, 100, None),
            // A bracket without a partner before the caret does not hide the pair after it.
            ("(()", 0, 100, None),
            ("(()", 1, 100, Some((1..2, 2..3))),
        ] {
            assert_eq!(
                found(editor_at(text, caret, limit).matching_bracket()),
                want,
                "{text:?} at {caret}, {limit} bytes"
            );
        }
        // The pair around the caret.
        for (caret, want) in [
            (7, Some((5..6, 10..11))),
            (3, Some((1..2, 16..17))),
            (0, None),
        ] {
            let rope = Rope::from_str("f(a, [b, c], {d})");
            let pairs = EditConfig::default().brackets;
            let pair = enclosing_brackets(&rope, caret, &pairs, 100);
            assert_eq!(found(pair), want, "{caret}");
        }
    }
}
