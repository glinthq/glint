//! Word boundaries with VS Code semantics (`cursorWordStartLeft`,
//! `cursorWordEndRight`, `deleteWordLeft`, `deleteWordRight`).
//!
//! A *word* is a maximal run of either regular characters or separator
//! characters on one line; whitespace separates words. All scans work on rope
//! character iterators and touch only the characters they look at, so they are
//! cheap even on very long lines.

use std::ops::Range;

use ropey::Rope;

use crate::chars::{CharClass, WordClassifier};
use crate::rope_ext::RopeExt;

/// Whether a word is made of regular or separator characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordKind {
    /// Letters, digits, `_`, ...
    Regular,
    /// Punctuation listed in the word separators.
    Separator,
}

/// A word found on a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WordSpan {
    /// Byte offset of the first character.
    pub start: usize,
    /// Byte offset after the last character.
    pub end: usize,
    /// Regular or separator run.
    pub kind: WordKind,
    /// Class of the character adjacent to the word in the direction of the
    /// scan (before it for backward scans, after it for forward scans);
    /// whitespace at line edges.
    pub next_class: CharClass,
}

fn kind_of(class: CharClass) -> Option<WordKind> {
    match class {
        CharClass::Regular => Some(WordKind::Regular),
        CharClass::Separator => Some(WordKind::Separator),
        CharClass::Whitespace => None,
    }
}

/// Finds the word that ends at or before `pos` on its line (VS Code
/// `_findPreviousWordOnLine`).
pub fn previous_word_on_line(rope: &Rope, words: &WordClassifier, pos: usize) -> Option<WordSpan> {
    let pos = rope.clip_offset(pos, crate::Bias::Left);
    let mut kind: Option<WordKind> = None;
    let mut word_start = pos;
    let mut word_end = pos;
    let mut iter = rope.char_indices_at(pos);
    while let Some((i, ch)) = iter.prev() {
        if ch == '\n' {
            break;
        }
        let class = words.class(ch);
        match (kind, kind_of(class)) {
            (None, None) => {}
            (None, Some(k)) => {
                kind = Some(k);
                word_end = i + ch.len_utf8();
                word_start = i;
            }
            (Some(k), Some(k2)) if k == k2 => word_start = i,
            (Some(k), _) => {
                return Some(WordSpan {
                    start: word_start,
                    end: word_end,
                    kind: k,
                    next_class: class,
                });
            }
        }
    }
    kind.map(|k| WordSpan {
        start: word_start,
        end: word_end,
        kind: k,
        next_class: CharClass::Whitespace,
    })
}

/// Finds the word that starts at or after `pos` on its line, or contains
/// `pos` (VS Code `_findNextWordOnLine`).
pub fn next_word_on_line(rope: &Rope, words: &WordClassifier, pos: usize) -> Option<WordSpan> {
    let pos = rope.clip_offset(pos, crate::Bias::Left);
    let mut kind: Option<WordKind> = None;
    let mut word_start = pos;
    let mut word_end = pos;
    let mut iter = rope.char_indices_at(pos);
    let mut next_class = CharClass::Whitespace;
    while let Some((i, ch)) = iter.next() {
        if ch == '\n' {
            break;
        }
        let class = words.class(ch);
        match (kind, kind_of(class)) {
            (None, None) => {}
            (None, Some(k)) => {
                kind = Some(k);
                word_start = i;
                word_end = i + ch.len_utf8();
            }
            (Some(k), Some(k2)) if k == k2 => word_end = i + ch.len_utf8(),
            (Some(_), _) => {
                next_class = class;
                break;
            }
        }
    }
    let kind = kind?;
    // The word may have started before `pos`.
    if word_start == pos {
        word_start = start_of_word(rope, words, kind, pos);
    }
    Some(WordSpan {
        start: word_start,
        end: word_end,
        kind,
        next_class,
    })
}

/// Scans backward from `pos` over characters of `kind`.
fn start_of_word(rope: &Rope, words: &WordClassifier, kind: WordKind, pos: usize) -> usize {
    let mut start = pos;
    let mut iter = rope.char_indices_at(pos);
    while let Some((i, ch)) = iter.prev() {
        if ch == '\n' || kind_of(words.class(ch)) != Some(kind) {
            break;
        }
        start = i;
    }
    start
}

