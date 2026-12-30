//! A small in-memory [`PickerDelegate`] for galleries, tests and prototypes.
//!
//! Each mode holds a static list of [`DemoItem`]s. Regular modes match with a
//! simple fuzzy subsequence matcher; a text-search mode finds case-insensitive
//! substrings and highlights them with a fill. Real pickers should use
//! `glint-project`'s finder (nucleo) and stream results instead.
//!
//! ```ignore
//! use glint_ui::picker::{DemoDelegate, DemoItem, Picker};
//! let delegate = DemoDelegate::new()
//!     .mode("Go to", "Go to file or symbol", vec![
//!         DemoItem::heading("Recent"),                 // group heading (empty query only)
//!         DemoItem::file("crates/glint-ui/src/lib.rs"),
//!     ])
//!     .text_mode("Text search", "Search text", hits);
//! let picker = cx.new(|cx| Picker::new(delegate, window, cx));
//! ```

use std::ops::Range;
use std::rc::Rc;

use glint_platform::num::saturate;
use gpui_kit::{
    AnyElement, Context, DismissEvent, IntoElement, ParentElement, Pixels, SharedString, Styled,
    Task, Window, div, px,
};

use super::{
    CodeLine, CodePreview, FilterField, KeyHint, Picker, PickerDelegate, PickerRow, ToggleChip,
};
use crate::assets::IconName;
use crate::file_icon::FileIcon;
use crate::highlight::{HighlightedLabel, MatchStyle, char_indices_to_ranges};
use crate::icon::icon;
use crate::icon_button::IconButton;
use crate::kbd::Kbd;
use crate::kind_badge::{KindBadge, SymbolKind};

/// What a demo row shows before its label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DemoLeading {
    /// Nothing.
    None,
    /// A [`FileIcon`] for this path.
    File(SharedString),
    /// A [`KindBadge`].
    Symbol(SymbolKind),
    /// A 14px Lucide icon.
    Icon(IconName),
}

/// One result of a [`DemoDelegate`] mode.
#[derive(Clone, Debug)]
pub struct DemoItem {
    /// The matched text.
    pub label: SharedString,
    /// Dim text after the label.
    pub detail: Option<SharedString>,
    /// Right-aligned location (`element.rs:16`).
    pub location: Option<SharedString>,
    /// Right-aligned keystroke chip (actions).
    pub keystroke: Option<SharedString>,
    /// Leading icon.
    pub leading: DemoLeading,
    /// Footer breadcrumbs when selected.
    pub breadcrumbs: Vec<SharedString>,
    /// Preview lines when selected.
    pub preview: Vec<CodeLine>,
    /// Line number to highlight in the preview.
    pub preview_line: Option<usize>,
    /// A group heading row (shown only while the query is empty).
    pub heading: bool,
}

impl DemoItem {
    /// An item with a label.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            detail: None,
            location: None,
            keystroke: None,
            leading: DemoLeading::None,
            breadcrumbs: Vec::new(),
            preview: Vec::new(),
            preview_line: None,
            heading: false,
        }
    }

    /// A group heading ("RECENT", "FILES"): listed while the query is empty,
    /// skipped by navigation, hidden once the user types.
    pub fn heading(label: impl Into<SharedString>) -> Self {
        Self {
            heading: true,
            ..Self::new(label)
        }
    }

    /// A file item: file name as label, directory as detail, file icon,
    /// path segments as breadcrumbs.
    pub fn file(path: &str) -> Self {
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        let mut item = Self::new(name.to_string());
        if !dir.is_empty() {
            item.detail = Some(dir.to_string().into());
        }
        item.leading = DemoLeading::File(name.to_string().into());
        item.breadcrumbs = path
            .split('/')
            .filter(|s| !s.is_empty())
            .map(|s| SharedString::from(s.to_string()))
            .collect();
        item
    }

    /// Sets the detail text.
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Sets the location text.
    pub fn location(mut self, location: impl Into<SharedString>) -> Self {
        self.location = Some(location.into());
        self
    }

    /// Sets the keystroke chip.
    pub fn keystroke(mut self, keystroke: impl Into<SharedString>) -> Self {
        self.keystroke = Some(keystroke.into());
        self
    }

    /// Sets the leading icon.
    pub fn leading(mut self, leading: DemoLeading) -> Self {
        self.leading = leading;
        self
    }

    /// Sets the breadcrumbs.
    pub fn breadcrumbs<S: Into<SharedString>>(
        mut self,
        crumbs: impl IntoIterator<Item = S>,
    ) -> Self {
        self.breadcrumbs = crumbs.into_iter().map(Into::into).collect();
        self
    }

    /// Sets the preview.
    pub fn preview(mut self, lines: Vec<CodeLine>, current: Option<usize>) -> Self {
        self.preview = lines;
        self.preview_line = current;
        self
    }
}

