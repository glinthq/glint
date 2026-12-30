//! Multi-cursor clipboard metadata.
//!
//! A copy from several carets (or a whole-line copy) writes the plain text to the system
//! clipboard plus a small metadata string describing the segments, so a paste in any Glint
//! editor restores per-caret distribution and whole-line semantics. Other applications see
//! only the text. Metadata that does not match the text is ignored.

use glint_text::{ClipboardItem, ClipboardSegment};

const PREFIX: &str = "glint-editor/1:";

/// Encodes the segment layout of `item` (lengths and whole-line flags).
pub fn encode(item: &ClipboardItem) -> String {
    let mut out = String::from(PREFIX);
    for (i, segment) in item.segments.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push(if segment.whole_line { 'L' } else { 'S' });
        out.push_str(&segment.text.len().to_string());
    }
    out
}

/// Rebuilds a clipboard item from `text` and metadata written by [`encode`]. Returns `None`
/// when the metadata is foreign or does not describe `text` exactly.
pub fn decode(text: &str, metadata: &str) -> Option<ClipboardItem> {
    let body = metadata.strip_prefix(PREFIX)?;
    let mut segments = Vec::new();
    let mut at = 0usize;
    let mut previous_whole_line = None::<bool>;
    for part in body.split(',') {
        let mut chars = part.chars();
        let whole_line = match chars.next()? {
            'L' => true,
            'S' => false,
            _ => return None,
        };
        let len: usize = chars.as_str().parse().ok()?;
        if previous_whole_line == Some(false) {
            // Segments are joined with '\n' unless the previous one was a whole line.
            if text.as_bytes().get(at) != Some(&b'\n') {
                return None;
            }
            at += 1;
        }
        let end = at.checked_add(len)?;
        let segment = text.get(at..end)?;
        segments.push(ClipboardSegment {
            text: segment.to_string(),
            whole_line,
        });
        at = end;
        previous_whole_line = Some(whole_line);
    }
    (at == text.len() && !segments.is_empty()).then(|| ClipboardItem {
        text: text.to_string(),
        segments,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(segments: &[(&str, bool)]) -> ClipboardItem {
        let segments: Vec<ClipboardSegment> = segments
            .iter()
            .map(|(t, w)| ClipboardSegment {
                text: t.to_string(),
                whole_line: *w,
            })
            .collect();
        let mut text = String::new();
        for (i, s) in segments.iter().enumerate() {
            if i > 0 && !segments[i - 1].whole_line {
                text.push('\n');
            }
            text.push_str(&s.text);
        }
        ClipboardItem { text, segments }
    }

    #[test]
    fn round_trips() {
        for it in [
            item(&[("alpha", false), ("béta", false), ("", false)]),
            item(&[("line one\n", true), ("line two\n", true)]),
            item(&[("x\n", true), ("y", false)]),
        ] {
            let meta = encode(&it);
            assert_eq!(decode(&it.text, &meta), Some(it.clone()));
        }
    }

    #[test]
    fn rejects_mismatches() {
        let it = item(&[("a", false), ("b", false)]);
        let meta = encode(&it);
        assert!(decode("a\nbc", &meta).is_none());
        assert!(decode("ab", &meta).is_none());
        assert!(decode("a\nb", "other-app").is_none());
        assert!(decode("a\nb", "glint-editor/1:Q1").is_none());
        assert!(
            decode("é", "glint-editor/1:S1").is_none(),
            "not a char boundary"
        );
    }
}