/// Scans forward from `pos` over characters of `kind`.
fn end_of_word(rope: &Rope, words: &WordClassifier, kind: WordKind, pos: usize) -> usize {
    let mut end = pos;
    let mut iter = rope.char_indices_at(pos);
    while let Some((i, ch)) = iter.next() {
        if ch == '\n' || kind_of(words.class(ch)) != Some(kind) {
            break;
        }
        end = i + ch.len_utf8();
    }
    end
}

/// Target of `cursorWordStartLeft` (⌥← on macOS).
pub fn move_word_left(rope: &Rope, words: &WordClassifier, pos: usize) -> usize {
    let pos = rope.clip_offset(pos, crate::Bias::Left);
    let row = rope.row_of(pos);
    let line_start = rope.line_start(row);
    let pos = if pos == line_start && row > 0 {
        rope.line_end(row - 1)
    } else {
        pos
    };
    let line_start = rope.line_start(rope.row_of(pos));
    let mut word = previous_word_on_line(rope, words, pos);
    if let Some(w) = word
        && w.kind == WordKind::Separator
        && w.end - w.start == 1
        && w.next_class == CharClass::Regular
    {
        // Skip a single separator glued to a word: `foo.|bar` → `|foo.bar`.
        word = previous_word_on_line(rope, words, w.start);
    }
    word.map_or(line_start, |w| w.start)
}

/// Target of `cursorWordEndRight` (⌥→ on macOS).
pub fn move_word_right(rope: &Rope, words: &WordClassifier, pos: usize) -> usize {
    let pos = rope.clip_offset(pos, crate::Bias::Left);
    let row = rope.row_of(pos);
    let pos = if pos == rope.line_end(row) && row + 1 < rope.line_count() {
        rope.line_start(row + 1)
    } else {
        pos
    };
    let line_end = rope.line_end(rope.row_of(pos));
    let mut word = next_word_on_line(rope, words, pos);
    if let Some(w) = word
        && w.kind == WordKind::Separator
        && w.end - w.start == 1
        && w.next_class == CharClass::Regular
    {
        word = next_word_on_line(rope, words, w.end);
    }
    word.map_or(line_end, |w| w.end)
}

/// Range removed by `deleteWordLeft` for a caret at `pos` (empty when there
/// is nothing to delete).
pub fn delete_word_left_range(rope: &Rope, words: &WordClassifier, pos: usize) -> Range<usize> {
    let pos = rope.clip_offset(pos, crate::Bias::Left);
    if pos == 0 {
        return 0..0;
    }
    let row = rope.row_of(pos);
    let line_start = rope.line_start(row);
    if pos == line_start {
        // Join with the previous line.
        return rope.line_end(row - 1)..pos;
    }
    // Whitespace heuristic: two or more blanks before the caret are deleted
    // on their own.
    let mut ws_start = pos;
    let mut iter = rope.char_indices_at(pos);
    while let Some((i, ch)) = iter.prev() {
        if ch != ' ' && ch != '\t' {
            break;
        }
        ws_start = i;
    }
    if pos - ws_start >= 2 {
        return ws_start..pos;
    }
    match previous_word_on_line(rope, words, pos) {
        Some(w) => w.start..pos,
        None => line_start..pos,
    }
}

/// Range removed by `deleteWordRight` for a caret at `pos`.
pub fn delete_word_right_range(rope: &Rope, words: &WordClassifier, pos: usize) -> Range<usize> {
    let pos = rope.clip_offset(pos, crate::Bias::Left);
    let len = rope.len();
    if pos >= len {
        return len..len;
    }
    let row = rope.row_of(pos);
    let line_end = rope.line_end(row);
    let mut ws_end = pos;
    let mut iter = rope.char_indices_at(pos);
    while let Some((i, ch)) = iter.next() {
        if ch != ' ' && ch != '\t' {
            break;
        }
        ws_end = i + 1;
    }
    if ws_end - pos >= 2 {
        return pos..ws_end;
    }
    if let Some(w) = next_word_on_line(rope, words, pos) {
        return pos..w.end;
    }
    if pos < line_end {
        return pos..line_end;
    }
    // At the end of a line: delete the break and the next line's first word
    // start (VS Code joins the lines up to the next word).
    let next_start = rope.line_start(row + 1);
    match next_word_on_line(rope, words, next_start) {
        Some(w) => pos..w.start,
        None => pos..rope.line_end(row + 1),
    }
}

