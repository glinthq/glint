//! "Format Document With…": VS Code's formatter picker in Glint's popup.
//!
//! The file's formatters (the project's Prettier, the language server's), the
//! default one marked, then Configure Default Formatter…. Picking a formatter
//! formats the file with it once; Configure asks for the formatter next and
//! writes it as `editor.defaultFormatter` into the `"[<language>]"` block of the
//! user settings, as VS Code does. Confirming dismisses the popup and hands a
//! [`FormatterOutcome`] to the workspace.

use glint_ui::picker::{KeyHint, Picker, PickerDelegate, PickerRow};
use glint_ui::{HighlightedLabel, IconName, icon};
use gpui_kit::{
    AnyElement, App, Context, DismissEvent, IntoElement, SharedString, Task, Window, div, px,
};

use glint_base::formatters::Formatter;

/// What does the formatter picker's pick, in the window that opened it.
pub type ApplyFormatter = std::rc::Rc<dyn Fn(FormatterOutcome, &mut Window, &mut App)>;

/// What confirming the formatter picker does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormatterOutcome {
    /// Format the file with this one, this time.
    FormatWith(Formatter),
    /// Write `editor.defaultFormatter` into the user settings' `"[language]"`
    /// block.
    SetDefault {
        /// The language's VS Code id (`typescript`).
        language: String,
        /// The formatter.
        formatter: Formatter,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// Format with one, or go on to Configure.
    Choose,
    /// Choose the default.
    Configure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Formatter(Formatter),
    Configure,
}

/// The [`PickerDelegate`] of "Format Document With…".
pub struct FormatterPicker {
    apply: Option<ApplyFormatter>,
    /// The file's language: its id (`None`: one Glint does not know, which
    /// has no block to configure) and its name.
    language: Option<String>,
    language_name: String,
    formatters: Vec<Formatter>,
    /// `editor.defaultFormatter` for the language.
    default: Option<String>,
    stage: Stage,
    rows: Vec<Row>,
    selected: usize,
}

impl FormatterPicker {
    /// A picker of `formatters` for a file of `language` (its VS Code id, if
    /// Glint knows it, and its name), `default` being the language's
    /// `editor.defaultFormatter`.
    pub fn new(
        apply: Option<ApplyFormatter>,
        language: Option<String>,
        language_name: String,
        formatters: Vec<Formatter>,
        default: Option<String>,
    ) -> Self {
        let mut picker = Self {
            apply,
            language,
            language_name,
            formatters,
            default,
            stage: Stage::Choose,
            rows: Vec::new(),
            selected: 0,
        };
        picker.rebuild("");
        picker
    }

    /// The rows as drawn (tests).
    pub fn row_labels(&self) -> Vec<String> {
        self.rows.iter().map(|row| self.label(*row)).collect()
    }

    fn is_default(&self, formatter: Formatter) -> bool {
        match self.default.as_deref() {
            Some("esbenp.prettier-vscode") => formatter == Formatter::Prettier,
            Some(id) => formatter.id() == id,
            None => false,
        }
    }

    fn label(&self, row: Row) -> String {
        match row {
            Row::Formatter(formatter) if self.is_default(formatter) => {
                format!("{} (default)", formatter.name())
            }
            Row::Formatter(formatter) => formatter.name().to_string(),
            Row::Configure => "Configure Default Formatter…".to_string(),
        }
    }

    fn rebuild(&mut self, query: &str) {
        let query = query.trim().to_lowercase();
        let matches = |label: &str| query.is_empty() || label.to_lowercase().contains(&query);
        let mut rows: Vec<Row> = self
            .formatters
            .iter()
            .copied()
            .filter(|formatter| matches(formatter.name()))
            .map(Row::Formatter)
            .collect();
        if self.stage == Stage::Choose
            && self.language.is_some()
            && matches("Configure Default Formatter…")
        {
            rows.push(Row::Configure);
        }
        self.rows = rows;
        // The default first, as VS Code selects it.
        self.selected = self
            .rows
            .iter()
            .position(|row| matches!(row, Row::Formatter(f) if self.is_default(*f)))
            .unwrap_or(0);
    }

    fn finish(
        &mut self,
        outcome: FormatterOutcome,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) {
        cx.emit(DismissEvent);
        if let Some(apply) = self.apply.clone() {
            window.defer(cx, move |window, cx| apply(outcome, window, cx));
        }
    }
}

