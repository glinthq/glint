//! Property tests for the pure helpers the UI builds on: highlight-range
//! normalization (fed by fuzzy finders and text search) and keyboard
//! navigation with group headings.

use glint_ui::picker::nav;
use glint_ui::{
    FileType, KeyStyle, char_indices_to_ranges, format_keystroke, normalize_ranges,
    ranges_are_valid,
};
use proptest::prelude::*;

/// Text mixing ASCII, multi-byte letters, emoji, combining marks and CRLF.
fn text() -> impl Strategy<Value = String> {
    proptest::collection::vec(
        prop_oneof![
            Just("a"),
            Just("Z"),
            Just("_"),
            Just("→"),
            Just("ка"),
            Just("🦀"),
            Just("e\u{301}"),
            Just("\r\n"),
            Just("\t"),
            Just(" "),
        ],
        0..24,
    )
    .prop_map(|parts| parts.concat())
}

proptest! {
    #[test]
    fn normalized_ranges_are_valid_and_cover_the_input(
        text in text(),
        ranges in proptest::collection::vec((0usize..80, 0usize..80), 0..12),
    ) {
        let ranges: Vec<_> = ranges.into_iter().map(|(a, b)| a..b).collect();
        let out = normalize_ranges(&text, &ranges);
        prop_assert!(ranges_are_valid(&text, &out));
        // Strictly separated (merged) output.
        for pair in out.windows(2) {
            prop_assert!(pair[0].end < pair[1].start);
        }
        // Every in-bounds, non-empty input byte is still highlighted.
        for r in &ranges {
            for byte in r.start..r.end.min(text.len()) {
                prop_assert!(out.iter().any(|o| o.contains(&byte)), "{byte} lost from {r:?}");
            }
        }
        // And nothing else is: only the rest of a character that was marked in part.
        for (at, ch) in text.char_indices() {
            let place = at..at + ch.len_utf8();
            let meant = ranges
                .iter()
                .any(|r| r.start < r.end && r.start < place.end && place.start < r.end);
            prop_assert_eq!(out.iter().any(|o| o.contains(&at)), meant, "{:?} at {}", ch, at);
        }
        // Idempotent.
        prop_assert_eq!(normalize_ranges(&text, &out), out);
    }

    #[test]
    fn char_indices_map_to_exactly_those_chars(
        text in text(),
        indices in proptest::collection::vec(0usize..40, 0..16),
    ) {
        let out = char_indices_to_ranges(&text, &indices);
        prop_assert!(ranges_are_valid(&text, &out));
        let chars = text.chars().count();
        let mut wanted: Vec<usize> = indices.into_iter().filter(|&ix| ix < chars).collect();
        wanted.sort_unstable();
        wanted.dedup();
        let highlighted: Vec<usize> = text
            .char_indices()
            .enumerate()
            .filter(|(_, (byte, _))| out.iter().any(|r| r.contains(byte)))
            .map(|(ix, _)| ix)
            .collect();
        prop_assert_eq!(highlighted, wanted);
    }

    #[test]
    fn a_step_lands_on_a_row_and_steps_visit_every_row(
        headings in proptest::collection::vec(any::<bool>(), 0..20),
        current in 0usize..25,
        delta in -15isize..15,
        wrap in any::<bool>(),
    ) {
        let count = headings.len();
        let selectable = |ix: usize| !headings[ix];
        let rows: Vec<usize> = (0..count).filter(|&ix| selectable(ix)).collect();
        let landed = nav::step_selectable(current, count, delta, wrap, selectable);
        prop_assert_eq!(landed.is_some(), !rows.is_empty());
        prop_assert!(landed.is_none_or(|ix| rows.contains(&ix)), "{:?}", landed);
        // ↓ again and again goes through every row in order, and then to the first.
        let mut at = nav::step_selectable(0, count, 0, true, selectable);
        for row in rows.iter().chain(rows.first()) {
            prop_assert_eq!(at, Some(*row));
            at = nav::step_selectable(*row, count, 1, true, selectable);
        }
    }

    #[test]
    fn any_text_gets_a_key_label_and_a_file_icon(text in "\\PC{0,40}") {
        // One label a stroke at most.
        let mac = format_keystroke(&text, KeyStyle::Mac);
        let strokes = mac.split(' ').filter(|stroke| !stroke.is_empty()).count();
        prop_assert!(strokes <= text.split_whitespace().count(), "{:?}", mac);
        format_keystroke(&text, KeyStyle::Windows);
        let file = FileType::from_path(&text);
        prop_assert!(!file.glyph().is_empty());
        prop_assert!(file.icon_path().ends_with(".svg"), "{}", file.icon_path());
    }
}