type StatusFormat = Rc<dyn Fn(usize, usize) -> SharedString>;

struct DemoMode {
    label: SharedString,
    placeholder: SharedString,
    items: Vec<DemoItem>,
    text_search: bool,
    filters: Vec<(SharedString, SharedString, Option<Pixels>)>,
    toggles: Vec<(SharedString, bool)>,
}

/// The result of matching one item.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Match {
    item: usize,
    ranges: Vec<Range<usize>>,
}

/// An in-memory delegate with fuzzy and text-search modes.
pub struct DemoDelegate {
    modes: Vec<DemoMode>,
    active: usize,
    matches: Vec<Match>,
    selected: usize,
    hints: Option<Vec<KeyHint>>,
    status_format: StatusFormat,
    empty_text: SharedString,
    /// The last confirmed item index and whether it was a secondary confirm.
    pub confirmed: Option<(usize, bool)>,
}

impl Default for DemoDelegate {
    fn default() -> Self {
        Self::new()
    }
}

impl DemoDelegate {
    /// A delegate without modes.
    pub fn new() -> Self {
        Self {
            modes: Vec::new(),
            active: 0,
            matches: Vec::new(),
            selected: 0,
            hints: None,
            status_format: Rc::new(|matches, files| {
                format!("{matches} matches in {files} files").into()
            }),
            empty_text: "No matches".into(),
            confirmed: None,
        }
    }

    /// Adds a fuzzy-matched mode.
    pub fn mode(
        mut self,
        label: impl Into<SharedString>,
        placeholder: impl Into<SharedString>,
        items: Vec<DemoItem>,
    ) -> Self {
        self.modes.push(DemoMode {
            label: label.into(),
            placeholder: placeholder.into(),
            items,
            text_search: false,
            filters: Vec::new(),
            toggles: Vec::new(),
        });
        self
    }

    /// Adds a text-search mode (substring matches, fill highlight, status line,
    /// `Aa` `W` `.*` toggles).
    pub fn text_mode(
        mut self,
        label: impl Into<SharedString>,
        placeholder: impl Into<SharedString>,
        items: Vec<DemoItem>,
    ) -> Self {
        self.modes.push(DemoMode {
            label: label.into(),
            placeholder: placeholder.into(),
            items,
            text_search: true,
            filters: Vec::new(),
            toggles: vec![
                ("Aa".into(), false),
                ("W".into(), true),
                (".*".into(), false),
            ],
        });
        self
    }

    /// Adds a filter field to the last added mode.
    pub fn filter(
        mut self,
        label: impl Into<SharedString>,
        value: impl Into<SharedString>,
        width: Option<Pixels>,
    ) -> Self {
        if let Some(mode) = self.modes.last_mut() {
            mode.filters.push((label.into(), value.into(), width));
        }
        self
    }

    /// Selects the initial mode.
    pub fn active_mode_ix(mut self, ix: usize) -> Self {
        self.active = ix.min(self.modes.len().saturating_sub(1));
        self
    }

    /// Replaces the footer key hints.
    pub fn hints(mut self, hints: Vec<KeyHint>) -> Self {
        self.hints = Some(hints);
        self
    }

    /// Formats the text-search status line from (matches, files).
    pub fn status_format(
        mut self,
        format: impl Fn(usize, usize) -> SharedString + 'static,
    ) -> Self {
        self.status_format = Rc::new(format);
        self
    }

    /// Text shown when nothing matches.
    pub fn empty(mut self, text: impl Into<SharedString>) -> Self {
        self.empty_text = text.into();
        self
    }

    /// Labels of the current matches, in order (for tests).
    pub fn match_labels(&self) -> Vec<SharedString> {
        let Some(mode) = self.modes.get(self.active) else {
            return Vec::new();
        };
        self.matches
            .iter()
            .filter_map(|m| mode.items.get(m.item).map(|item| item.label.clone()))
            .collect()
    }

    fn current_mode(&self) -> Option<&DemoMode> {
        self.modes.get(self.active)
    }

