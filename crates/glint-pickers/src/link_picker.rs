//! The pages of pairing by code in Glint's popup: **Let agents use this PC** (the host side),
//! **Connect by Code** and **Add Machine** (this side).
//!
//! The rows are made by the workspace from what it knows ([`Row`]); the picker draws them,
//! filters them by the query and hands a chosen row's [`Act`] back. On Connect by Code the
//! query is the code: six digits pair at once.

use std::rc::Rc;

use glint_l10n::{Locale, tr};
use glint_ui::picker::{KeyHint, Picker, PickerDelegate, PickerRow};
use glint_ui::{HighlightedLabel, IconName, icon};
use gpui_kit::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, Task, Window,
    div, px,
};

/// Which page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// Let agents use this PC.
    Host,
    /// Connect by Code.
    Connect,
    /// Add Machine.
    Add,
}

/// What a row does when chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    /// Nothing: the row only says something.
    Nothing,
    /// The host's switch.
    ToggleHost,
    /// Choose the folder for projects.
    ChooseFolder,
    /// "Keep running after Glint is closed".
    ToggleBackground,
    /// "Only when nobody is using this PC".
    ToggleIdle,
    /// Install a missing program here: the command typed into the terminal.
    Install(String),
    /// Pair a Mac: a new code.
    NewCode,
    /// Disconnect the Glint with this key.
    Disconnect(String),
    /// Pair with the code.
    Pair(String),
    /// Look for hosts again.
    Search,
    /// Connect by Code, from Add Machine.
    ConnectByCode,
    /// Check and add this SSH target.
    Target(String),
    /// Put this on the clipboard.
    Copy(String),
    /// Update Glint (versions differ).
    Update,
}

/// One row of a page.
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

/// The pairing code shown on the host page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeShown {
    /// Its six digits.
    pub code: String,
    /// Seconds left.
    pub left: u64,
    /// The words under it.
    pub hint: String,
}

/// What a chosen row's act is handed to, with the query.
pub type LinkHost = Rc<dyn Fn(Act, &mut Window, &mut gpui_kit::App)>;

/// The [`PickerDelegate`] of the three pages.
pub struct LinkPicker {
    page: Page,
    host: Option<LinkHost>,
    locale: Locale,
    rows: Vec<Row>,
    /// The rows shown, as indexes into `rows`.
    shown: Vec<usize>,
    selected: usize,
    query: String,
    /// The status line above the rows.
    status: Option<String>,
    code: Option<CodeShown>,
    /// The code Connect by Code last tried: the same six digits are not tried twice.
    tried: Option<String>,
}

impl LinkPicker {
    /// The `page`, speaking `locale`, its acts handed to `host`.
    pub fn new(page: Page, host: Option<LinkHost>, locale: Locale) -> Self {
        LinkPicker {
            page,
            host,
            locale,
            rows: Vec::new(),
            shown: Vec::new(),
            selected: 0,
            query: String::new(),
            status: None,
            code: None,
            tried: None,
        }
    }

    /// Which page it is.
    pub fn page(&self) -> Page {
        self.page
    }

    /// The query typed now.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Replaces the rows, the status line and the code shown, keeping the selection where
    /// it can.
    pub fn set(&mut self, rows: Vec<Row>, status: Option<String>, code: Option<CodeShown>) {
        let was = self
            .shown
            .get(self.selected)
            .and_then(|ix| self.rows.get(*ix))
            .map(|row| row.act.clone());
        self.rows = rows;
        self.status = status;
        self.code = code;
        self.filter();
        if let Some(was) = was
            && let Some(at) = self.shown.iter().position(|ix| self.rows[*ix].act == was)
        {
            self.selected = at;
        }
    }

