//! Islands: the rounded panels of the Fleet layout, with a header of tab pills
//! and a "+" button, and a body.
//!
//! ```ignore
//! use glint_ui::{FileIcon, Island, IslandTab, Chip, Tone};
//! Island::new("editor")
//!     .focused(true)                                   // active tab gets the shadcn trigger look
//!     .tab(IslandTab::new("t1", "element.rs").icon(FileIcon::for_path("element.rs"))
//!         .selected(true).closable(true))
//!     .tab(IslandTab::new("t2", "editor.rs").dirty(true).closable(true))
//!     .tab(IslandTab::new("t3", "buffer.rs").preview(true))   // italic preview tab
//!     .on_add(|_, _, _| {})                            // shows "+"
//!     .header_end(Chip::new("▲ 2").tone(Tone::Warning))
//!     .flex_1()                                        // islands are `Styled`
//!     .child(editor_view)
//! ```

use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, Refineable, RenderOnce, SharedString, StatefulInteractiveElement,
    StyleRefinement, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use smallvec::SmallVec;

use crate::assets::IconName;
use crate::icon::icon;
use crate::style::{Tone, active_tab_border, active_tab_fill, selected_hover, sizes};

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

const TAB_GROUP: &str = "glint-island-tab";

enum Leading {
    Element(AnyElement),
    Lucide(IconName),
}

/// Longest tab title, in characters (JetBrains Mono takes about 7.2px per character at 12px, so a
/// pill stays within 220px; a proportional UI font takes less).
pub const TAB_TITLE_CHARS: usize = 28;
/// Longest tab detail (parent folder) in characters.
pub const TAB_DETAIL_CHARS: usize = 18;

/// Shortens `text` to at most `max` characters with `…` in the middle, keeping the
/// end (a file's extension, a path's last folder) readable.
pub fn middle_ellipsis(text: &str, max: usize) -> SharedString {
    let count = text.chars().count();
    if count <= max || max < 3 {
        return SharedString::from(text.to_string());
    }
    let keep = max - 1;
    let head = keep.div_ceil(2);
    let tail = keep - head;
    let start: String = text.chars().take(head).collect();
    let end: String = text.chars().skip(count - tail).collect();
    format!("{start}…{end}").into()
}

/// Whether an inactive tab with this label is wider than [`sizes::TAB_MIN_WIDTH`], so a
/// crowded strip may shrink it to that. A shorter tab keeps its own width (a floor that
/// widened "Git 3" would push "+" away for nothing). The label's width is
/// reckoned from its characters in JetBrains Mono (see [`TAB_TITLE_CHARS`]).
///
/// A tab drawn as its icon alone (`icon_only`, with an icon to draw) never shrinks: its
/// label is not drawn, so the floor would only stretch the icon's pill into an empty
/// 120px slot, as "Extensions" did beside "Chats" in 0.8.0.
pub fn tab_can_shrink(title: &str, detail: Option<&str>, icon_only: bool) -> bool {
    if icon_only {
        return false;
    }
    // Border and padding 22, file icon 16, two inner gaps 14, close slot 14.
    const FIXED: f32 = 66.;
    const CHAR: f32 = 7.2;
    let chars = title.chars().count().min(TAB_TITLE_CHARS)
        + detail.map_or(0, |d| d.chars().count().min(TAB_DETAIL_CHARS) + 1);
    FIXED + chars as f32 * CHAR > f32::from(sizes::TAB_MIN_WIDTH)
}