impl PickerDelegate for FormatterPicker {
    fn placeholder(&self) -> SharedString {
        match self.stage {
            Stage::Choose => "Select a formatter".into(),
            Stage::Configure => format!(
                "Select a default formatter for {} files",
                self.language_name
            )
            .into(),
        }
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
        let Some(row) = self.rows.get(ix).copied() else {
            return div().into_any_element();
        };
        match row {
            Row::Formatter(formatter) => {
                let row = PickerRow::new(HighlightedLabel::new(formatter.name(), Vec::new()))
                    .leading(icon(IconName::Braces, px(14.), t.text.primary));
                if self.is_default(formatter) {
                    row.selected(selected)
                        .trailing_text("default")
                        .into_any_element()
                } else {
                    row.into_any_element()
                }
            }
            Row::Configure => PickerRow::new(HighlightedLabel::new(
                "Configure Default Formatter…",
                Vec::new(),
            ))
            .leading(icon(IconName::Settings, px(14.), t.text.primary))
            .into_any_element(),
        }
    }

    fn confirm(&mut self, _secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(row) = self.rows.get(self.selected).copied() else {
            return;
        };
        match (row, self.stage) {
            (Row::Configure, _) => {
                self.stage = Stage::Configure;
                cx.defer_in(window, |picker, window, cx| {
                    picker.set_query("", window, cx)
                });
            }
            (Row::Formatter(formatter), Stage::Choose) => {
                self.finish(FormatterOutcome::FormatWith(formatter), window, cx)
            }
            (Row::Formatter(formatter), Stage::Configure) => {
                let Some(language) = self.language.clone() else {
                    return;
                };
                self.finish(
                    FormatterOutcome::SetDefault {
                        language,
                        formatter,
                    },
                    window,
                    cx,
                )
            }
        }
    }

    fn backspace_on_empty(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) -> bool {
        if self.stage == Stage::Choose {
            return false;
        }
        self.stage = Stage::Choose;
        cx.defer_in(window, |picker, window, cx| {
            picker.set_query("", window, cx)
        });
        true
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        match self.stage {
            Stage::Choose => vec![KeyHint::new("enter", "format")],
            Stage::Configure => vec![
                KeyHint::new("enter", "make default"),
                KeyHint::new("backspace", "back"),
            ],
        }
    }

    fn empty_text(&self) -> SharedString {
        "No formatter matches".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the picker asks and its rows, `>` before the selected one: as it opens, then in a stage
    /// with words typed.
    #[test]
    fn the_rows_follow_the_stage_the_language_and_the_default() {
        const TYPESCRIPT: Option<&str> = Some("typescript");
        for (language, default, then, shown) in [
            (
                TYPESCRIPT,
                None,
                None,
                "Select a formatter: >Prettier, TypeScript, Configure Default Formatter…",
            ),
            (
                TYPESCRIPT,
                TYPESCRIPT,
                None,
                "Select a formatter: Prettier, >TypeScript (default), Configure Default Formatter…",
            ),
            // Prettier, as VS Code's settings name it.
            (
                TYPESCRIPT,
                Some("esbenp.prettier-vscode"),
                None,
                "Select a formatter: >Prettier (default), TypeScript, Configure Default Formatter…",
            ),
            // A language Glint does not know has no block of settings to configure.
            (
                None,
                None,
                None,
                "Select a formatter: >Prettier, TypeScript",
            ),
            (
                TYPESCRIPT,
                None,
                Some((Stage::Configure, "")),
                "Select a default formatter for TypeScript files: >Prettier, TypeScript",
            ),
            (
                TYPESCRIPT,
                None,
                Some((Stage::Configure, "type")),
                "Select a default formatter for TypeScript files: >TypeScript",
            ),
        ] {
            let server = Formatter::Server {
                id: "typescript",
                name: "TypeScript",
            };
            let mut picker = FormatterPicker::new(
                None,
                language.map(str::to_string),
                "TypeScript".into(),
                vec![Formatter::Prettier, server],
                default.map(str::to_string),
            );
            if let Some((stage, query)) = then {
                picker.stage = stage;
                picker.rebuild(query);
            }
            let mut rows = picker.row_labels();
            rows[picker.selected].insert(0, '>');
            assert_eq!(
                format!("{}: {}", picker.placeholder(), rows.join(", ")),
                shown
            );
        }
    }
}
