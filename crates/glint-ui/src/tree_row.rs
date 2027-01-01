//! Rows of the file tree (and other trees): indentation, chevron, icon, label,
//! git status.
//!
//! ```ignore
//! use glint_ui::{GitStatus, TreeRow};
//! TreeRow::dir("crates", "crates", 0).expanded(true)
//! TreeRow::file("element", "element.rs", 3).git(GitStatus::Modified).selected(true)
//! TreeRow::dir("theme", "glint-theme", 1).git(GitStatus::Untracked)  // dot on dirs
//! ```
//!
//! Rows are `metrics.row_height` (24px) high so they fit a `uniform_list`.

use std::rc::Rc;

use glint_theme::Theme;
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px,
};

use crate::assets::IconName;
use crate::file_icon::FileIcon;
use crate::icon::icon;
use crate::style::{separator, sizes};

/// How much of the theme's active fill a selected row has at most: its label, in a Git status's
/// color, stays readable on it.
const SELECTED: f32 = 0.2;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Git status of a tree entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GitStatus {
    /// Changed in the working tree or index (`M`).
    Modified,
    /// New and staged (`A`).
    Added,
    /// New and not tracked (`U`).
    Untracked,
    /// Deleted (`D`).
    Deleted,
    /// Renamed (`R`).
    Renamed,
    /// Merge conflict (`!`).
    Conflict,
    /// Ignored by `.gitignore` (no letter, faint label).
    Ignored,
}

impl GitStatus {
    /// The status letter shown at the end of a file row.
    pub fn letter(self) -> Option<&'static str> {
        match self {
            GitStatus::Modified => Some("M"),
            GitStatus::Added => Some("A"),
            GitStatus::Untracked => Some("U"),
            GitStatus::Deleted => Some("D"),
            GitStatus::Renamed => Some("R"),
            GitStatus::Conflict => Some("!"),
            GitStatus::Ignored => None,
        }
    }

    /// The status color (letter and label).
    pub fn color(self, t: &Theme) -> Hsla {
        match self {
            GitStatus::Modified | GitStatus::Renamed => t.git.modified,
            GitStatus::Added => t.git.added,
            GitStatus::Untracked => t.git.untracked,
            GitStatus::Deleted => t.git.deleted,
            GitStatus::Conflict => t.git.conflict,
            GitStatus::Ignored => t.git.ignored,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    Dir { expanded: bool },
    File,
    Header,
    Item,
}

/// One row of a tree.
///
/// shadcn: none: it has no tree. Files, Git and Structure keep their own models in a
/// `uniform_list` and draw this row for each of their lines.
#[derive(IntoElement)]
pub struct TreeRow {
    id: ElementId,
    label: SharedString,
    depth: usize,
    entry: Entry,
    icon: Option<AnyElement>,
    file_icon: bool,
    git: Option<GitStatus>,
    selected: bool,
    on_click: Option<ClickHandler>,
}

impl TreeRow {
    /// A file row; its glyph is derived from the label's extension.
    pub fn file(id: impl Into<ElementId>, label: impl Into<SharedString>, depth: usize) -> Self {
        Self::with_entry(id, label, depth, Entry::File)
    }

    /// A directory row with a chevron (collapsed by default).
    pub fn dir(id: impl Into<ElementId>, label: impl Into<SharedString>, depth: usize) -> Self {
        Self::with_entry(id, label, depth, Entry::Dir { expanded: false })
    }

    /// A plain leaf row without chevron slot or default icon (outline symbols,
    /// search results); give it an [`Self::icon`] such as a `KindBadge`.
    pub fn item(id: impl Into<ElementId>, label: impl Into<SharedString>, depth: usize) -> Self {
        Self::with_entry(id, label, depth, Entry::Item)
    }

    /// The workspace root row: bold, no chevron.
    pub fn header(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self::with_entry(id, label, 0, Entry::Header)
    }

    /// The fill of a selected row, to be laid over the panel.
    pub fn selected_fill(t: &Theme) -> Hsla {
        let fill = t.surface.active;
        fill.alpha(fill.a.min(SELECTED))
    }

    fn with_entry(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        depth: usize,
        entry: Entry,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            depth,
            entry,
            icon: None,
            file_icon: true,
            git: None,
            selected: false,
            on_click: None,
        }
    }

    /// Expanded state of a directory row.
    pub fn expanded(mut self, expanded: bool) -> Self {
        if let Entry::Dir { .. } = self.entry {
            self.entry = Entry::Dir { expanded };
        }
        self
    }

    /// Replaces the icon (files default to [`FileIcon`], directories have none).
    pub fn icon(mut self, icon: impl IntoElement) -> Self {
        self.icon = Some(icon.into_any_element());
        self
    }

    /// Hides the default file glyph.
    pub fn without_file_icon(mut self) -> Self {
        self.file_icon = false;
        self
    }

    /// Git status: colors the label; files show the letter, directories a dot.
    pub fn git(mut self, status: GitStatus) -> Self {
        self.git = Some(status);
        self
    }

    /// Selected row (`surface.selected`).
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Click handler (select / toggle).
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// Left padding for a depth: 8px + 16px per level.
    pub fn indent(depth: usize) -> gpui_kit::Pixels {
        sizes::TREE_BASE_PADDING + sizes::TREE_INDENT * depth as f32
    }
}

