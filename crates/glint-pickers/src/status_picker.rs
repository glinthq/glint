//! The info bar's menus (a click on "4 spaces", "LF" or "UTF-8"): VS Code's
//! pickers for a file's indentation, end of line and encoding, in Glint's popup.
//!
//! - **Indentation** ("Select Action"): Indent Using Spaces, Indent Using
//!   Tabs and Change Tab Display Size ask for a width next (1–8, the current
//!   and the configured one marked); Detect Indentation from Content, Convert
//!   Indentation to Spaces / to Tabs and Trim Trailing Whitespace act at once.
//! - **End of line** ("Select End of Line Sequence"): LF or CRLF, for the next
//!   save.
//! - **Encoding** ("Select Action"): Reopen with Encoding reads the bytes on
//!   disk as another encoding; Save with Encoding writes the text in another.
//!   Both list the encodings by VS Code's names and ids ([`Encoding`]).
//!
//! Typing filters; Backspace in an empty field steps back from a second list.
//! Confirming dismisses the popup and hands a [`StatusChoice`] to the workspace.

use std::ops::Range;
use std::rc::Rc;

use glint_editor::Encoding;
use glint_project::fuzzy_match_paths;
use glint_text::{IndentStyle, LineEnding};
use glint_ui::HighlightedLabel;
use glint_ui::picker::{KeyHint, Picker, PickerDelegate, PickerRow};
use gpui_kit::{
    AnyElement, App, Context, DismissEvent, IntoElement, SharedString, Task, Window, div,
};

/// What does a menu's choice, in the window that opened it.
pub type ApplyStatus = Rc<dyn Fn(StatusChoice, &mut Window, &mut App)>;

/// Which of the info bar's menus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusMenu {
    /// The indentation ("4 spaces", "Tabs: 4").
    Indentation,
    /// The width for "Indent Using Spaces" at once (`editor.action.indentUsingSpaces`).
    IndentUsingSpaces,
    /// The width for "Indent Using Tabs" at once.
    IndentUsingTabs,
    /// The width for "Change Tab Display Size" at once.
    TabDisplaySize,
    /// The end of line ("LF").
    LineEnding,
    /// The encoding ("UTF-8").
    Encoding,
}

/// What confirming one of the menus does to the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusChoice {
    /// Indent with this many spaces.
    IndentSpaces(usize),
    /// Indent with tabs this wide.
    IndentTabs(usize),
    /// Show tabs this wide.
    TabSize(usize),
    /// Take the indentation from the content again.
    DetectIndentation,
    /// Rewrite the indentation as spaces.
    ConvertToSpaces,
    /// Rewrite the indentation as tabs.
    ConvertToTabs,
    /// Remove the spaces and tabs that end lines.
    TrimTrailingWhitespace,
    /// Write this end of line.
    LineEnding(LineEnding),
    /// Read the file again in this encoding.
    Reopen(Encoding),
    /// Write the file in this encoding.
    SaveWith(Encoding),
}

/// What a width is being asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Width {
    Spaces,
    Tabs,
    Display,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    IndentActions,
    Width(Width),
    LineEnding,
    EncodingActions,
    Encodings { reopen: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Does {
    /// A section's heading, not a choice.
    Heading,
    /// Another list.
    Open(Stage),
    Choose(StatusChoice),
}

#[derive(Clone, Debug)]
struct Row {
    label: SharedString,
    /// Muted text after the label (an encoding's id).
    detail: Option<SharedString>,
    /// Text at the right ("current").
    mark: Option<SharedString>,
    ranges: Vec<Range<usize>>,
    does: Does,
}

impl Row {
    fn new(label: impl Into<SharedString>, does: Does) -> Self {
        Self {
            label: label.into(),
            detail: None,
            mark: None,
            ranges: Vec::new(),
            does,
        }
    }

    fn heading(label: &'static str) -> Self {
        Self::new(label, Does::Heading)
    }

    fn marked(mut self, mark: Option<&'static str>) -> Self {
        self.mark = mark.map(SharedString::from);
        self
    }
}

/// What the file is like now: what the lists mark as current.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStatus {
    /// How it indents.
    pub indent: IndentStyle,
    /// The width of a tab.
    pub tab_size: usize,
    /// The tab size the settings give (marked in the width list).
    pub configured_tab_size: usize,
    /// The end of line it is saved with.
    pub line_ending: LineEnding,
    /// The encoding it was read in.
    pub encoding: Encoding,
    /// It has a file on disk (nothing to reopen without one).
    pub on_disk: bool,
}

