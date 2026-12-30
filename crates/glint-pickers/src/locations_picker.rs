//! A list of places in code: the references to a symbol (⇧F12,
//! `editor.action.goToReferences`) or its definitions when there are several.
//! Grouped by file, each row the line with the symbol marked, the code around
//! the selected one under the list. ↵ opens it.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glint_project::fuzzy_match_paths;
use glint_ui::picker::{CodeLine, CodePreview, KeyHint, Picker, PickerDelegate, PickerRow};
use glint_ui::{FileIcon, HighlightedLabel, MatchStyle};
use gpui_kit::{
    AnyElement, App, Context, DismissEvent, HighlightStyle, IntoElement, SharedString, Task,
    Window, div,
};

/// How many places the list holds (a symbol used everywhere is cut there).
pub const MAX_LOCATIONS: usize = 1000;

/// A place in code, with the lines around it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocationEntry {
    /// The file.
    pub path: PathBuf,
    /// The file as shown (relative to the workspace).
    pub shown: String,
    /// The 0-based line.
    pub row: usize,
    /// The symbol's bytes in that line.
    pub columns: Range<usize>,
    /// The lines around it, from `first_row`.
    pub context: Vec<String>,
    /// The row of `context[0]`.
    pub first_row: usize,
}

impl LocationEntry {
    /// The entry of `columns` of `row` in `text` (lines of the file), with
    /// three lines on each side.
    pub fn new(
        path: PathBuf,
        shown: String,
        lines: &[&str],
        row: usize,
        columns: Range<usize>,
    ) -> Self {
        let first_row = row.saturating_sub(3);
        let last = (row + 4).min(lines.len());
        Self {
            path,
            shown,
            row,
            columns,
            context: lines
                .get(first_row..last)
                .unwrap_or_default()
                .iter()
                .map(|line| line.replace('\t', "    "))
                .collect(),
            first_row,
        }
    }

    /// The line itself.
    pub fn line(&self) -> &str {
        self.context
            .get(self.row - self.first_row)
            .map_or("", String::as_str)
    }
}

/// The text of `path` relative to `root`, `/`-separated; a path outside it as it is.
pub fn shown_path(path: &Path, root: Option<&Path>) -> String {
    let Some(inside) = root.and_then(|root| path.strip_prefix(root).ok()) else {
        return path.display().to_string();
    };
    inside
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

#[derive(Clone, Debug)]
enum Row {
    Heading(SharedString),
    Place(usize),
}

/// What opens a picked place, in the window that showed the list.
pub type OpenLocation = Rc<dyn Fn(&LocationEntry, &mut Window, &mut App)>;

/// The [`PickerDelegate`] of the list.
pub struct LocationsPicker {
    open: Option<OpenLocation>,
    /// "References", "Definitions".
    title: String,
    /// The symbol (`value`).
    symbol: String,
    entries: Vec<LocationEntry>,
    rows: Vec<Row>,
    selected: usize,
}

impl LocationsPicker {
    /// A list of `entries` titled `title` for `symbol`, a picked one opened by `open`.
    pub fn new(
        open: Option<OpenLocation>,
        title: &str,
        symbol: &str,
        entries: Vec<LocationEntry>,
    ) -> Self {
        let mut picker = Self {
            open,
            title: title.into(),
            symbol: symbol.into(),
            entries,
            rows: Vec::new(),
            selected: 0,
        };
        picker.rebuild("");
        picker
    }

    /// The labels as drawn (tests): headings `# file · n`, places
    /// `line: text`.
    pub fn row_labels(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|row| match row {
                Row::Heading(h) => format!("# {h}"),
                Row::Place(ix) => {
                    let e = &self.entries[*ix];
                    format!("{}: {}", e.row + 1, e.line().trim())
                }
            })
            .collect()
    }

    fn rebuild(&mut self, query: &str) {
        let query = query.trim();
        let mut rows = Vec::new();
        let mut file: Option<&str> = None;
        let matching: Vec<usize> = (0..self.entries.len())
            .filter(|ix| {
                let e = &self.entries[*ix];
                query.is_empty()
                    || !fuzzy_match_paths([e.shown.as_str()], query, 1).is_empty()
                    || e.line().contains(query)
            })
            .collect();
        for ix in matching {
            let e = &self.entries[ix];
            if file != Some(e.shown.as_str()) {
                file = Some(e.shown.as_str());
                let count = self.entries.iter().filter(|o| o.shown == e.shown).count();
                rows.push(Row::Heading(format!("{} · {count}", e.shown).into()));
            }
            rows.push(Row::Place(ix));
        }
        self.rows = rows;
        self.selected = self
            .rows
            .iter()
            .position(|row| matches!(row, Row::Place(_)))
            .unwrap_or(0);
    }

    fn chosen(&self) -> Option<&LocationEntry> {
        match self.rows.get(self.selected)? {
            Row::Place(ix) => self.entries.get(*ix),
            Row::Heading(_) => None,
        }
    }
}