impl RenderOnce for TreeRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        // Directories only take the status color when the directory itself is
        // new, deleted or ignored; for changes inside them the dot is enough.
        let colors_label = |status: GitStatus| match self.entry {
            Entry::Dir { .. } => matches!(
                status,
                GitStatus::Untracked | GitStatus::Added | GitStatus::Deleted | GitStatus::Ignored
            ),
            _ => true,
        };
        let label_color = match (self.entry, self.git) {
            (_, Some(status))
                if colors_label(status) && (!self.selected || status == GitStatus::Ignored) =>
            {
                status.color(t)
            }
            (Entry::Header, _) => t.text.primary,
            _ if self.selected => t.text.primary,
            (Entry::Dir { expanded: false }, _) => t.text.muted,
            _ => t.text.secondary,
        };

        let chevron = match self.entry {
            Entry::Dir { expanded } => Some(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(sizes::TREE_CHEVRON)
                    .child(icon(
                        if expanded {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        },
                        px(12.),
                        if expanded { t.text.faint } else { separator(t) },
                    )),
            ),
            // Files keep the chevron slot empty so their icon lines up with
            // the labels of sibling directories.
            Entry::File => Some(div().flex_none().w(sizes::TREE_CHEVRON)),
            Entry::Header | Entry::Item => None,
        };
        let icon = self.icon.or_else(|| {
            (self.entry == Entry::File && self.file_icon)
                .then(|| FileIcon::for_path(&self.label).into_any_element())
        });

        let trailing = self.git.and_then(|status| match self.entry {
            Entry::File => status.letter().map(|letter| {
                div()
                    .ml_auto()
                    .pl(px(8.))
                    .flex_none()
                    .text_size(t.font.ui_size_xs)
                    .text_color(status.color(t))
                    .child(letter)
                    .into_any_element()
            }),
            _ => (status != GitStatus::Ignored).then(|| {
                div()
                    .ml_auto()
                    .flex_none()
                    .size(sizes::DOT)
                    .rounded_full()
                    .bg(status.color(t))
                    .into_any_element()
            }),
        });

        // The fills are inset and rounded like every other list row in Glint (the Work list,
        // the palette). A selected row keeps its own under the pointer.
        let (hover, selected) = (t.surface.hover, self.selected);
        div()
            .id(self.id)
            .test_support()
            .flex()
            .items_center()
            .h(t.metrics.row_height)
            .mx(px(6.))
            .rounded(t.radius.sm)
            .pl(Self::indent(self.depth))
            .pr(px(10.))
            .text_size(t.font.ui_size)
            .whitespace_nowrap()
            // Always there: one that comes and goes would leave the old fill on a row that has
            // just been selected.
            .hover(move |row| if selected { row } else { row.bg(hover) })
            .when(selected, |row| row.bg(Self::selected_fill(t)))
            .when_some(self.on_click, |this, handler| {
                this.cursor_pointer()
                    .on_click(move |event, window, cx| handler(event, window, cx))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .w_full()
                    .text_color(label_color)
                    // The tree's root heads the tool as a header's title does.
                    .when(self.entry == Entry::Header, |this| {
                        this.font_weight(FontWeight::MEDIUM)
                    })
                    .children(chevron)
                    .children(icon)
                    .child(div().min_w_0().truncate().child(self.label))
                    .children(trailing),
            )
    }
}
