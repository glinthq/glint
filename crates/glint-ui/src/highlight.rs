//! Match-highlighted labels for pickers, completion and search results.
//!
//! Fuzzy matchers (e.g. `glint-project`'s finder) report matched **char
//! indices**; text search reports **byte ranges**. Both are normalized here into
//! sorted, merged, char-boundary-aligned byte ranges that GPUI's `StyledText`
//! accepts.
//!
//! ```
//! use glint_ui::{HighlightedLabel, MatchStyle, char_indices_to_ranges};
//! let search = HighlightedLabel::new("visible_rows", vec![0..7])   // byte ranges
//!     .match_style(MatchStyle::Fill);
//! let fuzzy = HighlightedLabel::from_char_indices("日本語", &[0, 1]); // char positions
//! assert_eq!(fuzzy.ranges(), &[0..6]);                                // → byte ranges
//! assert_eq!(char_indices_to_ranges("a→b", &[1, 2]), vec![1..5]);
//! # let _ = search;
//! ```

use std::ops::Range;

use gpui_kit::{
    App, FontWeight, HighlightStyle, Hsla, IntoElement, ParentElement, RenderOnce, SharedString,
    Styled, StyledText, Window, div,
};

/// Converts matched char indices into merged byte ranges of `text`.
///
/// Out-of-range indices are ignored; duplicates and unsorted input are fine.
pub fn char_indices_to_ranges(text: &str, indices: &[usize]) -> Vec<Range<usize>> {
    if indices.is_empty() || text.is_empty() {
        return Vec::new();
    }
    let mut sorted: Vec<usize> = indices.to_vec();
    sorted.sort_unstable();
    sorted.dedup();

    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut wanted = sorted.into_iter().peekable();
    for (char_ix, (byte_ix, ch)) in text.char_indices().enumerate() {
        let Some(&next) = wanted.peek() else { break };
        if next != char_ix {
            continue;
        }
        wanted.next();
        let end = byte_ix + ch.len_utf8();
        match ranges.last_mut() {
            Some(last) if last.end == byte_ix => last.end = end,
            _ => ranges.push(byte_ix..end),
        }
    }
    ranges
}

/// Sorts, clamps, snaps to char boundaries and merges byte ranges so they can
/// be passed to `StyledText::with_highlights`.
pub fn normalize_ranges(text: &str, ranges: &[Range<usize>]) -> Vec<Range<usize>> {
    let len = text.len();
    let floor = |mut ix: usize| {
        ix = ix.min(len);
        while ix > 0 && !text.is_char_boundary(ix) {
            ix -= 1;
        }
        ix
    };
    let ceil = |mut ix: usize| {
        ix = ix.min(len);
        while ix < len && !text.is_char_boundary(ix) {
            ix += 1;
        }
        ix
    };
    let mut clean: Vec<Range<usize>> = ranges
        .iter()
        .filter(|r| r.start < r.end)
        .map(|r| floor(r.start)..ceil(r.end))
        .filter(|r| r.start < r.end)
        .collect();
    clean.sort_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(clean.len());
    for r in clean {
        match merged.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => merged.push(r),
        }
    }
    merged
}

/// Whether `ranges` can be passed to `StyledText::with_highlights` as-is:
/// non-empty, sorted, non-overlapping (adjacent is fine), within `text` and on
/// char boundaries.
pub fn ranges_are_valid<'a>(
    text: &str,
    ranges: impl IntoIterator<Item = &'a Range<usize>>,
) -> bool {
    let mut prev_end = 0;
    for r in ranges {
        if r.start >= r.end
            || r.start < prev_end
            || r.end > text.len()
            || !text.is_char_boundary(r.start)
            || !text.is_char_boundary(r.end)
        {
            return false;
        }
        prev_end = r.end;
    }
    true
}

/// How matched characters are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MatchStyle {
    /// Accent color + semibold (completion, fuzzy file names).
    #[default]
    Text,
    /// Amber find-match background behind primary text (text search hits, code).
    Fill,
}

/// A single-line label with highlighted ranges.
///
/// shadcn: none: a label with its fuzzy-match characters marked.
#[derive(IntoElement)]
pub struct HighlightedLabel {
    text: SharedString,
    ranges: Vec<Range<usize>>,
    style: MatchStyle,
    color: Option<Hsla>,
}

impl HighlightedLabel {
    /// A label with highlighted byte ranges (normalized internally).
    pub fn new(text: impl Into<SharedString>, ranges: Vec<Range<usize>>) -> Self {
        let text = text.into();
        let ranges = normalize_ranges(&text, &ranges);
        Self {
            text,
            ranges,
            style: MatchStyle::default(),
            color: None,
        }
    }

    /// A label whose matched characters are given as char indices.
    pub fn from_char_indices(text: impl Into<SharedString>, indices: &[usize]) -> Self {
        let text = text.into();
        let ranges = char_indices_to_ranges(&text, indices);
        Self {
            text,
            ranges,
            style: MatchStyle::default(),
            color: None,
        }
    }

    /// How matches are drawn.
    pub fn match_style(mut self, style: MatchStyle) -> Self {
        self.style = style;
        self
    }

    /// Base text color (inherits by default).
    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }

    /// The normalized highlight ranges.
    pub fn ranges(&self) -> &[Range<usize>] {
        &self.ranges
    }
}

/// The GPUI highlight for a match, from theme tokens.
pub fn match_highlight(style: MatchStyle, t: &glint_theme::Theme) -> HighlightStyle {
    match style {
        MatchStyle::Text => HighlightStyle {
            color: Some(t.text.matched),
            font_weight: Some(FontWeight::SEMIBOLD),
            ..Default::default()
        },
        // Matches inside code (search results, previews) look like the editor's find
        // matches: amber, never an emerald fill.
        MatchStyle::Fill => HighlightStyle {
            color: Some(t.text.primary),
            background_color: Some(t.editor.find_match),
            ..Default::default()
        },
    }
}

impl RenderOnce for HighlightedLabel {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let highlight = match_highlight(self.style, t);
        let styled = StyledText::new(self.text)
            .with_highlights(self.ranges.into_iter().map(|r| (r, highlight)));
        let mut el = div().min_w_0().truncate();
        if let Some(color) = self.color {
            el = el.text_color(color);
        }
        el.child(styled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(clippy::single_range_in_vec_init)]
    fn validity_check_accepts_adjacent_and_rejects_bad_ranges() {
        assert!(ranges_are_valid("abcd", &[0..1, 1..2, 3..4]));
        assert!(ranges_are_valid("abcd", &[]));
        assert!(!ranges_are_valid("abcd", &[1..2, 0..1]));
        assert!(!ranges_are_valid("abcd", &[0..2, 1..3]));
        assert!(!ranges_are_valid("abcd", &[2..2]));
        assert!(!ranges_are_valid("abcd", &[3..5]));
        assert!(!ranges_are_valid("a→b", &[1..2]));
    }
}