/// The [`PickerDelegate`] of the info bar's menus.
pub struct StatusPicker {
    apply: Option<ApplyStatus>,
    status: FileStatus,
    /// The list the menu opened with (Backspace does not go above it).
    first: Stage,
    stage: Stage,
    rows: Vec<Row>,
    selected: usize,
}

impl StatusPicker {
    /// The menu `menu` for a file that is like `status`, its choice done by `apply`.
    pub fn new(apply: Option<ApplyStatus>, menu: StatusMenu, status: FileStatus) -> Self {
        let first = match menu {
            StatusMenu::Indentation => Stage::IndentActions,
            StatusMenu::IndentUsingSpaces => Stage::Width(Width::Spaces),
            StatusMenu::IndentUsingTabs => Stage::Width(Width::Tabs),
            StatusMenu::TabDisplaySize => Stage::Width(Width::Display),
            StatusMenu::LineEnding => Stage::LineEnding,
            StatusMenu::Encoding => Stage::EncodingActions,
        };
        let mut picker = Self {
            apply,
            status,
            first,
            stage: first,
            rows: Vec::new(),
            selected: 0,
        };
        picker.rebuild("");
        picker
    }

    /// The rows as drawn (tests): a heading as `# Name`, a row as its label,
    /// then its id in parentheses and its mark in brackets when it has them.
    pub fn row_labels(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|row| {
                let mut label = match row.does {
                    Does::Heading => format!("# {}", row.label),
                    _ => row.label.to_string(),
                };
                if let Some(detail) = &row.detail {
                    label.push_str(&format!(" ({detail})"));
                }
                if let Some(mark) = &row.mark {
                    label.push_str(&format!(" [{mark}]"));
                }
                label
            })
            .collect()
    }

    /// Every row of the current list, unfiltered, the current one first in
    /// line for the selection.
    fn all_rows(&self) -> (Vec<Row>, Option<usize>) {
        let status = &self.status;
        match self.stage {
            Stage::IndentActions => (
                vec![
                    Row::heading("Change View"),
                    Row::new(
                        "Indent Using Spaces",
                        Does::Open(Stage::Width(Width::Spaces)),
                    ),
                    Row::new("Indent Using Tabs", Does::Open(Stage::Width(Width::Tabs))),
                    Row::new(
                        "Change Tab Display Size",
                        Does::Open(Stage::Width(Width::Display)),
                    ),
                    Row::heading("Convert File"),
                    Row::new(
                        "Detect Indentation from Content",
                        Does::Choose(StatusChoice::DetectIndentation),
                    ),
                    Row::new(
                        "Convert Indentation to Spaces",
                        Does::Choose(StatusChoice::ConvertToSpaces),
                    ),
                    Row::new(
                        "Convert Indentation to Tabs",
                        Does::Choose(StatusChoice::ConvertToTabs),
                    ),
                    Row::new(
                        "Trim Trailing Whitespace",
                        Does::Choose(StatusChoice::TrimTrailingWhitespace),
                    ),
                ],
                None,
            ),
            Stage::Width(width) => {
                let rows: Vec<Row> = (1..=8)
                    .map(|size| {
                        let choice = match width {
                            Width::Spaces => StatusChoice::IndentSpaces(size),
                            Width::Tabs => StatusChoice::IndentTabs(size),
                            Width::Display => StatusChoice::TabSize(size),
                        };
                        let mark = if size == status.tab_size {
                            Some("current")
                        } else if size == status.configured_tab_size {
                            Some("configured tab size")
                        } else {
                            None
                        };
                        Row::new(size.to_string(), Does::Choose(choice)).marked(mark)
                    })
                    .collect();
                let current = (1..=8).position(|size| size == status.tab_size);
                (rows, current)
            }
            Stage::LineEnding => {
                let endings = [(LineEnding::Lf, "LF"), (LineEnding::CrLf, "CRLF")];
                let rows = endings
                    .iter()
                    .map(|(ending, name)| {
                        Row::new(*name, Does::Choose(StatusChoice::LineEnding(*ending)))
                            .marked((*ending == status.line_ending).then_some("current"))
                    })
                    .collect();
                let current = endings
                    .iter()
                    .position(|(ending, _)| *ending == status.line_ending);
                (rows, current)
            }
            Stage::EncodingActions => {
                let mut rows = Vec::new();
                if status.on_disk {
                    rows.push(Row::new(
                        "Reopen with Encoding",
                        Does::Open(Stage::Encodings { reopen: true }),
                    ));
                }
                rows.push(Row::new(
                    "Save with Encoding",
                    Does::Open(Stage::Encodings { reopen: false }),
                ));
                (rows, None)
            }
            Stage::Encodings { reopen } => {
                // A byte-order mark is found by itself when reading.
                let encodings: Vec<Encoding> = Encoding::all()
                    .filter(|encoding| !(reopen && *encoding == Encoding::UTF8_BOM))
                    .collect();
                let current = match (reopen, status.encoding) {
                    (true, Encoding::UTF8_BOM) => Encoding::UTF8,
                    (_, encoding) => encoding,
                };
                let rows = encodings
                    .iter()
                    .map(|encoding| {
                        let choice = if reopen {
                            StatusChoice::Reopen(*encoding)
                        } else {
                            StatusChoice::SaveWith(*encoding)
                        };
                        let mut row = Row::new(encoding.name(), Does::Choose(choice))
                            .marked((*encoding == current).then_some("current"));
                        row.detail = Some(encoding.id().into());
                        row
                    })
                    .collect();
                let selected = encodings.iter().position(|encoding| *encoding == current);
                (rows, selected)
            }
        }
    }

    fn rebuild(&mut self, query: &str) {
        let query = query.trim();
        let (all, current) = self.all_rows();
        if query.is_empty() {
            self.rows = all;
            // The current one, else the first choice.
            self.selected = current
                .or_else(|| self.rows.iter().position(|row| row.does != Does::Heading))
                .unwrap_or(0);
            return;
        }
        // Headings go while filtering. A row matches by its label (fuzzy) or
        // by the start of its id.
        let choices: Vec<Row> = all
            .into_iter()
            .filter(|row| row.does != Does::Heading)
            .collect();
        let labels: Vec<&str> = choices.iter().map(|row| row.label.as_ref()).collect();
        let mut rows: Vec<Row> = fuzzy_match_paths(labels.iter().copied(), query, 200)
            .into_iter()
            .filter_map(|found| {
                let index = labels.iter().position(|label| *label == &*found.path)?;
                let mut row = choices[index].clone();
                row.ranges = found.highlight_ranges();
                Some(row)
            })
            .collect();
        let lower = query.to_lowercase();
        for row in &choices {
            let by_id = row.detail.as_ref().is_some_and(|id| id.starts_with(&lower));
            if by_id && !rows.iter().any(|shown| shown.label == row.label) {
                rows.push(row.clone());
            }
        }
        self.rows = rows;
        self.selected = 0;
    }

    fn open(&mut self, stage: Stage, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.stage = stage;
        cx.defer_in(window, |picker, window, cx| {
            picker.set_query("", window, cx)
        });
    }

    fn finish(
        &mut self,
        choice: StatusChoice,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) {
        cx.emit(DismissEvent);
        if let Some(apply) = self.apply.clone() {
            window.defer(cx, move |window, cx| apply(choice, window, cx));
        }
    }

    /// The list a second list came from.
    fn parent(&self) -> Option<Stage> {
        if self.stage == self.first {
            return None;
        }
        match self.stage {
            Stage::Width(_) => Some(Stage::IndentActions),
            Stage::Encodings { .. } => Some(Stage::EncodingActions),
            _ => None,
        }
    }
}