impl PickerDelegate for LocationsPicker {
    fn placeholder(&self) -> SharedString {
        let mut files: Vec<&str> = self.entries.iter().map(|e| e.shown.as_str()).collect();
        files.dedup();
        let files = match files.len() {
            1 => "1 file".to_string(),
            n => format!("{n} files"),
        };
        format!(
            "{} of {} · {} in {files}",
            self.title,
            self.symbol,
            self.entries.len(),
        )
        .into()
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
            Row::Place(_) => None,
        }
    }

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> AnyElement {
        let Some(Row::Place(index)) = self.rows.get(ix) else {
            return div().into_any_element();
        };
        let e = &self.entries[*index];
        let line = e.line();
        let trimmed = line.trim_start();
        let cut = line.len() - trimmed.len();
        let mark = e.columns.start.saturating_sub(cut)..e.columns.end.saturating_sub(cut);
        let text: String = trimmed.trim_end().chars().take(200).collect();
        let mark = if mark.end <= text.len() && mark.start < mark.end {
            vec![mark]
        } else {
            Vec::new()
        };
        PickerRow::new(HighlightedLabel::new(text, mark).match_style(MatchStyle::Fill))
            .leading(FileIcon::for_path(&e.shown))
            .selected(selected)
            .trailing_text(format!("{}:{}", e.row + 1, e.columns.start + 1))
            .into_any_element()
    }

    fn render_preview(&self, _: &mut Window, cx: &mut Context<Picker<Self>>) -> Option<AnyElement> {
        let t = glint_theme::theme(cx);
        let e = self.chosen()?;
        let lines = e
            .context
            .iter()
            .enumerate()
            .map(|(i, text)| {
                let row = e.first_row + i;
                let spans = if row == e.row && e.columns.end <= text.len() {
                    vec![(
                        e.columns.clone(),
                        HighlightStyle {
                            background_color: Some(t.editor.find_match),
                            ..Default::default()
                        },
                    )]
                } else {
                    Vec::new()
                };
                CodeLine {
                    number: row + 1,
                    text: text.clone().into(),
                    spans,
                }
            })
            .collect();
        Some(CodePreview::new(lines, Some(e.row + 1)).into_any_element())
    }

    fn breadcrumbs(&self) -> Vec<SharedString> {
        self.chosen()
            .map(|e| vec![e.shown.clone().into()])
            .unwrap_or_default()
    }

    fn confirm(&mut self, _secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(e) = self.chosen().cloned() else {
            return;
        };
        // The list closes first, giving the keyboard back where it was; then the place opens
        // and takes it. The other way round the closing would take it back from the place.
        cx.emit(DismissEvent);
        if let Some(open) = self.open.clone() {
            window.defer(cx, move |window, cx| open(&e, window, cx));
        }
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        vec![
            KeyHint::new("enter", "open"),
            KeyHint::new("escape", "close"),
        ]
    }

    fn empty_text(&self) -> SharedString {
        "No place matches".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(file: &str, lines: &[&str], row: usize, columns: Range<usize>) -> LocationEntry {
        LocationEntry::new(PathBuf::from(file), file.into(), lines, row, columns)
    }

    #[test]
    fn places_grouped_by_file_with_their_lines() {
        let a = [
            "fn main() {",
            "    let value = 1;",
            "    use_it(value);",
            "}",
        ];
        let b = ["pub fn use_it(value: u8) {}"];
        let p = LocationsPicker::new(
            None,
            "References",
            "value",
            vec![
                entry("src/main.rs", &a, 1, 8..13),
                entry("src/main.rs", &a, 2, 11..16),
                entry("src/lib.rs", &b, 0, 14..19),
            ],
        );
        assert_eq!(
            p.row_labels(),
            [
                "# src/main.rs · 2",
                "2: let value = 1;",
                "3: use_it(value);",
                "# src/lib.rs · 1",
                "1: pub fn use_it(value: u8) {}",
            ]
        );
        assert_eq!(
            p.chosen().unwrap().row,
            1,
            "the first place, past the heading"
        );
        assert_eq!(
            p.placeholder().as_ref(),
            "References of value · 3 in 2 files"
        );
        let e = &p.entries[0];
        assert_eq!(e.first_row, 0);
        assert_eq!(e.context.len(), 4);
        let mut q = p;
        q.rebuild("lib");
        assert_eq!(
            q.row_labels(),
            ["# src/lib.rs · 1", "1: pub fn use_it(value: u8) {}"]
        );
        assert_eq!(
            shown_path(Path::new("/w/src/a.rs"), Some(Path::new("/w"))),
            "src/a.rs"
        );
        for root in [None, Some(Path::new("/w"))] {
            assert_eq!(shown_path(Path::new("/etc/hosts"), root), "/etc/hosts");
        }
    }
}
