//! "Git: Clone" (`git.clone`): VS Code's "Provide repository URL" in Glint's popup.
//!
//! The field takes a repository's URL. While it names one, the rows say where the clone
//! goes: into the folder known from last time (or `git.defaultCloneDirectory`), selected
//! first, or into a folder chosen in the system's dialog. ↵ hands the choice to the
//! workspace ([`CloneHost`]), which clones; Esc changes nothing.

use std::path::PathBuf;
use std::rc::Rc;

use glint_l10n::{Locale, tr};
use glint_project::git::clone::repository_name;
use glint_ui::picker::{KeyHint, Picker, PickerDelegate, PickerRow};
use glint_ui::{HighlightedLabel, IconName, icon};
use gpui_kit::{
    AnyElement, App, Context, DismissEvent, IntoElement, SharedString, Task, Window, div, px,
};

gpui_kit::actions!(
    workspace,
    [
        /// Git: Clone: clone a repository from its URL and open it.
        CloneRepository,
    ]
);

/// The command id.
pub const CLONE_COMMAND: &str = "git.clone";

/// The command this module adds (registered by the command hub).
pub fn command_actions() -> Vec<(&'static str, Box<dyn gpui_kit::Action>)> {
    vec![(CLONE_COMMAND, Box::new(CloneRepository))]
}

/// What the picker hands over: the URL, and the folder to clone into (`None`: ask for one).
pub type CloneHost = Rc<dyn Fn(String, Option<PathBuf>, &mut Window, &mut App)>;

/// One row of the picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloneRow {
    /// Clone into this folder, known from last time or the setting.
    Into(PathBuf),
    /// Choose the folder in the system's dialog; `another` when a known folder is listed
    /// above it.
    Choose {
        /// Whether a known folder is offered too.
        another: bool,
    },
}

/// The [`PickerDelegate`] of Git: Clone.
pub struct ClonePicker {
    host: Option<CloneHost>,
    /// The folder a clone goes into without asking, when one is known.
    known: Option<PathBuf>,
    locale: Locale,
    url: String,
    /// The repository's name in [`Self::url`], when it names one.
    name: Option<String>,
    rows: Vec<CloneRow>,
    selected: usize,
}

impl ClonePicker {
    /// A picker that offers to clone into `known` (when set), speaking `locale`.
    pub fn new(host: Option<CloneHost>, known: Option<PathBuf>, locale: Locale) -> Self {
        Self {
            host,
            known,
            locale,
            url: String::new(),
            name: None,
            rows: Vec::new(),
            selected: 0,
        }
    }

    /// The rows for the field's text.
    pub fn rebuild(&mut self, query: &str) {
        self.url = query.trim().to_string();
        self.name = repository_name(&self.url);
        self.selected = 0;
        self.rows = match (&self.name, &self.known) {
            (None, _) => Vec::new(),
            (Some(_), Some(known)) => vec![
                CloneRow::Into(known.clone()),
                CloneRow::Choose { another: true },
            ],
            (Some(_), None) => vec![CloneRow::Choose { another: false }],
        };
    }

    /// The rows as listed (tests).
    pub fn rows(&self) -> &[CloneRow] {
        &self.rows
    }

    /// The row's title as drawn.
    pub fn row_label(&self, row: &CloneRow) -> String {
        match row {
            CloneRow::Into(folder) => tr!(
                self.locale,
                "Clone into {folder}",
                folder = glint_base::item::tilde_path(folder)
            ),
            CloneRow::Choose { another: true } => {
                tr!(self.locale, "Clone into Another Folder…").to_string()
            }
            CloneRow::Choose { another: false } => {
                tr!(self.locale, "Choose Folder to Clone Into…").to_string()
            }
        }
    }

    /// Where the row's clone goes (`~/Projects/name`), when the row knows.
    fn row_detail(&self, row: &CloneRow) -> Option<String> {
        match (row, &self.name) {
            (CloneRow::Into(folder), Some(name)) => {
                Some(glint_base::item::tilde_path(&folder.join(name)))
            }
            _ => None,
        }
    }
}

impl PickerDelegate for ClonePicker {
    fn placeholder(&self) -> SharedString {
        tr!(self.locale, "Repository URL").into()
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
        cx: &mut Context<Picker<Self>>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx);
        let Some(row) = self.rows.get(ix) else {
            return div().into_any_element();
        };
        let leading = match row {
            CloneRow::Into(_) => IconName::FolderGit2,
            CloneRow::Choose { .. } => IconName::FolderOpen,
        };
        let item = PickerRow::new(HighlightedLabel::new(self.row_label(row), Vec::new()))
            .leading(icon(leading, px(14.), t.text.primary));
        match self.row_detail(row) {
            Some(detail) => item.detail(detail).into_any_element(),
            None => item.into_any_element(),
        }
    }

    fn confirm(&mut self, _secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(row) = self.rows.get(self.selected).cloned() else {
            return;
        };
        cx.emit(DismissEvent);
        let url = self.url.clone();
        let parent = match row {
            CloneRow::Into(folder) => Some(folder),
            CloneRow::Choose { .. } => None,
        };
        if let Some(host) = self.host.clone() {
            window.defer(cx, move |window, cx| host(url, parent, window, cx));
        }
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        vec![KeyHint::new("enter", tr!(self.locale, "clone"))]
    }

    fn empty_text(&self) -> SharedString {
        tr!(
            self.locale,
            "Type the URL of a git repository (https://… or git@…)"
        )
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows for a URL: into the folder known from last time, saying where the clone goes,
    /// or into one that is asked for. Text that names no repository has none.
    #[test]
    fn the_rows_follow_the_url_and_the_known_folder() {
        let known = || Some(PathBuf::from("/work"));
        let glint = PathBuf::from("/work").join("glint");
        let into = format!("Clone into /work: {}", glint.display());
        let another = "Clone into Another Folder…".to_owned();
        for (folder, locale, url, rows) in [
            (known(), Locale::En, "", vec![]),
            (known(), Locale::En, "   ", vec![]),
            // A host alone names no repository.
            (known(), Locale::En, "https://github.com/", vec![]),
            (
                known(),
                Locale::En,
                " https://github.com/glinthq/glint.git ",
                vec![into, another],
            ),
            (
                None,
                Locale::En,
                "git@github.com:glinthq/glint.git",
                vec!["Choose Folder to Clone Into…".into()],
            ),
            (
                None,
                Locale::Ru,
                "git@github.com:glinthq/glint.git",
                vec!["Выбрать папку для клона…".into()],
            ),
        ] {
            let mut picker = ClonePicker::new(None, folder, locale);
            picker.rebuild(url);
            let listed: Vec<String> = picker
                .rows()
                .iter()
                .map(|row| match picker.row_detail(row) {
                    Some(detail) => format!("{}: {detail}", picker.row_label(row)),
                    None => picker.row_label(row),
                })
                .collect();
            assert_eq!(listed, rows, "{url:?}");
            assert_eq!(picker.selected, 0);
        }
    }
}