    fn selected_item(&self) -> Option<&DemoItem> {
        let mode = self.current_mode()?;
        let m = self.matches.get(self.selected)?;
        mode.items.get(m.item)
    }

    fn compute(&self, query: &str) -> Vec<Match> {
        let Some(mode) = self.current_mode() else {
            return Vec::new();
        };
        let query = query.trim();
        if mode.text_search {
            if query.is_empty() {
                return Vec::new();
            }
            return mode
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| !item.heading)
                .filter_map(|(ix, item)| {
                    let ranges = find_all(&item.label, query);
                    (!ranges.is_empty()).then_some(Match { item: ix, ranges })
                })
                .collect();
        }
        if query.is_empty() {
            return (0..mode.items.len())
                .map(|item| Match {
                    item,
                    ranges: Vec::new(),
                })
                .collect();
        }
        let mut scored: Vec<(i32, Match)> = mode
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| !item.heading)
            .filter_map(|(ix, item)| {
                fuzzy_match(query, &item.label).map(|(score, indices)| {
                    (
                        score,
                        Match {
                            item: ix,
                            ranges: char_indices_to_ranges(&item.label, &indices),
                        },
                    )
                })
            })
            .collect();
        // Stable: equal scores keep the original order.
        scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        scored.into_iter().map(|(_, m)| m).collect()
    }
}

/// Case-insensitive (ASCII) substring occurrences of `needle` in `haystack`.
pub fn find_all(haystack: &str, needle: &str) -> Vec<Range<usize>> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return Vec::new();
    }
    let hay = haystack.to_ascii_lowercase();
    let needle = needle.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(pos) = hay.get(from..).and_then(|rest| rest.find(&needle)) {
        let start = from + pos;
        let end = start + needle.len();
        out.push(start..end);
        from = end;
    }
    out
}

/// A small fuzzy subsequence matcher: every query char must appear in order
/// (case-insensitive). Returns a score (higher is better) and the matched char
/// indices. Consecutive matches and word starts score higher.
pub fn fuzzy_match(query: &str, text: &str) -> Option<(i32, Vec<usize>)> {
    let query: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if query.is_empty() {
        return Some((0, Vec::new()));
    }
    let chars: Vec<char> = text.chars().collect();
    let mut indices = Vec::with_capacity(query.len());
    let mut qi = 0;
    let mut score = 0i32;
    let mut prev_match: Option<usize> = None;
    for (ix, &ch) in chars.iter().enumerate() {
        if qi == query.len() {
            break;
        }
        if ch.to_lowercase().eq(std::iter::once(query[qi])) {
            score += 10;
            if prev_match.is_some_and(|p| p + 1 == ix) {
                score += 15;
            }
            let word_start = ix == 0
                || matches!(chars[ix - 1], '/' | '_' | '-' | '.' | ' ' | ':')
                || (chars[ix - 1].is_lowercase() && ch.is_uppercase());
            if word_start {
                score += 10;
            }
            if let Some(p) = prev_match {
                score -= saturate::<i32>((ix - p - 1).min(10));
            }
            indices.push(ix);
            prev_match = Some(ix);
            qi += 1;
        }
    }
    (qi == query.len()).then_some((score, indices))
}

impl PickerDelegate for DemoDelegate {
    fn modes(&self) -> Vec<SharedString> {
        self.modes.iter().map(|m| m.label.clone()).collect()
    }

    fn active_mode(&self) -> usize {
        self.active
    }

    fn set_active_mode(&mut self, ix: usize, _: &mut Window, _: &mut Context<Picker<Self>>) {
        if ix < self.modes.len() {
            self.active = ix;
            self.selected = 0;
        }
    }

    fn placeholder(&self) -> SharedString {
        self.current_mode()
            .map(|m| m.placeholder.clone())
            .unwrap_or_default()
    }

    fn match_count(&self) -> usize {
        self.matches.len()
    }

    fn section_header(&self, ix: usize) -> Option<SharedString> {
        let mode = self.current_mode()?;
        let item = mode.items.get(self.matches.get(ix)?.item)?;
        item.heading.then(|| item.label.clone())
    }

    fn selected_index(&self) -> usize {
        self.selected
    }

    fn set_selected_index(&mut self, ix: usize, _: &mut Window, _: &mut Context<Picker<Self>>) {
        self.selected = ix;
    }

