//! "Preferences: Color Theme" (⌘K ⌘T) and "Preferences: Theme Base Color":
//! the shadcn/ui themes in Glint's popup, each shown on the window as the
//! selection moves onto it (as VS Code's theme picker does).
//!
//! - **Theme**: the Nova themes, dark then light, one per shadcn accent
//!   ("Nova Blue Dark", a dot of its color), then the themes of the shadcn CSS
//!   files in the themes folder, then the color themes of VS Code extensions
//!   (installed in Glint, VS Code, Cursor …); then Base Color…, Style…, File
//!   Icon Theme… (the other lists) and Open Themes Folder….
//! - **Base color**: shadcn's grays for the Nova themes — Neutral, Stone,
//!   Zinc, Gray, Slate.
//! - **Style**: shadcn's styles — Vega, Nova, Maia, Lyra, Mira, Luma, Sera,
//!   Rhea: the corners, density and elevation of every theme.
//! - **File icon theme**: Seti (built in), then the file icon themes of
//!   extensions (Material Icon Theme, vscode-icons …).
//!
//! ↵ keeps the choice (`workbench.colorTheme`, `glint.theme.baseColor`,
//! `glint.theme.style` or `workbench.iconTheme`); Esc puts the one there was
//! back.

use std::ops::Range;

use glint_project::fuzzy_match_paths;
use glint_theme::{AccentColor, Appearance, BaseColor, Style, Theme};
use glint_ui::picker::{KeyHint, Picker, PickerDelegate, PickerRow};
use glint_ui::{HighlightedLabel, IconName, icon};
use gpui_kit::{
    AnyElement, Context, DismissEvent, Hsla, IntoElement, SharedString, Styled, Task, Window, div,
    px,
};

/// Shows a theme choice on the windows without keeping it.
type Preview = std::rc::Rc<dyn Fn(&ThemeChoice, &mut gpui_kit::App)>;

/// Keeps what the picker ended on (or shows the themes folder).
type Finish = std::rc::Rc<dyn Fn(ThemeOutcome, &mut Window, &mut gpui_kit::App)>;

/// Where a theme picker shows what it previews and keeps what is picked: a project window, or the
/// Agents window.
#[derive(Clone)]
pub struct ThemeHost {
    preview: Preview,
    finish: Finish,
}

impl ThemeHost {
    /// A host that shows a choice with `preview` and keeps the picker's outcome with
    /// `finish`.
    pub fn new(
        preview: impl Fn(&ThemeChoice, &mut gpui_kit::App) + 'static,
        finish: impl Fn(ThemeOutcome, &mut Window, &mut gpui_kit::App) + 'static,
    ) -> Self {
        Self {
            preview: std::rc::Rc::new(preview),
            finish: std::rc::Rc::new(finish),
        }
    }
}

/// Which list the picker shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeList {
    /// Every theme.
    Themes,
    /// The Nova themes' base colors.
    BaseColors,
    /// The shadcn styles.
    Styles,
    /// The file icon themes.
    IconThemes,
}

/// What the picker shows on the window, or keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThemeChoice {
    /// The theme of this name.
    Theme(String),
    /// The Nova themes on this base color.
    Base(BaseColor),
    /// The theme in this style.
    Style(Style),
    /// The file icon theme of this id.
    IconTheme(String),
}

/// What confirming the picker does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThemeOutcome {
    /// Keep this.
    Keep(ThemeChoice),
    /// Create the themes folder if needed and show it in Finder.
    OpenFolder,
}

/// A theme the list offers: its name, its look, the dot it shows.
#[derive(Clone, Debug)]
pub struct ThemeEntry {
    /// `Nova Blue Dark`, `Claude Light`.
    pub name: String,
    /// Dark or light.
    pub appearance: Appearance,
    /// Its accent (a dot before the name).
    pub swatch: Hsla,
    /// From a shadcn file.
    pub from_file: bool,
    /// The display name of the extension it comes from.
    pub extension: Option<SharedString>,
}

