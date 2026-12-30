//! Rope adapters for tree-sitter: chunked parse input and a [`tree_sitter::TextProvider`]
//! for query predicates. Nothing here copies the document.
//!
//! The read callback and the provider slice chunks as bytes: a stale tree can ask for an
//! offset inside a multi-byte character, slicing `&str` there would panic, and a panic in
//! tree-sitter's `extern "C"` read callback aborts the process. (Approach adapted from
//! gpui-component's highlighter, Apache-2.0, Copyright Longbridge.)

use std::ops::Range;

use ropey::{ChunkCursor, LineType, Rope};

use crate::edit::Point;

/// Bytes of the chunk containing `offset`, starting at `offset`. Empty at or past the end.
pub(crate) fn chunk_at(rope: &Rope, offset: usize) -> &[u8] {
    if offset >= rope.len() {
        return &[];
    }
    match rope.get_chunk(offset) {
        Some((chunk, chunk_start)) => chunk.as_bytes().get(offset - chunk_start..).unwrap_or(&[]),
        None => &[],
    }
}

/// Row / byte-column of `offset`, which is in the text.
pub(crate) fn point_at(rope: &Rope, offset: usize) -> Point {
    let row = rope.byte_to_line_idx(offset, LineType::LF);
    let line_start = rope.line_to_byte_idx(row, LineType::LF);
    Point::new(row, offset - line_start)
}

/// Iterator over the byte chunks of `range` (clamped to the text).
///
/// Ranges inside one chunk (the common case for tokens) are served without a cursor, so no
/// allocation happens.
pub(crate) enum RangeChunks<'a> {
    Done,
    Single(&'a [u8]),
    Cursor {
        cursor: ChunkCursor<'a>,
        start: usize,
        end: usize,
        first: bool,
    },
}

impl<'a> RangeChunks<'a> {
    pub(crate) fn new(rope: &'a Rope, range: Range<usize>) -> Self {
        let end = range.end.min(rope.len());
        let start = range.start.min(end);
        if start >= end {
            return Self::Done;
        }
        if let Some((chunk, chunk_start)) = rope.get_chunk(start) {
            let bytes = chunk.as_bytes();
            if end <= chunk_start + bytes.len() {
                return bytes
                    .get(start - chunk_start..end - chunk_start)
                    .map_or(Self::Done, Self::Single);
            }
        }
        Self::Cursor {
            cursor: rope.chunk_cursor_at(start),
            start,
            end,
            first: true,
        }
    }
}

impl<'a> Iterator for RangeChunks<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        match self {
            Self::Done => None,
            Self::Single(bytes) => {
                let bytes = *bytes;
                *self = Self::Done;
                Some(bytes)
            }
            Self::Cursor {
                cursor,
                start,
                end,
                first,
            } => {
                if !*first && !cursor.next() {
                    return None;
                }
                *first = false;
                let chunk_start = cursor.byte_offset();
                if chunk_start >= *end {
                    return None;
                }
                let chunk = cursor.chunk().as_bytes();
                let from = start.saturating_sub(chunk_start);
                let to = (*end - chunk_start).min(chunk.len());
                (from < to).then(|| &chunk[from..to])
            }
        }
    }
}

/// [`tree_sitter::TextProvider`] over a rope, used to evaluate `#eq?` / `#match?` predicates.
#[derive(Clone, Copy)]
pub(crate) struct RopeProvider<'a>(pub(crate) &'a Rope);

impl<'a> tree_sitter::TextProvider<&'a [u8]> for RopeProvider<'a> {
    type I = RangeChunks<'a>;

    fn text(&mut self, node: tree_sitter::Node) -> Self::I {
        RangeChunks::new(self.0, node.byte_range())
    }
}