    fn update_matches(
        &mut self,
        query: &str,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        self.matches = self.compute(query);
        self.selected = 0;
        Task::ready(())
    }

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> AnyElement {
        let Some((mode, m)) = self.current_mode().zip(self.matches.get(ix)) else {
            return div().into_any_element();
        };
        let Some(item) = mode.items.get(m.item) else {
            return div().into_any_element();
        };
        let style = if mode.text_search {
            MatchStyle::Fill
        } else {
            MatchStyle::Text
        };
        let mut row = PickerRow::new(
            HighlightedLabel::new(item.label.clone(), m.ranges.clone()).match_style(style),
        );
        row = match &item.leading {
            DemoLeading::None => row,
            DemoLeading::File(path) => row.leading(FileIcon::for_path(path)),
            DemoLeading::Symbol(kind) => row.leading(KindBadge::new(*kind)),
            DemoLeading::Icon(name) => row.leading(LeadingIcon(*name)),
        };
        if let Some(detail) = &item.detail {
            row = row.detail(detail.clone());
        }
        if let Some(keystroke) = &item.keystroke {
            row = row.trailing(Kbd::keystroke(keystroke));
        } else if let Some(location) = &item.location {
            row = row.selected(selected).trailing_text(location.clone());
        }
        row.into_any_element()
    }

    fn confirm(&mut self, secondary: bool, _: &mut Window, cx: &mut Context<Picker<Self>>) {
        // The picker asks only with a row that can be chosen.
        self.confirmed = Some((self.matches[self.selected].item, secondary));
        cx.emit(DismissEvent);
    }

    fn render_header_actions(
        &self,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> Option<AnyElement> {
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(IconButton::new("picker-dock", IconName::PanelBottom))
                .child(IconButton::new("picker-expand", IconName::Maximize2))
                .into_any_element(),
        )
    }

    fn render_input_suffix(
        &self,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> Option<AnyElement> {
        let mode = self.current_mode()?;
        if mode.toggles.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                .children(mode.toggles.iter().enumerate().map(|(ix, (label, on))| {
                    ToggleChip::new(("picker-toggle", ix), label.clone(), *on)
                }))
                .into_any_element(),
        )
    }

    fn render_filters(&self, _: &mut Window, _: &mut Context<Picker<Self>>) -> Option<AnyElement> {
        let mode = self.current_mode()?;
        if mode.filters.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .gap(px(8.))
                .children(mode.filters.iter().map(|(label, value, width)| {
                    let field = FilterField::new(label.clone(), value.clone());
                    match width {
                        Some(width) => field.width(*width),
                        None => field,
                    }
                }))
                .into_any_element(),
        )
    }

    fn status(&self) -> Option<SharedString> {
        let mode = self.current_mode()?;
        if !mode.text_search || self.matches.is_empty() {
            return None;
        }
        let mut files: Vec<&str> = self
            .matches
            .iter()
            .filter_map(|m| mode.items.get(m.item))
            .filter_map(|item| item.location.as_deref())
            .map(|loc| loc.split(':').next().unwrap_or(loc))
            .collect();
        files.sort_unstable();
        files.dedup();
        let hits: usize = self.matches.iter().map(|m| m.ranges.len()).sum();
        Some((self.status_format)(hits, files.len()))
    }

    fn render_preview(&self, _: &mut Window, _: &mut Context<Picker<Self>>) -> Option<AnyElement> {
        let item = self.selected_item()?;
        if item.preview.is_empty() {
            return None;
        }
        Some(CodePreview::new(item.preview.clone(), item.preview_line).into_any_element())
    }

    fn breadcrumbs(&self) -> Vec<SharedString> {
        self.selected_item()
            .map(|item| item.breadcrumbs.clone())
            .unwrap_or_default()
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        self.hints.clone().unwrap_or_else(|| {
            vec![
                KeyHint::new("enter", "open"),
                KeyHint::new("secondary-enter", "in panel"),
                KeyHint::new("tab", "mode"),
            ]
        })
    }

    fn empty_text(&self) -> SharedString {
        self.empty_text.clone()
    }

    fn max_visible_rows(&self) -> usize {
        if self
            .selected_item()
            .is_some_and(|item| !item.preview.is_empty())
        {
            6
        } else {
            10
        }
    }
}

#[derive(IntoElement)]
struct LeadingIcon(IconName);

impl gpui_kit::RenderOnce for LeadingIcon {
    fn render(self, _: &mut Window, cx: &mut gpui_kit::App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        div()
            .flex()
            .flex_none()
            .w(px(14.))
            .child(icon(self.0, px(14.), t.text.muted))
    }
}