impl ThemeEntry {
    /// The entries of every theme there is: Nova's, dark then light, then
    /// `files`.
    pub fn all(files: &[Theme]) -> Vec<ThemeEntry> {
        let mut entries = Vec::new();
        for appearance in [Appearance::Dark, Appearance::Light] {
            for accent in AccentColor::ALL {
                entries.push(ThemeEntry {
                    name: Theme::nova_name(appearance, accent),
                    appearance,
                    swatch: accent.swatch(appearance),
                    from_file: false,
                    extension: None,
                });
            }
        }
        entries.extend(files.iter().map(|theme| ThemeEntry {
            name: theme.name.to_string(),
            appearance: theme.appearance,
            swatch: theme.accent.primary,
            from_file: true,
            extension: None,
        }));
        entries
    }

    /// The entry of an extension's color theme `theme`, from `extension`.
    pub fn from_extension(theme: &Theme, extension: SharedString) -> ThemeEntry {
        ThemeEntry {
            name: theme.name.to_string(),
            appearance: theme.appearance,
            swatch: theme.accent.primary,
            from_file: false,
            extension: Some(extension),
        }
    }

    /// Which group of the list it is in.
    fn group(&self) -> Group {
        if self.extension.is_some() {
            Group::Extensions
        } else if self.from_file {
            Group::Files
        } else {
            Group::Nova(self.appearance)
        }
    }
}

/// A file icon theme the list offers.
#[derive(Clone, Debug)]
pub struct IconThemeEntry {
    /// Its id (`workbench.iconTheme`).
    pub id: String,
    /// Its name.
    pub label: String,
    /// The display name of the extension it comes from (`None`: built in).
    pub extension: Option<SharedString>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Nova(Appearance),
    Files,
    Extensions,
}

#[derive(Clone, Debug)]
enum Row {
    Heading(SharedString),
    Theme {
        ix: usize,
        ranges: Vec<Range<usize>>,
    },
    Base {
        base: BaseColor,
        ranges: Vec<Range<usize>>,
    },
    Style {
        style: Style,
        ranges: Vec<Range<usize>>,
    },
    IconTheme {
        ix: usize,
        ranges: Vec<Range<usize>>,
    },
    /// Base Color… (to the second list).
    ToBaseColors,
    /// Style… (to the third list).
    ToStyles,
    /// File Icon Theme… (to the fourth list).
    ToIconThemes,
    OpenFolder,
}

/// The [`PickerDelegate`] of the theme picker.
pub struct ThemePicker {
    host: Option<ThemeHost>,
    list: ThemeList,
    entries: Vec<ThemeEntry>,
    /// The theme, base color and style the settings have (what Esc puts
    /// back).
    current: String,
    base: BaseColor,
    style: Style,
    icon_themes: Vec<IconThemeEntry>,
    /// The file icon theme the settings have.
    icon_theme: String,
    rows: Vec<Row>,
    selected: usize,
    /// What is on the window now.
    shown: Option<ThemeChoice>,
}

impl ThemePicker {
    /// A picker for `host` at `list`, offering `entries`; `current`, `base` and
    /// `style` are what the settings have.
    pub fn new(
        host: Option<ThemeHost>,
        list: ThemeList,
        entries: Vec<ThemeEntry>,
        current: String,
        base: BaseColor,
        style: Style,
    ) -> Self {
        let mut picker = Self {
            host,
            list,
            entries,
            current,
            base,
            style,
            icon_themes: Vec::new(),
            icon_theme: String::new(),
            rows: Vec::new(),
            selected: 0,
            shown: None,
        };
        picker.rebuild("");
        picker
    }

    /// Offers `entries` in the file icon theme list; `current` is the id the
    /// settings have.
    pub fn with_icon_themes(mut self, entries: Vec<IconThemeEntry>, current: String) -> Self {
        self.icon_themes = entries;
        self.icon_theme = current;
        self.rebuild("");
        self
    }

