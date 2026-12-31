//! "Add over SSH": the hosts of `~/.ssh/config` and the target typed, checked in one step
//! ([`crate::add_machine`]), with a row for each thing that keeps the machine from taking tasks.
//!
//! The rows are made by the workspace from what it knows ([`Row`]); the picker draws them, filters
//! them by the query and hands a chosen row's [`Act`] back.

use std::rc::Rc;

use glint_l10n::{Locale, tr};
use glint_ui::picker::{KeyHint, Picker, PickerDelegate, PickerRow};
use glint_ui::{HighlightedLabel, IconName, icon};
use gpui_kit::{AnyElement, Context, IntoElement, SharedString, Task, Window, div, px};

/// What a row does when chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    /// Nothing: the row only says something.
    Nothing,
    /// Check and add this target.
    Target(String),
    /// Put this on the clipboard.
    Copy(String),
}

/// One row of the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// What it says.
    pub label: String,
    /// The muted words after it.
    pub detail: String,
    /// The words at its end (a button's: "Install", "Disconnect").
    pub trailing: String,
    /// Its icon.
    pub icon: IconName,
    /// A group heading instead of a row.
    pub heading: bool,
    /// Typing filters it out (a fixed row is always there).
    pub filtered: bool,
    /// What choosing it does.
    pub act: Act,
}

impl Row {
    /// A row saying `label` that does `act`.
    pub fn new(label: impl Into<String>, icon: IconName, act: Act) -> Row {
        Row {
            label: label.into(),
            detail: String::new(),
            trailing: String::new(),
            icon,
            heading: false,
            filtered: false,
            act,
        }
    }

    /// A group heading.
    pub fn heading(label: impl Into<String>) -> Row {
        Row {
            heading: true,
            ..Row::new(label, IconName::Dot, Act::Nothing)
        }
    }

    /// With muted words after it.
    pub fn detail(mut self, detail: impl Into<String>) -> Row {
        self.detail = detail.into();
        self
    }

    /// With words at its end.
    pub fn trailing(mut self, trailing: impl Into<String>) -> Row {
        self.trailing = trailing.into();
        self
    }

    /// Typing filters it.
    pub fn filtered(mut self) -> Row {
        self.filtered = true;
        self
    }
}

/// What a chosen row's act is handed to.
pub type SshHost = Rc<dyn Fn(Act, &mut Window, &mut gpui_kit::App)>;

/// The [`PickerDelegate`] of the page.
pub struct SshPicker {
    host: Option<SshHost>,
    locale: Locale,
    rows: Vec<Row>,
    /// The rows shown, as indexes into `rows`.
    shown: Vec<usize>,
    selected: usize,
    query: String,
    /// The status line above the rows.
    status: Option<String>,
}

impl SshPicker {
    /// The page, speaking `locale`, its acts handed to `host`.
    pub fn new(host: Option<SshHost>, locale: Locale) -> Self {
        SshPicker {
            host,
            locale,
            rows: Vec::new(),
            shown: Vec::new(),
            selected: 0,
            query: String::new(),
            status: None,
        }
    }

    /// The query typed now.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Replaces the rows and the status line, keeping the selection where it can; whether anything
    /// changed.
    pub fn set(&mut self, rows: Vec<Row>, status: Option<String>) -> bool {
        if self.rows == rows && self.status == status {
            return false;
        }
        let was = self
            .shown
            .get(self.selected)
            .and_then(|ix| self.rows.get(*ix))
            .map(|row| row.act.clone());
        self.rows = rows;
        self.status = status;
        self.filter();
        if let Some(was) = was
            && let Some(at) = self.shown.iter().position(|ix| self.rows[*ix].act == was)
        {
            self.selected = at;
        }
        true
    }

    /// The rows as shown, a heading in capitals, each with its detail and trailing words
    /// (tests).
    pub fn row_texts(&self) -> Vec<String> {
        self.shown
            .iter()
            .map(|ix| {
                let row = &self.rows[*ix];
                if row.heading {
                    return row.label.to_uppercase();
                }
                [
                    row.label.as_str(),
                    row.detail.as_str(),
                    row.trailing.as_str(),
                ]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · ")
            })
            .collect()
    }

    /// The status line (tests).
    pub fn status_text(&self) -> Option<&str> {
        self.status.as_deref()
    }

