//! The Release Notes tab: what changed in each version of Glint.
//!
//! The versions are listed on the left, newest first. On the right the selected version's summary
//! is a card (one row per area) and its detail follows as Markdown. In a tab narrower than
//! [`NARROW`] the list gives way to a select at the top of the column. The notes come from
//! `CHANGELOG.md` (`glint_update::notes`): the copy compiled into this build, or the copy inside an
//! installed update that waits for a restart. The design is
//! `docs/design/mockups/ReleaseNotes.dc.html`.

use std::cell::Cell;
use std::rc::Rc;

use glint_kit::button::Button;
use glint_kit::select::{Select, SelectOption, SelectSize};
use glint_ui::markdown::{self, Opens};
use glint_ui::{Chip, IconName, Tone, icon};
use glint_update::Version;
use glint_update::notes::VersionNotes;
use gpui_kit::base::TextView;
use gpui_kit::{
    AnyElement, App, Context, EventEmitter, FocusHandle, Focusable, FontWeight, InteractiveElement,
    IntoElement, ParentElement, Pixels, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Window, canvas, div, prelude::FluentBuilder as _, px,
};

use glint_base::item::{ItemEvent, TabIcon, TabItem};
pub use glint_base::notes_page::NotesPage;

/// The tab's title; the status bar's version item lights up while it is active.
pub const TITLE: &str = "Release Notes";

/// A tab narrower than this has no room for the 240px versions list beside a
/// readable card: the list gives way to a select above the card.
pub const NARROW: Pixels = px(640.);

/// Whether a link in the notes may open: only `https://` pages.
pub fn opens(url: &str) -> bool {
    url.starts_with("https://")
}

/// The Release Notes tab.
pub struct ReleaseNotesItem {
    page: NotesPage,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// How wide the tab was drawn last (zero until it is known): the next
    /// frame lays it out for that width.
    width: Rc<Cell<Pixels>>,
}

impl EventEmitter<ItemEvent> for ReleaseNotesItem {}

impl Focusable for ReleaseNotesItem {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ReleaseNotesItem {
    /// A tab showing `page`.
    pub fn new(page: NotesPage, cx: &mut Context<Self>) -> Self {
        Self {
            page,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            width: Rc::default(),
        }
    }

    /// Whether the tab is drawn without its versions list (narrower than
    /// [`NARROW`]); wide until its width is known.
    fn narrow(&self) -> bool {
        let width = self.width.get();
        width > px(0.) && width < NARROW
    }

    /// What the tab shows.
    pub fn page(&self) -> &NotesPage {
        &self.page
    }

    /// Shows another page (the tab is opened again, maybe for another version).
    pub fn show(&mut self, page: NotesPage, cx: &mut Context<Self>) {
        if self.page != page {
            self.page = page;
            self.scroll.set_offset(Default::default());
            cx.notify();
        }
    }

    /// Shows `version` on the right.
    pub fn select(&mut self, version: &Version, cx: &mut Context<Self>) {
        if self.page.selected != *version && self.page.select(version) {
            self.scroll.set_offset(Default::default());
            cx.notify();
        }
    }