    /// The labels of the rows as drawn (tests).
    pub fn row_labels(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|row| match row {
                Row::Heading(h) => format!("# {h}"),
                Row::Theme { ix, .. } => self.entries[*ix].name.clone(),
                Row::Base { base, .. } => base.name().to_string(),
                Row::Style { style, .. } => style.name().to_string(),
                Row::IconTheme { ix, .. } => self.icon_themes[*ix].label.clone(),
                Row::ToBaseColors => "Base Color…".into(),
                Row::ToStyles => "Style…".into(),
                Row::ToIconThemes => "File Icon Theme…".into(),
                Row::OpenFolder => "Open Themes Folder…".into(),
            })
            .collect()
    }

    /// The selected row's label (tests).
    pub fn selected_label(&self) -> Option<String> {
        self.row_labels().get(self.selected).cloned()
    }

    /// The list shown.
    pub fn list(&self) -> ThemeList {
        self.list
    }

    fn rebuild(&mut self, query: &str) {
        let query = query.trim();
        let matches = |text: &str| -> Option<Vec<Range<usize>>> {
            if query.is_empty() {
                return Some(Vec::new());
            }
            fuzzy_match_paths([text], query, 1)
                .into_iter()
                .next()
                .map(|m| m.highlight_ranges())
        };
        let mut rows = Vec::new();
        match self.list {
            ThemeList::Themes => {
                let groups = [
                    ("Nova · Dark", Group::Nova(Appearance::Dark)),
                    ("Nova · Light", Group::Nova(Appearance::Light)),
                    ("From files", Group::Files),
                    ("From extensions", Group::Extensions),
                ];
                for (heading, group) in groups {
                    let found: Vec<Row> = self
                        .entries
                        .iter()
                        .enumerate()
                        .filter(|(_, entry)| entry.group() == group)
                        .filter_map(|(ix, entry)| {
                            // An extension's themes are found by its name too.
                            let ranges = matches(&entry.name).or_else(|| {
                                matches(entry.extension.as_deref()?).map(|_| Vec::new())
                            })?;
                            Some(Row::Theme { ix, ranges })
                        })
                        .collect();
                    if !found.is_empty() {
                        rows.push(Row::Heading(heading.into()));
                        rows.extend(found);
                    }
                }
                let more: Vec<Row> = [
                    Row::ToBaseColors,
                    Row::ToStyles,
                    Row::ToIconThemes,
                    Row::OpenFolder,
                ]
                .into_iter()
                .filter(|row| {
                    let label = match row {
                        Row::ToBaseColors => "Base Color…",
                        Row::ToStyles => "Style…",
                        Row::ToIconThemes => "File Icon Theme…",
                        _ => "Open Themes Folder…",
                    };
                    matches(label).is_some()
                })
                .collect();
                if !more.is_empty() {
                    rows.push(Row::Heading("More".into()));
                    rows.extend(more);
                }
            }
            ThemeList::BaseColors => {
                rows.extend(BaseColor::ALL.into_iter().filter_map(|base| {
                    Some(Row::Base {
                        base,
                        ranges: matches(base.name())?,
                    })
                }));
            }
            ThemeList::Styles => {
                rows.extend(Style::ALL.into_iter().filter_map(|style| {
                    Some(Row::Style {
                        style,
                        ranges: matches(style.name())?,
                    })
                }));
            }
            ThemeList::IconThemes => {
                rows.extend(
                    self.icon_themes
                        .iter()
                        .enumerate()
                        .filter_map(|(ix, entry)| {
                            let ranges = matches(&entry.label).or_else(|| {
                                matches(entry.extension.as_deref()?).map(|_| Vec::new())
                            })?;
                            Some(Row::IconTheme { ix, ranges })
                        }),
                );
            }
        }
        self.rows = rows;
        // The current one selected while nothing is typed; else the first.
        let current = self.rows.iter().position(|row| match row {
            Row::Theme { ix, .. } => {
                query.is_empty() && self.entries[*ix].name.eq_ignore_ascii_case(&self.current)
            }
            Row::Base { base, .. } => query.is_empty() && *base == self.base,
            Row::Style { style, .. } => query.is_empty() && *style == self.style,
            Row::IconTheme { ix, .. } => {
                query.is_empty() && self.icon_themes[*ix].id == self.icon_theme
            }
            _ => false,
        });
        self.selected = current
            .or_else(|| {
                self.rows
                    .iter()
                    .position(|row| !matches!(row, Row::Heading(_)))
            })
            .unwrap_or(0);
    }

    /// What the selected row shows on the window, if it is a theme or a base.
    fn choice(&self) -> Option<ThemeChoice> {
        match self.rows.get(self.selected)? {
            Row::Theme { ix, .. } => Some(ThemeChoice::Theme(self.entries[*ix].name.clone())),
            Row::Base { base, .. } => Some(ThemeChoice::Base(*base)),
            Row::Style { style, .. } => Some(ThemeChoice::Style(*style)),
            Row::IconTheme { ix, .. } => {
                Some(ThemeChoice::IconTheme(self.icon_themes[*ix].id.clone()))
            }
            _ => None,
        }
    }

    /// Shows the selected theme on the window (after this update: the
    /// workspace may be the one updating the picker).
    fn preview(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(choice) = self.choice() else {
            return;
        };
        if self.shown.as_ref() == Some(&choice) {
            return;
        }
        self.shown = Some(choice.clone());
        if let Some(host) = self.host.clone() {
            window.defer(cx, move |_, cx| (host.preview)(&choice, cx));
        }
    }

    fn finish(
        &mut self,
        outcome: ThemeOutcome,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) {
        // Kept: Esc's putting back is not wanted.
        self.shown = None;
        if let Some(host) = self.host.clone() {
            window.defer(cx, move |window, cx| (host.finish)(outcome, window, cx));
        }
        cx.emit(DismissEvent);
    }

    /// Whether the picker showed something on the window that it was not
    /// asked to keep (the workspace puts the settings' theme back).
    pub fn previewed(&self) -> bool {
        self.shown.is_some()
    }
}