/// A tab pill in an island header (26px, `radius.md`), styled as a shadcn
/// tab trigger.
///
/// States: inactive (muted text, hover overlay), `selected` (foreground text,
/// `input/30` fill, in every island), selected in a focused island (plus a 1px
/// `input` border), `preview` (italic). Hover adds the hover layer over whatever
/// fill the tab has, so the active tab brightens under the pointer too. A dirty tab
/// (active or not) shows a dot that turns into × on hover when the tab is closable.
///
/// shadcn: kit `Tab` (shadcn Tabs). Not used: kit's tab has one selected look, an island's
/// has two (in the focused island a fill and a border, in the others text only; DESIGN.md
/// "Who decides what"), and a dirty dot that turns into × on hover.
#[derive(IntoElement)]
pub struct IslandTab {
    id: ElementId,
    title: SharedString,
    detail: Option<SharedString>,
    leading: Option<Leading>,
    badge: Option<(SharedString, Tone)>,
    selected: bool,
    focused: bool,
    dirty: bool,
    preview: bool,
    closable: bool,
    icon_only: bool,
    on_click: Option<ClickHandler>,
    on_close: Option<ClickHandler>,
}

impl IslandTab {
    /// A tab with a title.
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            detail: None,
            leading: None,
            badge: None,
            selected: false,
            focused: false,
            dirty: false,
            preview: false,
            closable: false,
            icon_only: false,
            on_click: None,
            on_close: None,
        }
    }

    /// Muted secondary text after the title, e.g. the parent folder that tells two
    /// `mod.rs` tabs apart (`mod.rs  editor/`).
    pub fn detail(mut self, text: impl Into<SharedString>) -> Self {
        self.detail = Some(text.into());
        self
    }

    /// A leading element, usually a [`crate::FileIcon`].
    pub fn icon(mut self, element: impl IntoElement) -> Self {
        self.leading = Some(Leading::Element(element.into_any_element()));
        self
    }

    /// A leading 13px Lucide icon drawn in the tab's text color.
    pub fn lucide(mut self, name: IconName) -> Self {
        self.leading = Some(Leading::Lucide(name));
        self
    }

    /// A small counter after the title ("Git 4", "Problems 2").
    pub fn badge(mut self, text: impl Into<SharedString>, tone: Tone) -> Self {
        self.badge = Some((text.into(), tone));
        self
    }

    /// Marks the active tab of its island.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Draws the focused-island style (set automatically by [`Island::focused`]
    /// for the selected tab).
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    /// Unsaved changes: shows a dot.
    pub fn dirty(mut self, dirty: bool) -> Self {
        self.dirty = dirty;
        self
    }

    /// A preview tab (opened by a single click; replaced by the next one):
    /// the title is drawn in italics.
    pub fn preview(mut self, preview: bool) -> Self {
        self.preview = preview;
        self
    }

    /// Draws only the tab's icon (a panel island's tab not in front): its name is the tooltip. A
    /// tab with no icon keeps its title.
    pub fn icon_only(mut self, icon_only: bool) -> Self {
        self.icon_only = icon_only;
        self
    }

    /// Whether the tab draws its icon alone: asked for, and it has an icon to draw.
    fn draws_icon_only(&self) -> bool {
        self.icon_only && self.leading.is_some()
    }

    /// Whether a crowded strip may shrink this tab to [`sizes::TAB_MIN_WIDTH`]. The one
    /// rule for every island: the pill follows it, and a strip that wraps the pill in a
    /// slot of its own (a pane's drag target) asks the pill instead of working it out again,
    /// so the two cannot disagree. Ask it once the tab's icon, title and detail are set.
    pub fn shrinks(&self) -> bool {
        !self.selected
            && tab_can_shrink(&self.title, self.detail.as_deref(), self.draws_icon_only())
    }

    /// Shows a × button (always on the focused active tab, otherwise on hover).
    pub fn closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }

    /// Click on the tab.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// Click on ×; implies [`Self::closable`].
    pub fn on_close(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.closable = true;
        self.on_close = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for IslandTab {
    fn render(mut self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let focused = self.selected && self.focused;
        // shadcn Tabs (DESIGN.md): the active tab of every island keeps its
        // `input/30` fill and foreground text, so moving focus elsewhere never
        // hides which tab is shown; the focused island's adds the 1px `input`
        // border. Inactive tabs are muted.
        let text_color = if self.selected {
            t.text.primary
        } else {
            t.text.muted
        };
        let transparent = t.border.strong.alpha(0.);
        let (bg, border) = if self.selected {
            let fill = active_tab_fill(t);
            (
                Some(fill),
                if focused {
                    active_tab_border(t)
                } else {
                    transparent
                },
            )
        } else {
            (None, transparent)
        };
        // The pointer adds the hover layer, on the active tab too (over its fill):
        // a tab answers the pointer even when it is already the one shown.
        let hover_bg = Some(match bg {
            Some(fill) => selected_hover(t, fill),
            None => t.surface.hover,
        });
        // The overlay × must hide the label end, so it sits on an opaque fill.
        let overlay_bg = t.surface.panel.blend(t.surface.hover);

        // A tab drawn as its icon alone keeps no room for × and shows none: the room reads as an
        // empty slot beside the icon. As in VS Code's side bar, the tool is closed from its tab
        // once it is in front.
        let icon_only = self.draws_icon_only();
        let shrinks = self.shrinks();
        if icon_only {
            self.closable = false;
        }
        let close_always = self.closable && focused;
        // Every closable tab keeps room for × so the hover button never covers the
        // end of the label (VS Code and Fleet do the same).
        let reserve_slot = self.dirty || self.closable;
        let close_color = t.text.muted;
        let close_hover = t.text.primary;

        let close_button = |id: &str| {
            let mut button = div()
                .id(SharedString::from(id.to_string()))
                .flex()
                .items_center()
                .justify_center()
                .size(px(14.))
                .rounded(t.radius.xs)
                .cursor_pointer()
                .text_color(close_color)
                .hover(move |s| s.text_color(close_hover))
                .child(icon(IconName::X, px(12.), close_color));
            if let Some(handler) = self.on_close.clone() {
                button = button.on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    handler(event, window, cx)
                });
            }
            button
        };

        let leading = self.leading.map(|leading| {
            div().flex_none().child(match leading {
                Leading::Element(element) => element,
                Leading::Lucide(name) => icon(name, sizes::ICON_SM, text_color).into_any_element(),
            })
        });
        // A strip too narrow for its tabs shrinks the inactive ones first, their labels
        // ending in "…", down to [`sizes::TAB_MIN_WIDTH`]; the strip scrolls only past
        // that (`shrinks`, from [`IslandTab::shrinks`]). The selected tab keeps its whole
        // name: it is what the island shows.
        div()
            .id(self.id)
            .group(TAB_GROUP)
            .relative()
            .flex()
            .when(shrinks, |this| {
                this.flex_shrink_1()
                    .min_w(sizes::TAB_MIN_WIDTH)
                    .overflow_hidden()
            })
            .when(!shrinks, |this| this.flex_none())
            .items_center()
            .gap(sizes::TAB_INNER_GAP)
            .h(t.metrics.tab_height)
            .px(sizes::TAB_PADDING)
            .rounded(t.radius.md)
            .border_1()
            .border_color(border)
            .when_some(bg, |this, bg| this.bg(bg))
            .when_some(hover_bg, |this, hover| this.hover(move |s| s.bg(hover)))
            .text_size(t.font.ui_size)
            .text_color(text_color)
            .when(self.preview, |this| this.italic())
            .whitespace_nowrap()
            .cursor_pointer()
            .when(icon_only, |this| this.px(sizes::TAB_INNER_GAP))
            .children(leading)
            .when(!icon_only, |this| {
                this.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(middle_ellipsis(&self.title, TAB_TITLE_CHARS)),
                )
            })
            .when_some(self.detail.filter(|_| !icon_only), |this, detail| {
                this.child(
                    div()
                        // The folder gives way before the name does.
                        .min_w_0()
                        .flex_shrink(4.)
                        .truncate()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.faint)
                        .not_italic()
                        .child(middle_ellipsis(&detail, TAB_DETAIL_CHARS)),
                )
            })
            .when_some(self.badge, |this, (text, tone)| {
                this.child(
                    div()
                        .flex_none()
                        .text_size(sizes::GLYPH_TEXT)
                        .text_color(tone.foreground(t))
                        .child(text),
                )
            })
            .when(reserve_slot, |this| {
                let dirty_dot = div()
                    .absolute()
                    .top(px(4.))
                    .left(px(4.))
                    .size(sizes::DOT)
                    .rounded_full()
                    .bg(t.text.muted);
                this.child(
                    div()
                        .relative()
                        .flex_none()
                        .size(px(14.))
                        // Unsaved changes: the dot stands in for × (also on the
                        // active tab) until the pointer is over the tab.
                        .when(self.dirty, |slot| {
                            slot.child(dirty_dot.when(self.closable, |dot| {
                                dot.group_hover(TAB_GROUP, |s| s.invisible())
                            }))
                        })
                        .when(self.closable, |slot| {
                            let hidden = !close_always || self.dirty;
                            slot.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .when(hidden, |c| {
                                        c.invisible().group_hover(TAB_GROUP, |s| s.visible())
                                    })
                                    .child(close_button("close")),
                            )
                        }),
                )
            })
            .when(self.closable && !reserve_slot, |this| {
                // No reserved slot: show × over the end of the pill on hover.
                this.child(
                    div()
                        .absolute()
                        .top(px(5.))
                        .right(px(4.))
                        .rounded(t.radius.xs)
                        .bg(overlay_bg)
                        .invisible()
                        .group_hover(TAB_GROUP, |s| s.visible())
                        .child(close_button("close-overlay")),
                )
            })
            .when_some(self.on_click, |this, handler| {
                this.on_click(move |event, window, cx| handler(event, window, cx))
            })
    }
}