    fn render_versions(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let rows = self
            .page
            .notes
            .versions
            .iter()
            .enumerate()
            .map(|(ix, notes)| {
                let version = notes.version.clone();
                let selected = version == self.page.selected;
                let label = version.to_string();
                div()
                    .id(("release-notes-version", ix))
                    .debug_selector(move || format!("release-notes-version-{label}"))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .h(px(32.))
                    .px(px(10.))
                    .rounded(t.radius.md)
                    .cursor_pointer()
                    .text_size(t.font.ui_size)
                    .map(|row| {
                        if selected {
                            row.bg(t.surface.selected)
                                .text_color(t.text.primary)
                                .font_weight(FontWeight::SEMIBOLD)
                        } else {
                            let hover = t.surface.hover;
                            row.text_color(t.text.secondary).hover(move |s| s.bg(hover))
                        }
                    })
                    .child(notes.version.to_string())
                    .when(self.page.is_new(&notes.version), |row| {
                        row.child(Chip::new("New").tone(Tone::Accent))
                    })
                    .child(
                        div()
                            .ml_auto()
                            .text_size(t.font.ui_size_xs)
                            .font_weight(FontWeight::NORMAL)
                            .text_color(t.text.muted)
                            .child(notes.short_date()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.select(&version, cx)))
            });
        div()
            .id("release-notes-versions")
            .debug_selector(|| "release-notes-versions".into())
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(2.))
            .w(px(240.))
            .h_full()
            .px(px(8.))
            .py(px(16.))
            .border_r_1()
            .border_color(t.border.subtle)
            .overflow_y_scroll()
            .child(
                div()
                    .px(px(10.))
                    .pt(px(4.))
                    .pb(px(8.))
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.muted)
                    .child("Versions"),
            )
            .children(rows)
            .into_any_element()
    }

    /// The versions as a select above the card, in a narrow tab: the shown
    /// one with its short date; its menu lists every version with its New
    /// chip and date, the shown one ticked.
    fn render_version_select(&self, cx: &mut Context<Self>) -> AnyElement {
        let shown = self.page.selected.clone();
        let label = match self.page.shown() {
            Some(notes) => format!("{} · {}", notes.version, notes.short_date()),
            None => shown.to_string(),
        };
        let rows: Vec<(Version, bool, String)> = self
            .page
            .notes
            .versions
            .iter()
            .map(|notes| {
                (
                    notes.version.clone(),
                    self.page.is_new(&notes.version),
                    notes.short_date(),
                )
            })
            .collect();
        let versions: Vec<Version> = rows.iter().map(|(version, ..)| version.clone()).collect();
        let options = rows.into_iter().map(|(version, new, date)| {
            let label = version.to_string();
            let row = format!("release-notes-version-row-{label}");
            SelectOption::new(label.clone()).content(
                div()
                    .debug_selector(move || row)
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(label)
                    .when(new, |line| {
                        // In the height of the row's words: the mark reaches a little into the
                        // room around them, and the row stays as high as the others.
                        line.child(
                            div()
                                .h(px(17.5))
                                .flex()
                                .items_center()
                                .child(Chip::new("New").tone(Tone::Accent)),
                        )
                    })
                    .child(glint_ui::menu::note(date, cx).ml_auto().pl(px(16.))),
            )
        });
        div()
            .debug_selector(|| "release-notes-version-select".into())
            .flex()
            .mb(px(16.))
            .child(
                Select::new("release-notes-version-select")
                    .size(SelectSize::Sm)
                    .accessibility_label("Version")
                    .value(label)
                    .options(options)
                    .selected(versions.iter().position(|version| *version == shown))
                    .on_change(cx.listener(move |this, ix: &usize, _, cx| {
                        if let Some(version) = versions.get(*ix) {
                            this.select(version, cx);
                        }
                    })),
            )
            .into_any_element()
    }

    fn render_card(&self, notes: &VersionNotes, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let version = &notes.version;
        let top = self.page.is_top(version);
        let accent = t.accent.primary;
        let rows = notes.summary.iter().enumerate().map(|(ix, area)| {
            let items = area
                .items
                .iter()
                .map(|item| format!("- {item}"))
                .collect::<Vec<_>>()
                .join("\n");
            // The chip in its 180px column beside the items; above them when
            // the card has no room for 300px of text beside it.
            div()
                .debug_selector(move || format!("release-notes-area-{ix}"))
                .flex()
                .flex_wrap()
                .gap_x(px(16.))
                .gap_y(px(8.))
                .py(px(11.))
                .border_t_1()
                .border_color(t.border.subtle)
                .child(
                    // A flex row, so the chip is as wide as its name.
                    div()
                        .w(px(180.))
                        .flex_none()
                        .flex()
                        .items_start()
                        .child(Chip::new(area.name.clone())),
                )
                .child(
                    div()
                        .debug_selector(move || format!("release-notes-area-items-{ix}"))
                        // 300px decides the wrap; alone on its line the
                        // items then take the card's width, narrower or wider.
                        .flex_grow(1.)
                        .flex_shrink(1.)
                        .flex_basis(px(300.))
                        .min_w_0()
                        .child(notes_view(
                            format!("release-notes-{version}-area-{ix}"),
                            items.into(),
                            cx,
                        )),
                )
        });
        div()
            .debug_selector(|| "release-notes-card".into())
            .flex()
            .flex_col()
            .px(px(24.))
            .pt(px(22.))
            .pb(px(10.))
            .rounded(t.radius.xl)
            .border_1()
            .map(|card| {
                if top {
                    card.border_color(accent.opacity(0.4))
                        .bg(accent.opacity(0.06))
                } else {
                    card.border_color(t.border.strong)
                }
            })
            .child(
                div()
                    .text_size(t.font.ui_size_xs)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if top { accent } else { t.text.muted })
                    .child(self.page.kicker(version)),
            )
            // The date goes under the version when it has no room beside it.
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_baseline()
                    .gap_x(px(14.))
                    .mt(px(4.))
                    .child(
                        div()
                            .text_size(t.font.ui_size_xl)
                            .font_weight(FontWeight::BOLD)
                            .text_color(t.text.primary)
                            .child(format!("Glint {version}")),
                    )
                    .child(
                        div()
                            .debug_selector(|| "release-notes-date".into())
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.muted)
                            .child(notes.long_date()),
                    ),
            )
            .when(self.page.offers_restart(version), |card| {
                card.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .mt(px(18.))
                        .pl(px(14.))
                        .pr(px(10.))
                        .py(px(8.))
                        .rounded(t.radius.lg)
                        .border_1()
                        .border_color(accent.opacity(0.4))
                        .bg(t.surface.panel)
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.primary)
                        .child(div().size(px(7.)).flex_none().rounded_full().bg(accent))
                        // The words wrap; Restart stays whole at the right.
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child("Installed. Restart Glint to use it."),
                        )
                        .child(
                            div().flex_none().child(
                                Button::new("release-notes-restart")
                                    .primary()
                                    .label("Restart")
                                    .on_click(|_, _, cx| {
                                        glint_base::updater::restart_to_update(cx)
                                    }),
                            ),
                        ),
                )
            })
            .child(div().flex().flex_col().mt(px(16.)).children(rows))
            .into_any_element()
    }

    fn render_detail(&self, notes: &VersionNotes, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.page.shows_detail() {
            return None;
        }
        let t = glint_theme::theme(cx).clone();
        let detail = div()
            .flex()
            .flex_col()
            .mt(px(40.))
            .max_w(px(740.))
            .child(
                div()
                    .pb(px(10.))
                    .border_b_1()
                    .border_color(t.border.subtle)
                    .text_size(t.font.ui_size_xs)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text.muted)
                    .child("In detail"),
            )
            .child(
                div()
                    .mt(px(18.))
                    .text_size(t.font.ui_size)
                    .child(notes_view(
                        format!("release-notes-{}-detail", notes.version),
                        notes.detail.clone().into(),
                        cx,
                    )),
            );
        Some(detail.into_any_element())
    }
}