impl PickerDelegate for ThemePicker {
    fn placeholder(&self) -> SharedString {
        match self.list {
            ThemeList::Themes => "Select Color Theme".into(),
            ThemeList::BaseColors => "Select the Base Color of the Nova Themes".into(),
            ThemeList::Styles => "Select the Style of the Interface".into(),
            ThemeList::IconThemes => "Select File Icon Theme".into(),
        }
    }

    fn match_count(&self) -> usize {
        self.rows.len()
    }

    fn selected_index(&self) -> usize {
        self.selected
    }

    fn set_selected_index(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) {
        self.selected = ix;
        self.preview(window, cx);
    }

    fn update_matches(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        self.rebuild(query);
        self.preview(window, cx);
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
        let dot = |color: Hsla| {
            div()
                .flex_none()
                .size(px(12.))
                .rounded_full()
                .bg(color)
                .border_1()
                .border_color(t.border.subtle)
        };
        match row {
            Row::Heading(_) => div().into_any_element(),
            Row::Theme { ix, ranges } => {
                let entry = &self.entries[*ix];
                let row = PickerRow::new(HighlightedLabel::new(entry.name.clone(), ranges.clone()))
                    .leading(dot(entry.swatch));
                let row = if let Some(extension) = &entry.extension {
                    row.detail(extension.clone())
                } else if entry.from_file {
                    row.detail("shadcn file")
                } else {
                    row
                };
                if entry.name.eq_ignore_ascii_case(&self.current) {
                    row.selected(selected)
                        .trailing_text("current")
                        .into_any_element()
                } else {
                    row.into_any_element()
                }
            }
            Row::Base { base, ranges } => {
                let row = PickerRow::new(HighlightedLabel::new(base.name(), ranges.clone()))
                    .leading(dot(base.swatch()))
                    .detail(match base {
                        BaseColor::Neutral => "achromatic",
                        BaseColor::Stone => "warm",
                        BaseColor::Zinc => "cool, faintly blue",
                        BaseColor::Gray => "cool",
                        BaseColor::Slate => "blue",
                    });
                if *base == self.base {
                    row.selected(selected)
                        .trailing_text("current")
                        .into_any_element()
                } else {
                    row.into_any_element()
                }
            }
            Row::Style { style, ranges } => {
                let row = PickerRow::new(HighlightedLabel::new(style.name(), ranges.clone()))
                    .leading(corner(*style, t))
                    .detail(format!(
                        "{} · {} rows",
                        style.description(),
                        rows_of(*style)
                    ));
                if *style == self.style {
                    row.selected(selected)
                        .trailing_text("current")
                        .into_any_element()
                } else {
                    row.into_any_element()
                }
            }
            Row::IconTheme { ix, ranges } => {
                let entry = &self.icon_themes[*ix];
                let row =
                    PickerRow::new(HighlightedLabel::new(entry.label.clone(), ranges.clone()))
                        .leading(icon(
                            if entry.extension.is_some() {
                                IconName::Image
                            } else {
                                IconName::FileCode
                            },
                            px(14.),
                            t.text.primary,
                        ))
                        .detail(entry.extension.clone().unwrap_or_else(|| "built in".into()));
                if entry.id == self.icon_theme {
                    row.selected(selected)
                        .trailing_text("current")
                        .into_any_element()
                } else {
                    row.into_any_element()
                }
            }
            Row::ToIconThemes => {
                let current = self
                    .icon_themes
                    .iter()
                    .find(|entry| entry.id == self.icon_theme)
                    .map_or_else(|| self.icon_theme.clone(), |entry| entry.label.clone());
                PickerRow::new(HighlightedLabel::new("File Icon Theme…", Vec::new()))
                    .leading(icon(IconName::Image, px(14.), t.text.primary))
                    .detail(format!("{current} · icons of files and folders"))
                    .into_any_element()
            }
            Row::ToStyles => PickerRow::new(HighlightedLabel::new("Style…", Vec::new()))
                .leading(corner(self.style, t))
                .detail(format!(
                    "{} · corners, density and shadows",
                    self.style.name()
                ))
                .into_any_element(),
            Row::ToBaseColors => PickerRow::new(HighlightedLabel::new("Base Color…", Vec::new()))
                .leading(dot(self.base.swatch()))
                .detail(format!(
                    "{} · the grays of the Nova themes",
                    self.base.name()
                ))
                .into_any_element(),
            Row::OpenFolder => {
                PickerRow::new(HighlightedLabel::new("Open Themes Folder…", Vec::new()))
                    .leading(icon(IconName::FolderOpen, px(14.), t.text.primary))
                    .detail("put shadcn theme CSS files here")
                    .into_any_element()
            }
        }
    }