/// Whether the bytes of `range` start with `prefix`.
pub(crate) fn range_starts_with(rope: &Rope, range: Range<usize>, prefix: &str) -> bool {
    let prefix = prefix.as_bytes();
    if range.end.saturating_sub(range.start) < prefix.len() {
        return false;
    }
    let mut matched = 0;
    for chunk in RangeChunks::new(rope, range.start..range.start + prefix.len()) {
        if prefix.get(matched..matched + chunk.len()) != Some(chunk) {
            return false;
        }
        matched += chunk.len();
    }
    matched == prefix.len()
}

/// Whether the bytes of `range` end with `suffix`.
pub(crate) fn range_ends_with(rope: &Rope, range: Range<usize>, suffix: &str) -> bool {
    let suffix = suffix.as_bytes();
    if range.end.saturating_sub(range.start) < suffix.len() || range.end > rope.len() {
        return false;
    }
    let mut matched = 0;
    for chunk in RangeChunks::new(rope, range.end - suffix.len()..range.end) {
        if suffix.get(matched..matched + chunk.len()) != Some(chunk) {
            return false;
        }
        matched += chunk.len();
    }
    matched == suffix.len()
}

/// The text of `range`, if it is at most `max_len` bytes long (lossy UTF-8).
pub(crate) fn text_in(rope: &Rope, range: Range<usize>, max_len: usize) -> Option<String> {
    if range.end < range.start || range.end - range.start > max_len || range.end > rope.len() {
        return None;
    }
    let mut bytes = Vec::with_capacity(range.end - range.start);
    for chunk in RangeChunks::new(rope, range) {
        bytes.extend_from_slice(chunk);
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunked_rope() -> Rope {
        // Long enough to span several chunks.
        let mut text = String::new();
        for i in 0..2000 {
            text.push_str(&format!("line {i} — ünïcödé\n"));
        }
        Rope::from_str(&text)
    }

    #[test]
    fn range_chunks_reassemble_text() {
        let rope = chunked_rope();
        let text = rope.to_string();
        for range in [0..0, 0..10, 5..5000, 1000..rope.len(), 0..rope.len() + 10] {
            let mut bytes = Vec::new();
            for chunk in RangeChunks::new(&rope, range.clone()) {
                bytes.extend_from_slice(chunk);
            }
            let end = range.end.min(text.len());
            let start = range.start.min(end);
            assert_eq!(bytes, text.as_bytes()[start..end]);
        }
    }

    #[test]
    fn chunk_at_handles_out_of_range_and_mid_char() {
        let rope = Rope::from_str("aé");
        assert_eq!(chunk_at(&rope, 0), "aé".as_bytes());
        assert_eq!(chunk_at(&rope, 2), &"é".as_bytes()[1..]);
        assert!(chunk_at(&rope, 3).is_empty());
        assert!(chunk_at(&rope, 100).is_empty());
    }

    #[test]
    fn bounded_text() {
        let rope = Rope::from_str("hello world");
        assert_eq!(text_in(&rope, 0..5, 64).as_deref(), Some("hello"));
        assert_eq!(text_in(&rope, 0..11, 5), None);
        assert_eq!(text_in(&rope, 0..20, 64), None);
    }

    #[test]
    fn prefixes_and_suffixes_across_chunks() {
        let rope = chunked_rope();
        let text = rope.to_string();
        let len = text.len();
        assert!(range_starts_with(&rope, 0..len, "line 0 —"));
        assert!(!range_starts_with(&rope, 0..len, "line 1"));
        assert!(range_ends_with(&rope, 0..len, "ünïcödé\n"));
        assert!(!range_ends_with(&rope, 0..len, "x\n"));
        // Every split point of a long needle straddling chunk boundaries.
        for start in (0..len - 300).step_by(997) {
            let start = rope.floor_char_boundary(start);
            let end = rope.floor_char_boundary(start + 200);
            let needle = &text[start..end];
            assert!(range_starts_with(&rope, start..len, needle));
            assert!(range_ends_with(&rope, 0..end, needle));
        }
        assert!(!range_starts_with(&rope, 0..3, "line"));
        assert!(!range_ends_with(&rope, len..len + 5, "x"));
        assert!(range_starts_with(&rope, 5..5, ""));
    }
}