/// A piece of the notes: its links open on the web, its code is in the kit's blocks.
fn notes_view(id: String, text: SharedString, cx: &App) -> TextView {
    let color = glint_theme::theme(cx).text.secondary;
    markdown::with_code_blocks(
        markdown::view(SharedString::from(id), text, Opens::Web),
        markdown::text_style(color, cx),
        "release-notes-copy-code",
        |_, _, _| Vec::new(),
        cx,
    )
    .selectable(true)
    .on_link_click(open_link)
}

/// A click on a link in the notes: `https://` opens in the browser, anything
/// else is ignored.
fn open_link(url: &SharedString, _: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App) {
    if opens(url) {
        cx.open_url(url);
    } else {
        log::info!("release notes: not opening {url}");
    }
}

impl Render for ReleaseNotesItem {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let shown = self.page.shown().cloned();
        let narrow = self.narrow();
        let select = narrow.then(|| self.render_version_select(cx));
        let right = div()
            .id("release-notes-body")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .max_w(px(860.))
                    .px(px(if narrow { 16. } else { 44. }))
                    .pt(px(if narrow { 20. } else { 36. }))
                    .pb(px(64.))
                    .children(select)
                    .when_some(shown, |column, notes| {
                        let card = self.render_card(&notes, cx);
                        let detail = self.render_detail(&notes, cx);
                        column.child(card).children(detail)
                    }),
            );
        let measured = self.width.clone();
        let view = cx.entity_id();
        div()
            .track_focus(&self.focus)
            .key_context("ReleaseNotes")
            .relative()
            .flex()
            .size_full()
            .font_family(t.font.ui_family.clone())
            .text_color(t.text.secondary)
            .when(!narrow, |tab| tab.child(self.render_versions(cx)))
            .child(right)
            // How wide the tab is: the next frame lays it out for that width.
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let width = bounds.size.width;
                        let was = measured.replace(width);
                        let narrow = |width: Pixels| width > px(0.) && width < NARROW;
                        if narrow(was) != narrow(width) {
                            cx.notify(view);
                            window.refresh();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
    }
}

impl TabItem for ReleaseNotesItem {
    fn tab_title(&self, _: &App) -> SharedString {
        TITLE.into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(IconName::Sparkles)
    }
}

/// The sparkle the tab and the status bar's version item share, in the accent.
pub fn sparkle(size: gpui_kit::Pixels, cx: &App) -> impl IntoElement {
    icon(
        IconName::Sparkles,
        size,
        glint_theme::theme(cx).accent.primary,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_links_open() {
        assert!(opens("https://tryglint.dev/install.sh"));
        for url in [
            "http://example.com",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "glint://command",
            "",
        ] {
            assert!(!opens(url), "{url}");
        }
    }
}
