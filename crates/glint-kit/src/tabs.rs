//! `tabs`: one of several pages, picked in a list.
//!
//! ```ignore
//! Tabs::new()
//!     .child(TabsList::new("pages").children([
//!         TabsTrigger::new("files").active(true).child("Files"),
//!         TabsTrigger::new("actions").on_click(show_actions).child("Actions"),
//!     ]))
//!     .child(TabsContent::new().child(page))
//! ```
//!
//! The keys (← → Home End, ↵ and Space) and the one stop for Tab are gpui-base's.

use gpui_kit::base::StyledExt as _;
use gpui_kit::base::{Tab, Tabs as TabList};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Axis, ClickEvent, Div, ElementId, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, RenderOnce, SharedString, StatefulInteractiveElement,
    StyleRefinement, Styled as _, Window, div, px,
};
use smallvec::SmallVec;

use crate::part::{dressed, part};
use crate::tokens::{self, TEXT_SM, colors, focus_ring, rem};

/// Around the tabs of a list (`p-[3px]`).
const LIST_PAD: Pixels = px(3.);
/// How high a horizontal list is (`h-8`).
const LIST_HEIGHT: Pixels = rem(2.);
/// The line under the active tab of a list with lines (`h-0.5`).
const LINE: Pixels = rem(0.125);

/// The list and the page under it, or beside it when they are vertical.
///
/// shadcn: `Tabs`.
#[derive(IntoElement)]
pub struct Tabs {
    base: Div,
    orientation: Axis,
}
part!(Tabs);

impl Tabs {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            orientation: Axis::Horizontal,
        }
    }

    /// Which way the list runs. The list is told the same ([`TabsList::orientation`]).
    pub fn orientation(mut self, orientation: Axis) -> Self {
        self.orientation = orientation;
        self
    }
}

impl RenderOnce for Tabs {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `flex gap-2 data-horizontal:flex-col`
        dressed(self.base, |base| {
            base.flex()
                .gap(rem(0.5))
                .when(self.orientation == Axis::Horizontal, |tabs| tabs.flex_col())
        })
    }
}

/// How a list shows the active tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabsVariant {
    /// On a filled ground, the active tab raised.
    #[default]
    Default,
    /// No ground, a line at the active tab.
    Line,
}

/// The tabs in a row, or in a column.
///
/// shadcn: `TabsList`.
#[derive(IntoElement)]
pub struct TabsList {
    base: TabList,
    variant: TabsVariant,
    orientation: Axis,
    tabs: SmallVec<[TabsTrigger; 4]>,
}
part!(TabsList, styled);

impl TabsList {
    /// An empty list.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: TabList::new(id),
            variant: TabsVariant::Default,
            orientation: Axis::Horizontal,
            tabs: SmallVec::new(),
        }
    }

    /// How the active tab is shown.
    pub fn variant(mut self, variant: TabsVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Which way it runs.
    pub fn orientation(mut self, orientation: Axis) -> Self {
        self.orientation = orientation;
        self
    }

    /// Adds a tab.
    pub fn child(mut self, tab: TabsTrigger) -> Self {
        self.tabs.push(tab);
        self
    }

    /// Adds tabs.
    pub fn children(mut self, tabs: impl IntoIterator<Item = TabsTrigger>) -> Self {
        self.tabs.extend(tabs);
        self
    }
}

impl RenderOnce for TabsList {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let line = self.variant == TabsVariant::Line;
        let vertical = self.orientation == Axis::Vertical;
        let count = self.tabs.len();
        let tabs = self
            .tabs
            .into_iter()
            .enumerate()
            .map(|(ix, tab)| TabsTrigger {
                variant: self.variant,
                orientation: self.orientation,
                place: Some((ix + 1, count)),
                ..tab
            });
        // `inline-flex w-fit items-center justify-center rounded-lg p-[3px] h-8 bg-muted`; with
        // lines `gap-1 rounded-none bg-transparent`
        dressed(self.base.axis(self.orientation), |list| {
            list.flex()
                .flex_none()
                .self_start()
                .items_center()
                .justify_center()
                .p(LIST_PAD)
                .text_color(colors(cx).muted_foreground)
                .map(|list| {
                    if vertical {
                        list.flex_col()
                    } else {
                        list.h(LIST_HEIGHT)
                    }
                })
                .map(|list| {
                    if line {
                        list.gap(rem(0.25))
                    } else {
                        list.rounded(tokens::rounded_lg(cx)).bg(colors(cx).muted)
                    }
                })
        })
        .children(tabs)
    }
}

/// A tab.
///
/// shadcn: `TabsTrigger`.
#[derive(IntoElement)]
pub struct TabsTrigger {
    base: Tab,
    icon_start: Option<AnyElement>,
    icon_end: Option<AnyElement>,
    children: SmallVec<[AnyElement; 1]>,
    active: bool,
    disabled: bool,
    variant: TabsVariant,
    orientation: Axis,
    place: Option<(usize, usize)>,
    hover: StyleRefinement,
}
part!(TabsTrigger, children);
impl StatefulInteractiveElement for TabsTrigger {}

