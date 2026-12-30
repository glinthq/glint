//! "Select Language Mode" (a click on the language in the info bar, ⌘K M): VS Code's
//! language picker in Glint's popup.
//!
//! Auto Detect, Configure File Association for '.ext'…, Configure 'Name' Language Based
//! Settings…, then every language as "Name (id)" (Plain Text first), the current one
//! marked. Typing filters (fuzzy on the name, or an id that starts with the query).
//! Configure File Association asks for the language next, then writes
//! `files.associations`. Confirming dismisses the popup and hands a [`LanguageOutcome`]
//! to the workspace.

use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use glint_project::fuzzy_match_paths;
use glint_syntax::LanguageId;
use glint_ui::picker::{KeyHint, Picker, PickerDelegate, PickerRow};
use glint_ui::{FileIcon, FileType, HighlightedLabel, IconName, icon};
use gpui_kit::{
    AnyElement, App, Context, DismissEvent, IntoElement, SharedString, Task, Window, div, px,
};

use crate::language::PLAIN_TEXT_ID;

/// What confirming the language picker does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LanguageOutcome {
    /// Use `language` for this file in this session (`None` = Plain Text).
    Choose(Option<LanguageId>),
    /// Forget the choice: detect again (and follow `files.associations`).
    AutoDetect,
    /// Write `files.associations[pattern] = language` (VS Code's id; `None` = plaintext).
    Associate {
        /// `*.ext` or a file name.
        pattern: String,
        /// The language.
        language: Option<LanguageId>,
    },
    /// Open the user settings.json at the `"[id]"` block (created when missing).
    ConfigureSettings(LanguageId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Stage {
    /// Choose the file's language (the start).
    Choose,
    /// Choose the language `pattern` is associated with.
    Associate { pattern: String },
}

#[derive(Clone, Debug)]
enum Row {
    Heading(SharedString),
    AutoDetect,
    Associate(String),
    Configure(LanguageId),
    Language {
        language: Option<LanguageId>,
        ranges: Vec<Range<usize>>,
    },
}

/// What does the language picker's pick, in the window that opened it.
pub type ApplyLanguage = Rc<dyn Fn(LanguageOutcome, &mut Window, &mut App)>;

/// The [`PickerDelegate`] of the language picker.
pub struct LanguagePicker {
    apply: Option<ApplyLanguage>,
    path: Option<PathBuf>,
    current: Option<LanguageId>,
    stage: Stage,
    /// Plain Text first, then every language by name.
    languages: Vec<Option<LanguageId>>,
    rows: Vec<Row>,
    selected: usize,
}

/// The display name of a language (`None` = Plain Text).
pub fn language_name(language: Option<LanguageId>) -> &'static str {
    language.map_or("Plain Text", LanguageId::name)
}

/// A language's file icon: its own, else (for languages Seti names only by
/// extension, such as TOML or Zig) that of a file of it.
pub fn language_icon(language: Option<LanguageId>) -> FileType {
    let by_language = FileType::from_language(language_id(language));
    if !by_language.is_default() {
        return by_language;
    }
    let sample = language.and_then(|l| {
        let info = l.info();
        info.extensions
            .first()
            .map(|ext| format!("file.{ext}"))
            .or_else(|| info.filenames.first().map(|n| n.to_string()))
    });
    sample.map_or(by_language, |sample| FileType::from_path(&sample))
}

/// The VS Code id of a language (`None` = `plaintext`).
pub fn language_id(language: Option<LanguageId>) -> &'static str {
    language.map_or(PLAIN_TEXT_ID, LanguageId::as_str)
}

impl LanguagePicker {
    /// A picker for the file at `path` (untitled: `None`) currently in `current`, what it
    /// picks done by `apply`.
    pub fn new(
        apply: Option<ApplyLanguage>,
        path: Option<PathBuf>,
        current: Option<LanguageId>,
    ) -> Self {
        let mut languages: Vec<Option<LanguageId>> =
            LanguageId::ALL.iter().copied().map(Some).collect();
        languages.sort_by_key(|l| language_name(*l).to_lowercase());
        languages.insert(0, None);
        let mut picker = Self {
            apply,
            path,
            current,
            stage: Stage::Choose,
            languages,
            rows: Vec::new(),
            selected: 0,
        };
        picker.rebuild("");
        picker
    }