impl PickerDelegate for StatusPicker {
    fn placeholder(&self) -> SharedString {
        match self.stage {
            Stage::IndentActions | Stage::EncodingActions => "Select Action".into(),
            Stage::Width(_) => "Select Tab Size for Current File".into(),
            Stage::LineEnding => "Select End of Line Sequence".into(),
            Stage::Encodings { reopen: true } => "Select File Encoding to Reopen File".into(),
            Stage::Encodings { reopen: false } => "Select File Encoding to Save with".into(),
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
        let row = self.rows.get(ix)?;
        (row.does == Does::Heading).then(|| row.label.clone())
    }

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> AnyElement {
        let Some(row) = self.rows.get(ix).filter(|row| row.does != Does::Heading) else {
            return div().into_any_element();
        };
        let mut shown =
            PickerRow::new(HighlightedLabel::new(row.label.clone(), row.ranges.clone()));
        if let Some(detail) = &row.detail {
            shown = shown.detail(detail.clone());
        }
        if let Some(mark) = &row.mark {
            shown = shown.selected(selected).trailing_text(mark.clone());
        }
        shown.into_any_element()
    }

    fn confirm(&mut self, _secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(row) = self.rows.get(self.selected).cloned() else {
            return;
        };
        match row.does {
            Does::Heading => {}
            Does::Open(stage) => self.open(stage, window, cx),
            Does::Choose(choice) => self.finish(choice, window, cx),
        }
    }

    fn backspace_on_empty(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) -> bool {
        match self.parent() {
            Some(stage) => {
                self.open(stage, window, cx);
                true
            }
            None => false,
        }
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        let mut hints = vec![KeyHint::new("enter", "select")];
        if self.parent().is_some() {
            hints.push(KeyHint::new("backspace", "back"));
        }
        hints
    }

    fn empty_text(&self) -> SharedString {
        "Nothing matches".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What each menu asks and its rows, `>` before the one it selects and `…` where more follow,
    /// for a file with tabs two wide and CRLF where the settings say four: as it opens, then in
    /// another of its lists with words typed; and whether there is a list to step back to.
    #[test]
    fn what_the_menus_ask_mark_and_leave_out() {
        use StatusMenu as Menu;
        let status = FileStatus {
            indent: IndentStyle::Spaces(2),
            tab_size: 2,
            configured_tab_size: 4,
            line_ending: LineEnding::CrLf,
            encoding: Encoding::UTF8,
            on_disk: true,
        };
        let untitled = FileStatus {
            on_disk: false,
            ..status
        };
        let tab_size = Some((Stage::Width(Width::Tabs), ""));
        let reopen_with = Some((Stage::Encodings { reopen: true }, ""));
        let save_with = |query| Some((Stage::Encodings { reopen: false }, query));
        for (status, menu, then, want, back) in [
            (
                status,
                Menu::Indentation,
                None,
                "Select Action: # Change View, >Indent Using Spaces, Indent Using Tabs, …",
                false,
            ),
            (
                status,
                Menu::Indentation,
                tab_size,
                "Select Tab Size for Current File: 1, >2 [current], 3, 4 [configured tab size], …",
                true,
            ),
            // A command that asks for the width at once.
            (
                status,
                Menu::IndentUsingSpaces,
                None,
                "Select Tab Size for Current File: 1, >2 [current], 3, 4 [configured tab size], …",
                false,
            ),
            (
                status,
                Menu::LineEnding,
                None,
                "Select End of Line Sequence: LF, >CRLF [current]",
                false,
            ),
            (
                status,
                Menu::Encoding,
                None,
                "Select Action: >Reopen with Encoding, Save with Encoding",
                false,
            ),
            // Nothing on disk to read again.
            (
                untitled,
                Menu::Encoding,
                None,
                "Select Action: >Save with Encoding",
                false,
            ),
            (
                status,
                Menu::Encoding,
                reopen_with,
                "Select File Encoding to Reopen File: >UTF-8 (utf8) [current], UTF-16 LE (utf16le), …",
                true,
            ),
            (
                status,
                Menu::Encoding,
                save_with(""),
                "Select File Encoding to Save with: >UTF-8 (utf8) [current], UTF-8 with BOM (utf8bom), …",
                true,
            ),
            (
                status,
                Menu::Encoding,
                save_with("cyrillic (w"),
                "Select File Encoding to Save with: >Cyrillic (Windows 1251) (windows1251)",
                true,
            ),
            // By its id and its name both: one row.
            (
                status,
                Menu::Encoding,
                save_with("windows1251"),
                "Select File Encoding to Save with: >Cyrillic (Windows 1251) (windows1251)",
                true,
            ),
        ] {
            let mut picker = StatusPicker::new(None, menu, status);
            if let Some((stage, query)) = then {
                picker.stage = stage;
                picker.rebuild(query);
            }
            let mut rows = picker.row_labels();
            rows[picker.selected].insert(0, '>');
            let shown = format!("{}: {}", picker.placeholder(), rows.join(", "));
            match want.strip_suffix('…') {
                Some(start) => assert!(shown.starts_with(start), "{shown}"),
                None => assert_eq!(shown, want),
            }
            assert_eq!(picker.parent().is_some(), back, "{shown}");
        }
        for (width, choice) in [
            (Width::Spaces, StatusChoice::IndentSpaces(4)),
            (Width::Tabs, StatusChoice::IndentTabs(4)),
            (Width::Display, StatusChoice::TabSize(4)),
        ] {
            let mut picker = StatusPicker::new(None, Menu::Indentation, status);
            picker.stage = Stage::Width(width);
            picker.rebuild("4");
            assert_eq!(picker.rows[0].does, Does::Choose(choice));
        }
    }
}