/// The radius of an island's body at its bottom corners: the island's own, less its 1px
/// border. A view that paints its own fill down to an island's bottom (an editor, a
/// terminal) rounds the fill's bottom corners by it, so the island's corners stay round.
pub fn island_inner_radius(cx: &gpui_kit::App) -> gpui_kit::Pixels {
    glint_theme::theme(cx).radius.panel - gpui_kit::px(1.)
}

/// A rounded panel with a tab header and a body.
///
/// Islands implement [`Styled`] (size them with `.w()`, `.flex_1()`, …) and
/// [`ParentElement`] (children form the body).
///
/// shadcn: none as a whole: a shadcn Card with Tabs in Fleet's island layout (DESIGN.md
/// "Window anatomy"); kit's `dock` arranges panels, not islands.
#[derive(IntoElement)]
pub struct Island {
    id: ElementId,
    style: StyleRefinement,
    tabs: SmallVec<[IslandTab; 4]>,
    header_end: Option<AnyElement>,
    on_add: Option<ClickHandler>,
    show_add: bool,
    show_header: bool,
    focused: bool,
    focus_handle: Option<FocusHandle>,
    body: SmallVec<[AnyElement; 2]>,
}

impl Island {
    /// An empty island.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            tabs: SmallVec::new(),
            header_end: None,
            on_add: None,
            show_add: false,
            show_header: true,
            focused: false,
            focus_handle: None,
            body: SmallVec::new(),
        }
    }

    /// Adds a tab to the header.
    pub fn tab(mut self, tab: IslandTab) -> Self {
        self.tabs.push(tab);
        self
    }

    /// Adds several tabs.
    pub fn tabs(mut self, tabs: impl IntoIterator<Item = IslandTab>) -> Self {
        self.tabs.extend(tabs);
        self
    }

    /// Content at the right end of the header (counters, actions).
    pub fn header_end(mut self, element: impl IntoElement) -> Self {
        self.header_end = Some(element.into_any_element());
        self
    }

    /// Shows the "+" button after the tabs, with a click handler.
    pub fn on_add(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_add = Some(Rc::new(handler));
        self.show_add = true;
        self
    }

    /// Shows the "+" button without a handler (for previews).
    pub fn show_add(mut self, show: bool) -> Self {
        self.show_add = show;
        self
    }

    /// Hides the header (content-only islands such as the welcome screen).
    pub fn header(mut self, visible: bool) -> Self {
        self.show_header = visible;
        self
    }

    /// The island owns keyboard focus: its selected tab gets the active
    /// trigger fill and border.
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    /// Tracks `handle`: the island counts as focused while the handle or any
    /// of its descendants has focus, and clicking the island focuses it.
    pub fn track_focus(mut self, handle: &FocusHandle) -> Self {
        self.focus_handle = Some(handle.clone());
        self
    }
}