    /// The act of the row `label` starts with (tests and scenes).
    pub fn act_of(&self, label: &str) -> Option<Act> {
        self.rows
            .iter()
            .find(|row| !row.heading && row.label.starts_with(label))
            .map(|row| row.act.clone())
    }

    fn filter(&mut self) {
        let query = self.query.trim().to_lowercase();
        let keep = |row: &Row| {
            !row.filtered
                || query.is_empty()
                || row.label.to_lowercase().contains(&query)
                || row.detail.to_lowercase().contains(&query)
        };
        self.shown = (0..self.rows.len())
            .filter(|ix| keep(&self.rows[*ix]))
            .collect();
        // A heading with nothing under it goes too.
        let rows = &self.rows;
        let shown = self.shown.clone();
        self.shown = shown
            .iter()
            .enumerate()
            .filter(|(at, ix)| {
                !rows[**ix].heading || shown.get(at + 1).is_some_and(|next| !rows[*next].heading)
            })
            .map(|(_, ix)| *ix)
            .collect();
        self.selected = self
            .shown
            .iter()
            .position(|ix| !self.rows[*ix].heading)
            .unwrap_or(0);
    }

    fn hand(&self, act: Act, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        if let Some(host) = self.host.clone() {
            window.defer(cx, move |window, cx| host(act, window, cx));
        }
    }
}

impl PickerDelegate for SshPicker {
    fn modes(&self) -> Vec<SharedString> {
        vec![tr!(self.locale, "Add over SSH").into()]
    }

    fn placeholder(&self) -> SharedString {
        tr!(
            self.locale,
            "Pick a host from ~/.ssh/config, or type user@host"
        )
        .into()
    }

    fn match_count(&self) -> usize {
        self.shown.len()
    }

    fn selected_index(&self) -> usize {
        self.selected
    }

    fn set_selected_index(&mut self, ix: usize, _: &mut Window, _: &mut Context<Picker<Self>>) {
        self.selected = ix;
    }

    fn section_header(&self, ix: usize) -> Option<SharedString> {
        let row = &self.rows[*self.shown.get(ix)?];
        row.heading.then(|| row.label.clone().into())
    }

    fn update_matches(
        &mut self,
        query: &str,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        self.query = query.to_string();
        self.filter();
        Task::ready(())
    }

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        _: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx);
        let Some(row) = self.shown.get(ix).and_then(|ix| self.rows.get(*ix)) else {
            return div().into_any_element();
        };
        let mut drawn = PickerRow::new(HighlightedLabel::new(row.label.clone(), Vec::new()))
            .leading(icon(row.icon, px(14.), t.text.primary));
        if !row.detail.is_empty() {
            drawn = drawn.detail(row.detail.clone());
        }
        if !row.trailing.is_empty() {
            drawn = drawn.selected(selected).trailing_text(row.trailing.clone());
        }
        drawn.into_any_element()
    }

    fn confirm(&mut self, _secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let act = self
            .shown
            .get(self.selected)
            .and_then(|ix| self.rows.get(*ix))
            .map(|row| row.act.clone());
        match act {
            None | Some(Act::Nothing) => {}
            Some(act) => self.hand(act, window, cx),
        }
    }

    fn status(&self) -> Option<SharedString> {
        self.status.clone().map(Into::into)
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        vec![KeyHint::new("enter", tr!(self.locale, "select"))]
    }

    fn empty_text(&self) -> SharedString {
        tr!(self.locale, "Nothing matches").into()
    }

    fn max_visible_rows(&self) -> usize {
        12
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_filters_only_filtered_rows_and_drops_empty_headings() {
        let mut picker = SshPicker::new(None, Locale::En);
        picker.set(
            vec![
                Row::new("anna@pc", IconName::Terminal, Act::Target("anna@pc".into())),
                Row::heading("~/.ssh/config"),
                Row::new("home-pc", IconName::Server, Act::Target("home-pc".into())).filtered(),
                Row::new("build", IconName::Server, Act::Target("build".into())).filtered(),
            ],
            None,
        );
        assert_eq!(
            picker.row_texts(),
            ["anna@pc", "~/.SSH/CONFIG", "home-pc", "build"]
        );
        picker.query = "home".into();
        picker.filter();
        assert_eq!(picker.row_texts(), ["anna@pc", "~/.SSH/CONFIG", "home-pc"]);
        picker.query = "zzz".into();
        picker.filter();
        assert_eq!(picker.row_texts(), ["anna@pc"]);
    }
}