    /// The rows as drawn (tests).
    pub fn row_labels(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|row| match row {
                Row::Heading(h) => format!("# {h}"),
                Row::AutoDetect => "Auto Detect".into(),
                Row::Associate(pattern) => format!("Configure File Association for '{pattern}'…"),
                Row::Configure(l) => format!("Configure '{}' Language Based Settings…", l.name()),
                Row::Language { language, .. } => {
                    format!("{} ({})", language_name(*language), language_id(*language))
                }
            })
            .collect()
    }

    fn rebuild(&mut self, query: &str) {
        let query = query.trim();
        let mut rows = Vec::new();
        if self.stage == Stage::Choose && query.is_empty() {
            rows.push(Row::AutoDetect);
            if let Some(pattern) = self
                .path
                .as_deref()
                .and_then(crate::language::association_pattern)
            {
                rows.push(Row::Associate(pattern));
            }
            if let Some(current) = self.current {
                rows.push(Row::Configure(current));
            }
        }
        let matched = self.matched(query);
        if !matched.is_empty() {
            rows.push(Row::Heading("Languages".into()));
            rows.extend(
                matched
                    .into_iter()
                    .map(|(language, ranges)| Row::Language { language, ranges }),
            );
        }
        self.rows = rows;
        // As in VS Code, the first row (Auto Detect, or the best match) is selected.
        self.selected = self
            .rows
            .iter()
            .position(|row| !matches!(row, Row::Heading(_)))
            .unwrap_or(0);
    }

    /// Languages matching `query` (all for an empty one) with highlight ranges in their
    /// name: fuzzy on the name, then those whose id starts with the query.
    fn matched(&self, query: &str) -> Vec<(Option<LanguageId>, Vec<Range<usize>>)> {
        if query.is_empty() {
            return self.languages.iter().map(|l| (*l, Vec::new())).collect();
        }
        let names: Vec<&str> = self.languages.iter().map(|l| language_name(*l)).collect();
        let mut out: Vec<(Option<LanguageId>, Vec<Range<usize>>)> =
            fuzzy_match_paths(names.iter().copied(), query, 100)
                .into_iter()
                .filter_map(|m| {
                    let ix = names.iter().position(|n| *n == &*m.path)?;
                    Some((self.languages[ix], m.highlight_ranges()))
                })
                .collect();
        let lower = query.to_lowercase();
        for language in &self.languages {
            if language_id(*language).starts_with(&lower) && !out.iter().any(|(l, _)| l == language)
            {
                out.push((*language, Vec::new()));
            }
        }
        out
    }

    fn finish(
        &mut self,
        outcome: LanguageOutcome,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) {
        cx.emit(DismissEvent);
        if let Some(apply) = self.apply.clone() {
            window.defer(cx, move |window, cx| apply(outcome, window, cx));
        }
    }
}

impl PickerDelegate for LanguagePicker {
    fn placeholder(&self) -> SharedString {
        match &self.stage {
            Stage::Choose => "Select Language Mode".into(),
            Stage::Associate { pattern } => {
                format!("Select Language Mode to Associate with '{pattern}'").into()
            }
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

    fn section_header(&self, ix: usize) -> Option<SharedString> {
        match self.rows.get(ix)? {
            Row::Heading(heading) => Some(heading.clone()),
            _ => None,
        }
    }

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        _: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx);
        let Some(row) = self.rows.get(ix) else {
            return div().into_any_element();
        };
        let plain = |label: String, glyph: IconName| {
            PickerRow::new(HighlightedLabel::new(label, Vec::new()))
                .leading(icon(glyph, px(14.), t.text.primary))
                .into_any_element()
        };
        match row {
            Row::Heading(_) => div().into_any_element(),
            Row::AutoDetect => plain("Auto Detect".into(), IconName::Sparkles),
            Row::Associate(pattern) => plain(
                format!("Configure File Association for '{pattern}'…"),
                IconName::FileCode,
            ),
            Row::Configure(language) => plain(
                format!("Configure '{}' Language Based Settings…", language.name()),
                IconName::Settings,
            ),
            Row::Language { language, ranges } => {
                let row = PickerRow::new(HighlightedLabel::new(
                    language_name(*language),
                    ranges.clone(),
                ))
                .leading(FileIcon::file_type(language_icon(*language)))
                .detail(format!("({})", language_id(*language)));
                if *language == self.current && self.stage == Stage::Choose {
                    row.selected(selected)
                        .trailing_text("current")
                        .into_any_element()
                } else {
                    row.into_any_element()
                }
            }
        }
    }