    /// The code may be tried again (it was wrong, or the hosts changed).
    pub fn forget_tried(&mut self) {
        self.tried = None;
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
            self.page == Page::Connect
                || !row.filtered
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

/// The six digits of `query` when it is a whole code (spaces and dashes left out).
pub fn code_in(query: &str) -> Option<String> {
    let digits: String = query
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    (digits.len() == 6 && digits.chars().all(|c| c.is_ascii_digit())).then_some(digits)
}

impl PickerDelegate for LinkPicker {
    fn placeholder(&self) -> SharedString {
        match self.page {
            Page::Host => tr!(self.locale, "Let agents use this PC"),
            Page::Connect => tr!(
                self.locale,
                "Type the 6-digit code shown on the other computer"
            ),
            Page::Add => tr!(
                self.locale,
                "Pick a host from ~/.ssh/config, or type user@host"
            ),
        }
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
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        self.query = query.to_string();
        self.filter();
        if self.page == Page::Connect
            && let Some(code) = code_in(query)
            && self.tried.as_deref() != Some(code.as_str())
        {
            self.tried = Some(code.clone());
            self.hand(Act::Pair(code), window, cx);
        }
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
            Some(Act::Nothing) => {}
            Some(act) => self.hand(act, window, cx),
            // Enter on Connect by Code with a code and no rows: try it.
            None => {
                if self.page == Page::Connect
                    && let Some(code) = code_in(&self.query)
                {
                    self.tried = Some(code.clone());
                    self.hand(Act::Pair(code), window, cx);
                }
            }
        }
    }

    fn status(&self) -> Option<SharedString> {
        self.status.clone().map(Into::into)
    }

    fn render_preview(&self, _: &mut Window, cx: &mut Context<Picker<Self>>) -> Option<AnyElement> {
        let code = self.code.as_ref()?;
        let t = glint_theme::theme(cx);
        let spaced = format!(
            "{} {}",
            code.code.get(..3).unwrap_or_default(),
            code.code.get(3..).unwrap_or_default()
        );
        let left = tr!(
            self.locale,
            "Works for {time} more, once",
            time = format!("{}:{:02}", code.left / 60, code.left % 60)
        );
        Some(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .py(px(16.))
                .child(
                    div()
                        .text_size(px(40.))
                        .font_family(t.font.code_family.clone())
                        .text_color(t.text.primary)
                        .child(spaced),
                )
                .child(div().text_color(t.text.primary).child(code.hint.clone()))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(t.text.muted)
                        .child(left),
                )
                .into_any_element(),
        )
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        vec![KeyHint::new("enter", tr!(self.locale, "select"))]
    }

    fn empty_text(&self) -> SharedString {
        match self.page {
            Page::Connect => tr!(self.locale, "Looking for computers with Glint…"),
            _ => tr!(self.locale, "Nothing matches"),
        }
        .into()
    }

    fn max_visible_rows(&self) -> usize {
        12
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_six_digits() {
        assert_eq!(code_in("123 456").as_deref(), Some("123456"));
        assert_eq!(code_in("123-456").as_deref(), Some("123456"));
        assert_eq!(code_in("12345"), None);
        assert_eq!(code_in("12345a"), None);
    }

    #[test]
    fn typing_filters_only_filtered_rows_and_drops_empty_headings() {
        let mut picker = LinkPicker::new(Page::Add, None, Locale::En);
        picker.set(
            vec![
                Row::new("Connect by Code", IconName::Lock, Act::ConnectByCode),
                Row::heading("~/.ssh/config"),
                Row::new("home-pc", IconName::Server, Act::Target("home-pc".into())).filtered(),
                Row::new("build", IconName::Server, Act::Target("build".into())).filtered(),
            ],
            None,
            None,
        );
        assert_eq!(
            picker.row_texts(),
            ["Connect by Code", "~/.SSH/CONFIG", "home-pc", "build"]
        );
        picker.query = "home".into();
        picker.filter();
        assert_eq!(
            picker.row_texts(),
            ["Connect by Code", "~/.SSH/CONFIG", "home-pc"]
        );
        picker.query = "zzz".into();
        picker.filter();
        assert_eq!(picker.row_texts(), ["Connect by Code"]);
    }
}