impl Styled for Island {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for Island {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.body.extend(elements);
    }
}

impl RenderOnce for Island {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focused = self.focused
            || self
                .focus_handle
                .as_ref()
                .is_some_and(|handle| handle.contains_focused(window, cx));
        let t = glint_theme::theme(cx);
        let header_height = t.metrics.island_header_height;
        let plus_color = t.text.faint;
        let plus_hover_bg = t.surface.hover;
        let plus_hover_fg = t.text.primary;

        let plus = self.show_add.then(|| {
            let button = div()
                .id("island-add")
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(sizes::PLUS_BUTTON)
                .rounded(t.radius.md)
                .cursor_pointer()
                .hover(move |s| s.bg(plus_hover_bg).text_color(plus_hover_fg))
                .child(icon(IconName::Plus, px(14.), plus_color));
            match self.on_add {
                Some(handler) => {
                    button.on_click(move |event, window, cx| handler(event, window, cx))
                }
                None => button,
            }
        });

        let header = self.show_header.then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(header_height)
                .px(sizes::ISLAND_HEADER_PADDING)
                .gap(sizes::TAB_GAP)
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .items_center()
                        .gap(sizes::TAB_GAP)
                        .overflow_hidden()
                        .children(self.tabs.into_iter().map(|tab| {
                            let is_selected = tab.selected;
                            tab.focused(focused && is_selected)
                        }))
                        .children(plus),
                )
                .when_some(self.header_end, |this, end| {
                    this.child(
                        div()
                            .ml_auto()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(6.))
                            .pr(px(6.))
                            .child(end),
                    )
                })
        });

        let mut root = div()
            .id(self.id)
            .flex()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .bg(t.surface.panel)
            .border_1()
            .border_color(t.border.subtle)
            .rounded(t.radius.panel)
            .shadow(t.shadow.panel.clone())
            .font_family(t.font.ui_family.clone())
            .text_color(t.text.secondary);
        root.style().refine(&self.style);
        if let Some(handle) = &self.focus_handle {
            root = root.track_focus(handle);
        }
        root.children(header).child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .children(self.body),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{IslandTab, middle_ellipsis};
    use crate::assets::IconName;

    /// Two bugs that people saw: a short tab was cut when a panel narrowed, and a tab that drew
    /// its icon alone took the width of its long name, a pill with nothing in it.
    #[test]
    fn a_tab_shrinks_only_while_its_long_name_shows() {
        let tab = |title: &'static str| IslandTab::new("tab", title);
        let icon = |title| tab(title).lucide(IconName::Blocks).icon_only(true);
        for (what, tab, shrinks) in [
            ("a name no wider than the floor", tab("main.rs"), false),
            ("a name wider than the floor", tab("Cargo.toml"), true),
            (
                "a short name after its folder",
                tab("mod.rs").detail("workspace/"),
                true,
            ),
            ("the tab in front", tab("Cargo.toml").selected(true), false),
            ("an icon alone", icon("Extensions"), false),
            ("an icon alone, a short name", icon("Git"), false),
            (
                "no icon to be alone, so the name",
                tab("Extensions").icon_only(true),
                true,
            ),
        ] {
            assert_eq!(tab.shrinks(), shrinks, "{what}");
        }
    }

    #[test]
    fn middle_ellipsis_keeps_both_ends() {
        assert_eq!(middle_ellipsis("main.rs", 24).as_ref(), "main.rs");
        let long = "a_really_long_module_name_for_tests.rs";
        let short = middle_ellipsis(long, 24);
        assert_eq!(short.chars().count(), 24);
        assert!(short.starts_with("a_really_lo"));
        assert!(short.ends_with("_tests.rs"));
        assert!(short.contains('…'));
    }
}
