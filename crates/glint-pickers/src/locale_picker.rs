//! "Configure Display Language" (`workbench.action.configureLocale`): VS Code's language picker in
//! Glint's popup.
//!
//! "As the system — English" (what `"auto"` gives on this machine), then each
//! language by its name in itself ("English", «Русский»); the current choice is
//! marked. A pick writes `locale` into the user settings, and the interface
//! switches at once; Esc changes nothing.

use glint_l10n::{Locale, tr};
use glint_settings::settings::DisplayLanguage;
use glint_ui::picker::{KeyHint, Picker, PickerDelegate, PickerRow};
use glint_ui::{HighlightedLabel, IconName, icon};
use gpui_kit::{
    AnyElement, Context, DismissEvent, IntoElement, SharedString, Task, Window, div, px,
};

gpui_kit::actions!(
    workspace,
    [
        /// Configure Display Language: pick the interface language.
        ConfigureLocale,
    ]
);

/// The command this module adds (registered by the command hub).
pub fn command_actions() -> Vec<(&'static str, Box<dyn gpui_kit::Action>)> {
    vec![(
        "workbench.action.configureLocale",
        Box::new(ConfigureLocale),
    )]
}

/// Every choice, as the picker lists them.
const CHOICES: [DisplayLanguage; 3] = [
    DisplayLanguage::Auto,
    DisplayLanguage::En,
    DisplayLanguage::Ru,
];

/// The [`PickerDelegate`] of Configure Display Language.
pub struct LocalePicker {
    host: Option<LocaleHost>,
    /// The `locale` setting now.
    current: DisplayLanguage,
    /// What `"auto"` gives on this machine.
    system: Locale,
    /// The language the picker speaks (the interface's now).
    locale: Locale,
    rows: Vec<DisplayLanguage>,
    selected: usize,
}

/// What keeps the picked language: a project window, or the Agents window.
pub type LocaleHost = std::rc::Rc<dyn Fn(DisplayLanguage, &mut Window, &mut gpui_kit::App)>;

impl LocalePicker {
    /// A picker whose current choice is `current`, on a machine where `"auto"`
    /// gives `system`, speaking `locale`.
    pub fn new(
        host: Option<LocaleHost>,
        current: DisplayLanguage,
        system: Locale,
        locale: Locale,
    ) -> Self {
        let mut picker = Self {
            host,
            current,
            system,
            locale,
            rows: Vec::new(),
            selected: 0,
        };
        picker.rebuild("");
        picker
    }

    /// The rows as drawn, the current one followed by its mark (tests).
    pub fn row_labels(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|choice| {
                let label = self.label(*choice);
                if *choice == self.current {
                    format!("{label} ({})", tr!(self.locale, "current"))
                } else {
                    label
                }
            })
            .collect()
    }

    /// The row selected now.
    pub fn selected(&self) -> Option<DisplayLanguage> {
        self.rows.get(self.selected).copied()
    }

    fn label(&self, choice: DisplayLanguage) -> String {
        match choice {
            DisplayLanguage::Auto => tr!(
                self.locale,
                "As the system — {language}",
                language = self.system.native_name()
            ),
            DisplayLanguage::En => Locale::En.native_name().to_string(),
            DisplayLanguage::Ru => Locale::Ru.native_name().to_string(),
        }
    }

    fn rebuild(&mut self, query: &str) {
        let query = query.trim().to_lowercase();
        self.rows = CHOICES
            .into_iter()
            .filter(|choice| {
                query.is_empty()
                    || self.label(*choice).to_lowercase().contains(&query)
                    || choice.setting().contains(&query)
            })
            .collect();
        // The current choice first, as VS Code selects it.
        self.selected = self
            .rows
            .iter()
            .position(|choice| *choice == self.current)
            .unwrap_or(0);
    }
}

impl PickerDelegate for LocalePicker {
    fn placeholder(&self) -> SharedString {
        tr!(self.locale, "Select Display Language").into()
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
        selected: bool,
        _: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx);
        let Some(choice) = self.rows.get(ix).copied() else {
            return div().into_any_element();
        };
        let row = PickerRow::new(HighlightedLabel::new(self.label(choice), Vec::new()))
            .leading(icon(IconName::Globe, px(14.), t.text.primary))
            .detail(choice.setting());
        if choice == self.current {
            row.selected(selected)
                .trailing_text(tr!(self.locale, "current"))
                .into_any_element()
        } else {
            row.into_any_element()
        }
    }

    fn confirm(&mut self, _secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(choice) = self.selected() else {
            return;
        };
        cx.emit(DismissEvent);
        if let Some(host) = self.host.clone() {
            window.defer(cx, move |window, cx| host(choice, window, cx));
        }
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        vec![KeyHint::new("enter", tr!(self.locale, "select"))]
    }

    fn empty_text(&self) -> SharedString {
        tr!(self.locale, "No language matches").into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The system's choice and each language by its own name, the one in use marked and selected.
    #[test]
    fn the_language_picker_lists_marks_and_filters() {
        use DisplayLanguage::{Auto, En, Ru};
        let english = &["As the system — English (current)", "English", "Русский"];
        let russian = &["Как в системе — Русский", "English", "Русский (текущий)"];
        for (current, locale, query, rows, selected) in [
            (Auto, Locale::En, "", &english[..], Some(Auto)),
            (Ru, Locale::Ru, "", russian, Some(Ru)),
            (Auto, Locale::En, "рус", &english[2..], Some(Ru)),
            (Auto, Locale::En, "ru", &english[2..], Some(Ru)),
            (Auto, Locale::En, "English", &english[..2], Some(Auto)),
            (En, Locale::Ru, "auto", &russian[..1], Some(Auto)),
            (Auto, Locale::En, "deutsch", &[], None),
        ] {
            let mut picker = LocalePicker::new(None, current, locale, locale);
            if !query.is_empty() {
                picker.rebuild(query);
            }
            assert_eq!(picker.row_labels(), rows, "{query}");
            assert_eq!(picker.selected(), selected, "{query}");
        }
    }
}