/// The run of word characters (class [`CharClass::Regular`]) touching
/// `offset` on either side, if any. Used for double-click, ⌘D and
/// "select word".
pub fn word_range_at(rope: &Rope, words: &WordClassifier, offset: usize) -> Option<Range<usize>> {
    let offset = rope.clip_offset(offset, crate::Bias::Left);
    let after = rope
        .char_at(offset)
        .filter(|&c| c != '\n' && words.is_word(c));
    let before = rope
        .char_before(offset)
        .filter(|&c| c != '\n' && words.is_word(c));
    if after.is_none() && before.is_none() {
        return None;
    }
    let start = start_of_word(rope, words, WordKind::Regular, offset);
    let end = end_of_word(rope, words, WordKind::Regular, offset);
    (start < end).then_some(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every place a caret stops at on its way through the whole text.
    fn stops(
        text: &str,
        step: fn(&Rope, &WordClassifier, usize) -> usize,
        from: usize,
        to: usize,
    ) -> Vec<usize> {
        let rope = Rope::from_str(text);
        let words = WordClassifier::default();
        let mut at = from;
        let mut stops = Vec::new();
        while at != to {
            let next = step(&rope, &words, at);
            assert_ne!(next, at, "stuck in {text:?}");
            stops.push(next);
            at = next;
        }
        stops
    }

    #[test]
    fn word_stops() {
        // As in VS Code: where Option-Right stops, then Option-Left.
        for (text, right, left) in [
            // A separator goes with the word after it, or before it on the way back.
            ("foo.bar(baz)", &[3, 7, 11, 12][..], &[8, 4, 0][..]),
            ("a == b", &[1, 4, 6], &[5, 2, 0]),
            ("  hello  world", &[7, 14], &[9, 2, 0]),
            ("hello  world  ", &[5, 12, 14], &[7, 0]),
            // Over the end of a line to the next one's first word, but not past an empty line.
            ("ab\ncd", &[2, 5], &[3, 0]),
            ("ab\n\ncd", &[2, 3, 6], &[4, 3, 0]),
            ("héllo wörld", &[6, 13], &[7, 0]),
            ("中文 字", &[6, 10], &[7, 0]),
            ("😀😀 x", &[8, 10], &[9, 0]),
        ] {
            assert_eq!(
                stops(text, move_word_right, 0, text.len()),
                right,
                "{text:?}"
            );
            assert_eq!(stops(text, move_word_left, text.len(), 0), left, "{text:?}");
        }
    }

    #[test]
    fn delete_ranges() {
        let w = WordClassifier::default();
        let r = Rope::from_str("let foo = bar;    \nnext");
        assert_eq!(delete_word_left_range(&r, &w, 7), 4..7);
        assert_eq!(delete_word_left_range(&r, &w, 18), 14..18);
        assert_eq!(delete_word_left_range(&r, &w, 19), 18..19);
        assert_eq!(delete_word_left_range(&r, &w, 0), 0..0);
        assert_eq!(delete_word_left_range(&r, &w, 4), 0..4);
        assert_eq!(delete_word_right_range(&r, &w, 0), 0..3);
        assert_eq!(delete_word_right_range(&r, &w, 3), 3..7);
        assert_eq!(delete_word_right_range(&r, &w, 14), 14..18);
        assert_eq!(delete_word_right_range(&r, &w, 18), 18..19);
        assert_eq!(delete_word_right_range(&r, &w, r.len()), r.len()..r.len());
    }

    #[test]
    fn word_at() {
        let w = WordClassifier::default();
        let r = Rope::from_str("foo.bar_baz  x");
        assert_eq!(word_range_at(&r, &w, 0), Some(0..3));
        assert_eq!(word_range_at(&r, &w, 3), Some(0..3));
        assert_eq!(word_range_at(&r, &w, 4), Some(4..11));
        assert_eq!(word_range_at(&r, &w, 6), Some(4..11));
        assert_eq!(word_range_at(&r, &w, 12), None);
        assert_eq!(word_range_at(&r, &w, 14), Some(13..14));
        assert_eq!(word_range_at(&Rope::from_str(""), &w, 0), None);
    }
}
