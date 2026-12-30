//! Property tests: rope conversions, change-set algebra and mapping,
//! tree-sitter edit records, selection normalization, search, graphemes.

use glint_platform::num::signed_diff;
use glint_text::{
    Bias, Buffer, ChangeSet, EditKind, Editor, Point, PointUtf16, Rope, RopeExt, SearchQuery,
    Searcher, Selection, SelectionSet, TextEdit,
};
use proptest::prelude::*;
use unicode_segmentation::UnicodeSegmentation;

/// Characters that exercise multi-byte encodings, surrogate pairs, combining
/// marks, ZWJ sequences, flags and line breaks.
fn text_char() -> impl Strategy<Value = char> {
    prop_oneof![
        8 => prop::sample::select(vec!['a', 'b', 'z', ' ', '_', '.', '(', ')']),
        3 => Just('\n'),
        1 => Just('\t'),
        1 => Just('é'),
        1 => Just('\u{301}'),
        1 => Just('中'),
        1 => Just('😀'),
        1 => Just('\u{200d}'),
        1 => Just('🇩'),
        1 => Just('🇪'),
        1 => Just('\u{1f3fd}'),
    ]
}

fn text(max: usize) -> impl Strategy<Value = String> {
    prop::collection::vec(text_char(), 0..max).prop_map(|v| v.into_iter().collect())
}

fn char_boundaries(s: &str) -> Vec<usize> {
    s.char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(s.len()))
        .collect()
}

/// Random valid change set for `s`: sorted disjoint ranges on char
/// boundaries with random replacement texts.
fn change_set_for(s: String) -> impl Strategy<Value = (String, ChangeSet)> {
    let bounds = char_boundaries(&s);
    let n = bounds.len();
    (
        prop::collection::vec((0..n, 0..n, text(6)), 0..6),
        Just(s),
        Just(bounds),
    )
        .prop_map(|(raw, s, bounds)| {
            let mut ranges: Vec<(usize, usize, String)> = raw
                .into_iter()
                .map(|(a, b, t)| {
                    let (a, b) = if a <= b { (a, b) } else { (b, a) };
                    (bounds[a], bounds[b], t)
                })
                .collect();
            ranges.sort_by_key(|r| (r.0, r.1));
            let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
            let mut last_end = 0;
            for (a, b, t) in ranges {
                if a < last_end {
                    continue;
                }
                last_end = b;
                edits.push((a..b, t));
            }
            let cs = ChangeSet::from_edits(edits).expect("valid by construction");
            (s, cs)
        })
}

fn point_of(s: &str, offset: usize) -> Point {
    let before = &s[..offset];
    let row = before.matches('\n').count();
    let col = offset - before.rfind('\n').map_or(0, |i| i + 1);
    Point::new(row, col)
}