    fn confirm(&mut self, _secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(row) = self.rows.get(self.selected).cloned() else {
            return;
        };
        match (row, self.stage.clone()) {
            (Row::Heading(_), _) => {}
            (Row::AutoDetect, _) => self.finish(LanguageOutcome::AutoDetect, window, cx),
            (Row::Associate(pattern), _) => {
                self.stage = Stage::Associate { pattern };
                cx.defer_in(window, |picker, window, cx| {
                    picker.set_query("", window, cx)
                });
            }
            (Row::Configure(language), _) => {
                self.finish(LanguageOutcome::ConfigureSettings(language), window, cx)
            }
            (Row::Language { language, .. }, Stage::Associate { pattern }) => {
                self.finish(LanguageOutcome::Associate { pattern, language }, window, cx)
            }
            (Row::Language { language, .. }, Stage::Choose) => {
                self.finish(LanguageOutcome::Choose(language), window, cx)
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
            Stage::Choose => vec![KeyHint::new("enter", "select")],
            Stage::Associate { .. } => vec![
                KeyHint::new("enter", "associate"),
                KeyHint::new("backspace", "back"),
            ],
        }
    }

    fn empty_text(&self) -> SharedString {
        "No language matches".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every language but Plain Text has an icon of its own.
    #[test]
    fn every_language_has_an_icon() {
        glint_ui::set_language_detector(|path| {
            glint_syntax::detect(std::path::Path::new(path)).map(LanguageId::as_str)
        });
        assert!(language_icon(None).is_default());
        let missing: Vec<_> = LanguageId::ALL
            .into_iter()
            .filter(|l| language_icon(Some(*l)).is_default())
            .map(LanguageId::as_str)
            .collect();
        assert_eq!(missing, ["plaintext"; 0], "languages without an icon");
    }

    #[test]
    fn the_rows_at_the_start_while_typing_and_when_associating() {
        let path = Some(PathBuf::from("/p/biome.json"));
        let mut picker = LanguagePicker::new(None, path, Some(LanguageId::Json));
        let rows = picker.row_labels();
        assert_eq!(
            rows[..5],
            [
                "Auto Detect",
                "Configure File Association for '*.json'…",
                "Configure 'JSON' Language Based Settings…",
                "# Languages",
                "Plain Text (plaintext)",
            ]
        );
        assert_eq!(rows.len(), 5 + LanguageId::ALL.len());
        assert_eq!(picker.selected, 0);

        // Languages only: by name, and by an id that is not in the name.
        picker.rebuild("yaml");
        assert_eq!(picker.row_labels(), ["# Languages", "YAML (yaml)"]);
        picker.rebuild("csharp");
        assert_eq!(picker.row_labels(), ["# Languages", "C# (csharp)"]);
        assert_eq!(picker.selected, 1, "a heading cannot be chosen");

        let pattern = "*.json".to_owned();
        picker.stage = Stage::Associate { pattern };
        picker.rebuild("");
        let rows = picker.row_labels();
        assert_eq!(rows[..2], ["# Languages", "Plain Text (plaintext)"]);
        let asks = "Select Language Mode to Associate with '*.json'";
        assert_eq!(picker.placeholder(), asks);
    }
}