    fn confirm(&mut self, _secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(row) = self.rows.get(self.selected).cloned() else {
            return;
        };
        match row {
            Row::Heading(_) => {}
            Row::Theme { .. } | Row::Base { .. } | Row::Style { .. } | Row::IconTheme { .. } => {
                if let Some(choice) = self.choice() {
                    self.finish(ThemeOutcome::Keep(choice), window, cx);
                }
            }
            Row::ToBaseColors | Row::ToStyles | Row::ToIconThemes => {
                self.list = match row {
                    Row::ToStyles => ThemeList::Styles,
                    Row::ToIconThemes => ThemeList::IconThemes,
                    _ => ThemeList::BaseColors,
                };
                cx.defer_in(window, |picker, window, cx| {
                    picker.set_query("", window, cx)
                });
            }
            Row::OpenFolder => self.finish(ThemeOutcome::OpenFolder, window, cx),
        }
    }

    fn backspace_on_empty(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) -> bool {
        if self.list == ThemeList::Themes {
            return false;
        }
        self.list = ThemeList::Themes;
        cx.defer_in(window, |picker, window, cx| {
            picker.set_query("", window, cx)
        });
        true
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        match self.list {
            ThemeList::Themes => vec![
                KeyHint::new("enter", "keep"),
                KeyHint::new("escape", "back"),
            ],
            ThemeList::BaseColors | ThemeList::Styles | ThemeList::IconThemes => vec![
                KeyHint::new("enter", "keep"),
                KeyHint::new("backspace", "themes"),
            ],
        }
    }

    fn empty_text(&self) -> SharedString {
        "No theme matches".into()
    }
}

/// A corner drawn in `style`'s shape: a 12px square rounded as its buttons.
fn corner(style: Style, t: &Theme) -> impl IntoElement {
    let radius = Theme::dark().with_style(style).radius.md * 0.45;
    div()
        .flex_none()
        .size(px(12.))
        .rounded(radius)
        .border_1()
        .border_color(t.text.muted)
}

