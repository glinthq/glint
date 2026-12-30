//! The pick list an extension shows (`pick`): its items in Glint's popup, under its title, filtered
//! as other pickers' are. The extension's code waits for the item picked; closing the list answers
//! that nothing was.

use std::sync::mpsc::SyncSender;

use glint_extension_host::PickItem;
use glint_l10n::{Locale, tr};
use glint_platform::num::saturate;
use glint_project::fuzzy_match_paths;
use glint_ui::HighlightedLabel;
use glint_ui::picker::{KeyHint, Picker, PickerDelegate, PickerRow};
use gpui_kit::{AnyElement, Context, DismissEvent, IntoElement, SharedString, Task, Window, div};

/// The [`PickerDelegate`] of an extension's pick list.
pub struct ExtensionPick {
    /// The extension's name, in the footer: the question is not Glint's.
    extension: SharedString,
    locale: Locale,
    title: SharedString,
    items: Vec<PickItem>,
    /// Where the item picked goes. Dropped with the list: nothing was picked.
    answer: Option<SyncSender<Option<u32>>>,
    /// The items listed now, with what the query matched in their labels.
    rows: Vec<(usize, Vec<std::ops::Range<usize>>)>,
    selected: usize,
}

impl ExtensionPick {
    /// The list `extension` asked for. What is picked goes to `answer`, by its place in `items`.
    pub fn new(
        extension: String,
        locale: Locale,
        title: String,
        items: Vec<PickItem>,
        answer: SyncSender<Option<u32>>,
    ) -> Self {
        let mut pick = Self {
            extension: extension.into(),
            locale,
            title: title.into(),
            items,
            answer: Some(answer),
            rows: Vec::new(),
            selected: 0,
        };
        pick.rebuild("");
        pick
    }

    /// The labels of the rows as drawn (tests).
    pub fn row_labels(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|(item, _)| self.items[*item].label.clone())
            .collect()
    }

    fn rebuild(&mut self, query: &str) {
        let query = query.trim();
        self.rows = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(ix, item)| {
                if query.is_empty() {
                    return Some((ix, Vec::new()));
                }
                if let Some(found) = fuzzy_match_paths([item.label.as_str()], query, 1)
                    .into_iter()
                    .next()
                {
                    return Some((ix, found.highlight_ranges()));
                }
                item.detail
                    .as_ref()
                    .is_some_and(|detail| detail.to_lowercase().contains(&query.to_lowercase()))
                    .then(|| (ix, Vec::new()))
            })
            .collect();
        self.selected = 0;
    }
}

impl PickerDelegate for ExtensionPick {
    fn placeholder(&self) -> SharedString {
        self.title.clone()
    }

    fn match_count(&self) -> usize {
        self.rows.len()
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
        self.rebuild(query);
        Task::ready(())
    }

    fn render_match(
        &self,
        ix: usize,
        _selected: bool,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> AnyElement {
        let Some((item, ranges)) = self.rows.get(ix) else {
            return div().into_any_element();
        };
        let item = &self.items[*item];
        let row = PickerRow::new(HighlightedLabel::new(item.label.clone(), ranges.clone()));
        match &item.detail {
            Some(detail) => row.detail(detail.clone()).into_any_element(),
            None => row.into_any_element(),
        }
    }

    fn confirm(&mut self, _secondary: bool, _: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some((item, _)) = self.rows.get(self.selected) else {
            return;
        };
        if let Some(answer) = self.answer.take()
            && answer.try_send(Some(saturate::<u32>(*item))).is_err()
        {
            log::debug!("extensions: nobody waits for this pick");
        }
        cx.emit(DismissEvent);
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        vec![KeyHint::new("enter", tr!(self.locale, "select"))]
    }

    fn breadcrumbs(&self) -> Vec<SharedString> {
        vec![self.extension.clone()]
    }

    fn empty_text(&self) -> SharedString {
        tr!(self.locale, "No matches").into()
    }
}