/// Replays tree-sitter edits on a model of the old text and checks every
/// field against the intermediate texts.
fn check_text_edits(old: &str, new: &str, edits: &[TextEdit]) -> Result<(), TestCaseError> {
    let mut model = old.to_string();
    for e in edits {
        prop_assert!(e.start_byte <= e.old_end_byte && e.old_end_byte <= model.len());
        prop_assert_eq!(e.start_point, point_of(&model, e.start_byte));
        prop_assert_eq!(e.old_end_point, point_of(&model, e.old_end_byte));
        let inserted = &new[e.start_byte..e.new_end_byte];
        model.replace_range(e.start_byte..e.old_end_byte, inserted);
        prop_assert_eq!(e.new_end_point, point_of(&model, e.new_end_byte));
    }
    prop_assert_eq!(model, new);
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn rope_conversions_match_string_model(s in text(120)) {
        let rope = Rope::from_str(&s);
        prop_assert_eq!(rope.line_count(), s.matches('\n').count() + 1);
        for offset in char_boundaries(&s) {
            let p = rope.offset_to_point(offset);
            prop_assert_eq!(p, point_of(&s, offset));
            prop_assert_eq!(rope.point_to_offset(p), offset);
            let line_start = offset - p.column;
            let col16 = s[line_start..offset].encode_utf16().count();
            prop_assert_eq!(rope.offset_to_point_utf16(offset), PointUtf16::new(p.row, col16));
            prop_assert_eq!(rope.point_utf16_to_offset(PointUtf16::new(p.row, col16)), offset);
            prop_assert_eq!(rope.offset_to_utf16(offset), s[..offset].encode_utf16().count());
            prop_assert_eq!(rope.utf16_to_offset(rope.offset_to_utf16(offset)), offset);
            prop_assert_eq!(rope.char_column(offset), s[line_start..offset].chars().count());
            prop_assert_eq!(rope.char_index_to_offset(rope.offset_to_char_index(offset)), offset);
        }
        // Clamping never panics.
        for o in [s.len() + 1, s.len() + 100, usize::MAX / 2] {
            let _ = rope.offset_to_point(o);
            let _ = rope.offset_to_point_utf16(o);
            let _ = rope.display_column(o, 4);
            let _ = rope.next_grapheme_boundary(o);
            let _ = rope.prev_grapheme_boundary(o);
        }
        let _ = rope.point_to_offset(Point::new(usize::MAX, usize::MAX));
        let _ = rope.point_utf16_to_offset(PointUtf16::new(usize::MAX, usize::MAX));
    }

    #[test]
    fn grapheme_boundaries_match_unicode_segmentation(unit in text(60), reps in 1usize..40) {
        let s = unit.repeat(reps);
        let rope = Rope::from_str(&s);
        let bounds: Vec<usize> = s.grapheme_indices(true).map(|(i, _)| i).chain(std::iter::once(s.len())).collect();
        for w in bounds.windows(2) {
            prop_assert_eq!(rope.next_grapheme_boundary(w[0]), w[1]);
            prop_assert_eq!(rope.prev_grapheme_boundary(w[1]), w[0]);
        }
    }

    #[test]
    fn apply_matches_string_model((s, cs) in text(80).prop_flat_map(change_set_for)) {
        let expected = cs.apply_to_string(&s);
        prop_assert_eq!(signed_diff(expected.len(), s.len()), cs.len_delta());
        let mut buffer = Buffer::from_str(&s);
        let applied = buffer.edit(cs).unwrap();
        prop_assert_eq!(&buffer.text().to_string(), &expected);
        check_text_edits(&s, &expected, &applied.edits)?;
        // The undo restores the old text and says so to tree-sitter too.
        if let Some(undone) = buffer.undo() {
            check_text_edits(&expected, &s, &undone.applied.edits)?;
        }
        prop_assert_eq!(buffer.text().to_string(), s);
    }

    #[test]
    fn compose_is_sequential_application(
        (s, a, b) in text(60)
            .prop_flat_map(change_set_for)
            .prop_flat_map(|(s, a)| {
                let mid = a.apply_to_string(&s);
                (Just(s), Just(a), change_set_for(mid).prop_map(|(_, b)| b))
            })
    ) {
        let mid = a.apply_to_string(&s);
        let end = b.apply_to_string(&mid);
        prop_assert_eq!(&a.compose(&b).apply_to_string(&s), &end);
        // Two edits that are one undo step: their inverses are composed the other way round.
        let mut editor = Editor::from_str(&s);
        editor.transaction(|editor| {
            editor.apply_changes(a, EditKind::Other).unwrap();
            editor.apply_changes(b, EditKind::Other).unwrap();
        });
        prop_assert_eq!(&editor.text(), &end);
        while editor.undo().is_some() {}
        prop_assert_eq!(&editor.text(), &s);
        // A letter typed after another becomes one insertion with it.
        let at = s.len();
        let typed = ChangeSet::insert(at, "a").compose(&ChangeSet::insert(at + 1, "b"));
        prop_assert_eq!(typed, ChangeSet::insert(at, "ab"));
    }

    #[test]
    fn mapping_is_monotonic_and_keeps_untouched_text((s, cs) in text(80).prop_flat_map(change_set_for)) {
        let new = cs.apply_to_string(&s);
        let bounds = char_boundaries(&s);
        for bias in [Bias::Left, Bias::Right] {
            let mapped: Vec<usize> = bounds.iter().map(|&o| cs.map_offset(o, bias)).collect();
            prop_assert!(mapped.windows(2).all(|w| w[0] <= w[1]), "not monotonic: {:?}", mapped);
            prop_assert!(mapped.iter().all(|&m| m <= new.len() && new.is_char_boundary(m)));
        }
        for &o in &bounds {
            let touched = cs.edits().iter().any(|e| e.range.start <= o && o <= e.range.end);
            if !touched {
                let m = cs.map_offset(o, Bias::Left);
                prop_assert_eq!(m, cs.map_offset(o, Bias::Right));
                prop_assert_eq!(s[o..].chars().next(), new[m..].chars().next());
                prop_assert_eq!(s[..o].chars().next_back(), new[..m].chars().next_back());
            }
            if let Some(m) = cs.map_char(o) {
                prop_assert_eq!(s[o..].chars().next(), new[m..].chars().next());
            }
        }
    }

    #[test]
    fn selection_sets_are_normalized(
        raw in prop::collection::vec((0usize..40, 0usize..40), 1..12),
        primary in 0usize..12,
    ) {
        let sels: Vec<Selection> = raw.iter().map(|&(a, h)| Selection::new(a, h)).collect();
        let set = SelectionSet::from_selections(sels.clone(), primary);
        let out = set.as_slice();
        prop_assert!(!out.is_empty());
        prop_assert!(set.primary_index() < out.len());
        prop_assert!(set.newest_index() < out.len());
        for w in out.windows(2) {
            let (a, b) = (w[0], w[1]);
            if a.is_empty() || b.is_empty() {
                prop_assert!(b.start() > a.end(), "touching caret not merged: {:?}", out);
            } else {
                prop_assert!(b.start() >= a.end(), "overlap not merged: {:?}", out);
            }
        }
        // Every input range is covered by some output selection.
        for s in &sels {
            prop_assert!(out.iter().any(|o| o.start() <= s.start() && s.end() <= o.end()));
        }
        // The primary selection covers the requested primary input.
        let want = sels[primary.min(sels.len() - 1)];
        let p = set.primary();
        prop_assert!(p.start() <= want.start() && want.end() <= p.end());
        // Normalizing again changes nothing.
        let again = SelectionSet::from_parts(out.iter().copied(), set.primary_index(), set.newest_index());
        prop_assert_eq!(again, set);
    }

    #[test]
    fn literal_search_matches_str_model(
        hay in prop::collection::vec(prop::sample::select(vec!['a', 'b', 'é', '\n', ' ']), 0..200),
        needle in prop::collection::vec(prop::sample::select(vec!['a', 'b', 'é', ' ']), 1..4),
    ) {
        let hay: String = hay.into_iter().collect();
        let needle: String = needle.into_iter().collect();
        let rope = Rope::from_str(&hay);
        let s = Searcher::new(&SearchQuery::literal(needle.clone())).unwrap();
        let got = s.find_all(&rope, 0..rope.len(), usize::MAX);
        let want: Vec<std::ops::Range<usize>> =
            hay.match_indices(&needle).map(|(i, m)| i..i + m.len()).collect();
        prop_assert_eq!(&got, &want);
        if let Some(last) = want.last() {
            prop_assert_eq!(s.find_prev(&rope, rope.len(), false), Some(last.clone()));
            prop_assert_eq!(s.find_next(&rope, 0, false), Some(want[0].clone()));
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Long case-insensitive literals take a prefix-regex + fold-compare
    /// path; it must agree with a full case-insensitive regex.
    #[test]
    fn long_case_insensitive_literal_agrees_with_regex(
        unit in prop::collection::vec(prop::sample::select(vec!['a', 'B', 'é', 'Ä', 'ä', ' ', '\n', 'k', 'K']), 1..12),
        reps in 30usize..60,
        noise in prop::collection::vec(prop::sample::select(vec!['a', 'b', 'É', 'x', '\n']), 0..20),
        flip in any::<u64>(),
    ) {
        let unit: String = unit.into_iter().collect();
        let needle = unit.repeat(reps);
        prop_assume!(needle.chars().count() > 300);
        // The haystack holds the needle with random case changes.
        let flipped: String = needle
            .chars()
            .enumerate()
            .map(|(i, c)| if flip >> (i % 64) & 1 == 1 { c.to_uppercase().next().unwrap_or(c) } else { c })
            .collect();
        let noise: String = noise.into_iter().collect();
        let hay = format!("{noise}{flipped}{noise}{needle}{noise}");
        let rope = Rope::from_str(&hay);
        let fast = Searcher::new(&SearchQuery::literal(needle.clone()).case_sensitive(false)).unwrap();
        let slow = Searcher::new(
            &SearchQuery::regex(regex_escape(&needle)).case_sensitive(false),
        )
        .unwrap();
        prop_assert_eq!(
            fast.find_all(&rope, 0..rope.len(), usize::MAX),
            slow.find_all(&rope, 0..rope.len(), usize::MAX)
        );
    }
}

/// Escapes regex metacharacters (the test needles only contain letters,
/// spaces and newlines, so only the newline needs care).
fn regex_escape(s: &str) -> String {
    s.replace('\n', "\\n")
}
