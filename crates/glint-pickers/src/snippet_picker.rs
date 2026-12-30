//! "Snippets: Insert Snippet" (`editor.action.insertSnippet`): the snippets of
//! the active editor's language, by name or prefix, with the body previewed
//! under the list. ↵ inserts the snippet at every caret.

use std::ops::Range;
use std::sync::Arc;

use glint_editor::Snippet;
use glint_project::fuzzy_match_paths;
use glint_ui::picker::{KeyHint, Picker, PickerDelegate, PickerRow};
use glint_ui::{HighlightedLabel, IconName, icon};
use gpui_kit::{
    AnyElement, App, Context, DismissEvent, IntoElement, ParentElement, SharedString, Styled, Task,
    Window, div, px,
};

/// What inserts the picked snippet, in the window that opened the picker.
pub type InsertSnippet = std::rc::Rc<dyn Fn(Arc<Snippet>, &mut Window, &mut App)>;

/// The [`PickerDelegate`] of the snippet picker.
pub struct SnippetPicker {
    insert: Option<InsertSnippet>,
    /// The language's display name ("Rust").
    language: String,
    snippets: Vec<Arc<Snippet>>,
    /// Matching snippets and the ranges of their names that matched.
    rows: Vec<(usize, Vec<Range<usize>>)>,
    selected: usize,
}

impl SnippetPicker {
    /// A picker of `snippets` (those of `language`), a picked one put in by `insert`.
    pub fn new(
        insert: Option<InsertSnippet>,
        language: String,
        snippets: Vec<Arc<Snippet>>,
    ) -> Self {
        let mut picker = Self {
            insert,
            language,
            snippets,
            rows: Vec::new(),
            selected: 0,
        };
        picker.rebuild("");
        picker
    }

    /// The names of the rows (tests).
    pub fn row_labels(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|(ix, _)| self.snippets[*ix].name.clone())
            .collect()
    }

    fn rebuild(&mut self, query: &str) {
        let query = query.trim();
        self.rows = self
            .snippets
            .iter()
            .enumerate()
            .filter_map(|(ix, snippet)| {
                if query.is_empty() {
                    return Some((ix, Vec::new()));
                }
                // By name, else by a prefix (typed as it is typed in code).
                if let Some(found) = fuzzy_match_paths([snippet.name.as_str()], query, 1)
                    .into_iter()
                    .next()
                {
                    return Some((ix, found.highlight_ranges()));
                }
                snippet
                    .prefixes
                    .iter()
                    .any(|prefix| prefix.starts_with(query))
                    .then(|| (ix, Vec::new()))
            })
            .collect();
        // Snippets whose prefix starts with the query first (an exact one
        // before the others): the query is often what Tab would expand.
        if !query.is_empty() {
            let rank = |ix: usize| {
                let prefixes = &self.snippets[ix].prefixes;
                if prefixes.iter().any(|prefix| prefix == query) {
                    0
                } else if prefixes.iter().any(|prefix| prefix.starts_with(query)) {
                    1
                } else {
                    2
                }
            };
            self.rows.sort_by_key(|(ix, _)| rank(*ix));
        }
        self.selected = 0;
    }

    fn chosen(&self) -> Option<&Arc<Snippet>> {
        let (ix, _) = self.rows.get(self.selected)?;
        self.snippets.get(*ix)
    }
}

impl PickerDelegate for SnippetPicker {
    fn placeholder(&self) -> SharedString {
        format!("Insert a {} snippet", self.language).into()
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
        let Some((index, ranges)) = self.rows.get(ix) else {
            return div().into_any_element();
        };
        let snippet = &self.snippets[*index];
        let prefixes = snippet.prefixes.join(" ");
        let detail = match (prefixes.is_empty(), snippet.description.is_empty()) {
            (false, false) => format!("{prefixes} · {}", snippet.description),
            (false, true) => prefixes,
            (true, _) => snippet.description.clone(),
        };
        PickerRow::new(HighlightedLabel::new(snippet.name.clone(), ranges.clone()))
            .leading(icon(IconName::Braces, px(14.), t.text.primary))
            .detail(detail)
            .selected(selected)
            .trailing_text(snippet.source.clone())
            .into_any_element()
    }

    fn render_preview(&self, _: &mut Window, cx: &mut Context<Picker<Self>>) -> Option<AnyElement> {
        let t = glint_theme::theme(cx);
        let snippet = self.chosen()?;
        let text = glint_text::snippet::preview(&snippet.body);
        Some(
            div()
                .flex()
                .flex_col()
                .px(px(10.))
                .py(px(6.))
                .font_family(t.font.code_family.clone())
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.secondary)
                .children(
                    text.lines()
                        .take(12)
                        .map(|line| div().child(line.replace('\t', "    ")))
                        .collect::<Vec<_>>(),
                )
                .into_any_element(),
        )
    }

    fn confirm(&mut self, _secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(snippet) = self.chosen().cloned() else {
            return;
        };
        if let Some(insert) = self.insert.clone() {
            window.defer(cx, move |window, cx| insert(snippet, window, cx));
        }
        cx.emit(DismissEvent);
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        vec![
            KeyHint::new("enter", "insert"),
            KeyHint::new("escape", "close"),
        ]
    }

    fn empty_text(&self) -> SharedString {
        if self.snippets.is_empty() {
            format!(
                "No {} snippets: Snippets: Configure Snippets, or an extension from Open VSX",
                self.language
            )
            .into()
        } else {
            "No snippet matches".into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snippet(name: &str, prefix: &str) -> Arc<Snippet> {
        Arc::new(Snippet {
            name: name.into(),
            prefixes: vec![prefix.into()],
            body: "x".into(),
            description: String::new(),
            source: "User".into(),
            extension: None,
        })
    }

    #[test]
    fn by_name_or_prefix_an_exact_prefix_first() {
        let mut p = SnippetPicker::new(
            None,
            "Rust".into(),
            vec![
                snippet("Function", "fn"),
                snippet("Test function", "test"),
                snippet("For loop", "for"),
            ],
        );
        assert_eq!(p.row_labels().len(), 3);
        p.rebuild("test");
        assert_eq!(p.row_labels()[0], "Test function");
        p.rebuild("fo");
        assert_eq!(p.row_labels()[0], "For loop", "its prefix starts so");
        p.rebuild("fn");
        assert_eq!(p.row_labels()[0], "Function", "the exact prefix first");
        assert_eq!(p.chosen().unwrap().name, "Function");
    }
}