/// How tall `style`'s rows are: `24px`.
fn rows_of(style: Style) -> String {
    let height = f32::from(Theme::dark().with_style(style).metrics.row_height);
    format!("{height}px")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `list` with a theme of a shadcn file, one of an extension, and two icon themes.
    fn picker(list: ThemeList) -> ThemePicker {
        let files = glint_theme::shadcn::themes("claude", ":root { --background: #faf9f5; }");
        let mut entries = ThemeEntry::all(&files);
        let mut night = Theme::dark();
        night.name = "Acme Night".into();
        entries.push(ThemeEntry::from_extension(&night, "Quiet Colors".into()));
        let icons = |id: &str, label: &str, extension: Option<&'static str>| IconThemeEntry {
            id: id.into(),
            label: label.into(),
            extension: extension.map(SharedString::from),
        };
        ThemePicker::new(
            None,
            list,
            entries,
            "Nova Emerald Dark".into(),
            BaseColor::Zinc,
            Style::Luma,
        )
        .with_icon_themes(
            vec![
                icons("vs-seti", "Seti (Visual Studio Code)", None),
                icons("pkief.material", "Material", Some("Icons by PKief")),
            ],
            "pkief.material".into(),
        )
    }

    /// Each list with what is typed: its rows, and the one selected: the current one while
    /// nothing is typed, else the first that is not a heading.
    #[test]
    fn each_theme_list_groups_its_rows_and_narrows() {
        use ThemeList::{BaseColors, IconThemes, Styles, Themes};
        // Nova's themes are one an accent; the first of each look stands for them here.
        let themes = picker(Themes);
        let mut rows = themes.row_labels();
        rows.retain(|row| !row.starts_with("Nova ") || row.starts_with("Nova Amber"));
        assert_eq!(
            rows,
            [
                "# Nova · Dark",
                "Nova Amber Dark",
                "# Nova · Light",
                "Nova Amber Light",
                "# From files",
                "Claude Light",
                "# From extensions",
                "Acme Night",
                "# More",
                "Base Color…",
                "Style…",
                "File Icon Theme…",
                "Open Themes Folder…",
            ]
        );
        assert_eq!(
            themes.selected_label().as_deref(),
            Some("Nova Emerald Dark")
        );

        let theme = |name: &str| Some(ThemeChoice::Theme(name.into()));
        let icon_theme = |id: &str| Some(ThemeChoice::IconTheme(id.into()));
        for (list, typed, rows, chosen) in [
            (
                Themes,
                "rose light",
                &["# Nova · Light", "Nova Rose Light"][..],
                theme("Nova Rose Light"),
            ),
            // Found by its extension's name.
            (
                Themes,
                "quiet",
                &["# From extensions", "Acme Night"],
                theme("Acme Night"),
            ),
            (Themes, "base", &["# More", "Base Color…"], None),
            (Themes, "style", &["# More", "Style…"], None),
            (
                BaseColors,
                "",
                &["Neutral", "Stone", "Zinc", "Gray", "Slate"],
                Some(ThemeChoice::Base(BaseColor::Zinc)),
            ),
            (
                BaseColors,
                "sl",
                &["Slate"],
                Some(ThemeChoice::Base(BaseColor::Slate)),
            ),
            (
                Styles,
                "",
                &[
                    "Vega", "Nova", "Maia", "Lyra", "Mira", "Luma", "Sera", "Rhea",
                ],
                Some(ThemeChoice::Style(Style::Luma)),
            ),
            (
                Styles,
                "lyr",
                &["Lyra"],
                Some(ThemeChoice::Style(Style::Lyra)),
            ),
            (
                IconThemes,
                "",
                &["Seti (Visual Studio Code)", "Material"],
                icon_theme("pkief.material"),
            ),
            (
                IconThemes,
                "seti",
                &["Seti (Visual Studio Code)"],
                icon_theme("vs-seti"),
            ),
            (
                IconThemes,
                "icons by",
                &["Material"],
                icon_theme("pkief.material"),
            ),
        ] {
            let mut picker = picker(list);
            picker.rebuild(typed);
            assert_eq!(picker.row_labels(), rows, "{list:?} {typed}");
            assert_eq!(picker.choice(), chosen, "{list:?} {typed}");
        }
        assert_eq!(rows_of(Style::Mira), "22px", "beside a style's name");
    }
}