impl TabsTrigger {
    /// A tab with nothing in it.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: Tab::new(id),
            icon_start: None,
            icon_end: None,
            children: SmallVec::new(),
            active: false,
            disabled: false,
            variant: TabsVariant::Default,
            orientation: Axis::Horizontal,
            place: None,
            hover: StyleRefinement::default(),
        }
    }

    /// How it looks under the pointer, over what shadcn gives it there.
    pub fn hover(mut self, style: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        // GPUI takes one hover style for an element, and this one has its own.
        self.hover = style(self.hover);
        self
    }

    /// Its page is the one shown.
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// It cannot be picked now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// An icon before its label (`data-icon="inline-start"`).
    pub fn icon_start(mut self, icon: impl IntoElement) -> Self {
        self.icon_start = Some(icon.into_any_element());
        self
    }

    /// An icon after its label (`data-icon="inline-end"`).
    pub fn icon_end(mut self, icon: impl IntoElement) -> Self {
        self.icon_end = Some(icon.into_any_element());
        self
    }

    /// The name assistive technology reads, for a tab without words.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.base = self.base.accessibility_label(label);
        self
    }

    /// What picking it does.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.base = self.base.on_click(handler);
        self
    }
}

impl RenderOnce for TabsTrigger {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx).clone();
        let dark = tokens::is_dark(cx);
        let line = self.variant == TabsVariant::Line;
        let vertical = self.orientation == Axis::Vertical;
        let (size, line_height) = TEXT_SM;
        let text = match (self.active, dark) {
            (true, _) => c.foreground,
            (false, true) => c.muted_foreground,
            (false, false) => c.foreground.opacity(0.6),
        };
        let raised = self.active && !line;
        let (start, end) = (self.icon_start.is_some(), self.icon_end.is_some());
        let corner = tokens::rounded_md(cx);
        // `relative inline-flex h-[calc(100%-1px)] flex-1 items-center justify-center gap-1.5
        // rounded-md border border-transparent px-1.5 py-0.5 text-sm font-medium`
        dressed(self.base, |tab| {
            tab.relative()
                .flex()
                .items_center()
                .gap(rem(0.375))
                .rounded(corner)
                .border_1()
                .border_color(gpui_kit::transparent_black())
                .px(rem(0.375))
                .py(rem(0.125))
                .when(start, |tab| tab.pl(rem(0.25)))
                .when(end, |tab| tab.pr(rem(0.25)))
                .text_size(size)
                .line_height(line_height)
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .text_color(text)
                .map(|tab| {
                    if vertical {
                        tab.w_full().justify_start()
                    } else {
                        tab.flex_1()
                            .justify_center()
                            .h(LIST_HEIGHT - LIST_PAD * 2. - px(1.))
                    }
                })
                .when(raised && !dark, |tab| {
                    tab.bg(c.background).shadow(tokens::shadow_sm())
                })
                .when(raised && dark, |tab| {
                    tab.border_color(c.input)
                        .bg(c.input.opacity(0.3))
                        .shadow(tokens::shadow_sm())
                })
                .when(self.disabled, |tab| tab.opacity(0.5))
        })
        .when_some(self.place, |tab, (position, size)| {
            tab.set_position(position, size)
        })
        .selected(self.active)
        .disabled(self.disabled)
        .when(!self.disabled, |tab| {
            tab.hover(move |tab| tab.text_color(c.foreground).refine_style(&self.hover))
        })
        .children(self.icon_start)
        .children(self.children)
        .children(self.icon_end)
        // `focus-visible:border-ring`; the active tab of a dark list keeps its border.
        .map(|tab| {
            focus_ring(tab, corner, cx, |style| {
                style.border_color(if raised && dark { c.input } else { c.ring })
            })
        })
        .when(line && self.active, |tab| {
            tab.child(
                div()
                    .debug_selector(|| "tab-line".into())
                    .absolute()
                    .bg(c.foreground)
                    .map(|line| {
                        if vertical {
                            line.top_0().bottom_0().right(-rem(0.25)).w(LINE)
                        } else {
                            line.left_0().right_0().bottom(px(-5.)).h(LINE)
                        }
                    }),
            )
        })
    }
}

/// The page of the active tab.
///
/// shadcn: `TabsContent`.
#[derive(IntoElement)]
pub struct TabsContent {
    base: Div,
}
part!(TabsContent);

impl TabsContent {
    /// An empty page.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for TabsContent {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_SM;
        // `flex-1 text-sm`
        dressed(self.base, |base| {
            base.flex_1().text_size(size).line_height(line)
        })
    }
}
