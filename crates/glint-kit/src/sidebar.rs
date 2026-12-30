//! `sidebar`: what a window has at its side: groups of rows, which fold to their icons or go away.
//!
//! ```ignore
//! SidebarProvider::new("window")
//!     .sidebar(
//!         Sidebar::new("main")
//!             .collapsible(SidebarCollapsible::Icon)
//!             .child(SidebarContent::new().child(SidebarGroup::new().child(rows)))
//!             .rail(SidebarRail::new()),
//!     )
//!     .child(SidebarInset::new().child(SidebarTrigger::new("toggle")))
//! ```
//!
//! In a window narrower than 48 rem it is a [`Sheet`] that lies over the page.

use std::hash::{BuildHasher as _, RandomState};
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::base::{Button as BaseButton, Placement};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, CursorStyle, Div, ElementId, FontWeight, InteractiveElement as _,
    IntoElement, KeystrokeEvent, ParentElement, Pixels, RenderOnce, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Subscription, TestSupportExt as _, Window, div, px,
    relative,
};
use smallvec::SmallVec;

use crate::button::{Button, ButtonSize};
use crate::collapsible::{Openness, opens};
use crate::context::{current, provide};
use crate::input::Input;
use crate::moving::{self, LINEAR, Moving};
use crate::part::{Act, dressed, part};
use crate::separator::Separator;
use crate::sheet::{Sheet, SheetContent, SheetHandle, SheetSide};
use crate::skeleton::Skeleton;
use crate::tokens::{self, TEXT_SM, TEXT_XS, colors, focus_ring_of, is_wide, rem};
use crate::tooltip::{Tooltip, TooltipTrigger as _};
use crate::{Icon, layer};

/// `SIDEBAR_WIDTH`
pub const SIDEBAR_WIDTH: Pixels = rem(16.);
/// `SIDEBAR_WIDTH_MOBILE`
pub const SIDEBAR_WIDTH_MOBILE: Pixels = rem(18.);
/// `SIDEBAR_WIDTH_ICON`
pub const SIDEBAR_WIDTH_ICON: Pixels = rem(3.);
/// `duration-200 ease-linear`
const FOLDS: Duration = Duration::from_millis(200);
/// `md:`, in rem: the sidebar is a part of the page from here on.
const WIDE: f32 = 48.;

/// At which side a [`Sidebar`] stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidebarSide {
    /// Before the page.
    #[default]
    Left,
    /// After it.
    Right,
}

/// How a [`Sidebar`] stands beside the page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidebarVariant {
    /// Edge to edge, with a line between them.
    #[default]
    Sidebar,
    /// A card over the ground of the page.
    Floating,
    /// The page is the card, and the sidebar the ground: [`SidebarInset`].
    Inset,
}

/// What becomes of a [`Sidebar`] that is closed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidebarCollapsible {
    /// It goes beyond the edge of the window.
    #[default]
    Offcanvas,
    /// It folds to its icons.
    Icon,
    /// It is always open.
    None,
}

/// The sidebar of a window: whether it is open, and what opens and closes it.
#[derive(Clone)]
pub struct SidebarHandle(Rc<Now>);

struct Now {
    open: bool,
    is_mobile: bool,
    mobile: SheetHandle,
    /// Of the first sidebar that is an inset.
    inset: bool,
    toggle: Act,
}

impl SidebarHandle {
    /// Whether it is open, in a window that is wide enough for it (`state`).
    pub fn is_open(&self) -> bool {
        self.0.open
    }

    /// Whether the window is so narrow that it is a sheet (`isMobile`).
    pub fn is_mobile(&self) -> bool {
        self.0.is_mobile
    }

    /// Whether it lies over the page of a narrow window (`openMobile`).
    pub fn is_open_mobile(&self) -> bool {
        self.0.mobile.is_open()
    }

    /// Opens it, or closes it (`toggleSidebar`).
    pub fn toggle(&self, window: &mut Window, cx: &mut App) {
        if self.0.is_mobile {
            layer::toggles(self.0.mobile.clone())(window, cx);
        } else {
            (self.0.toggle)(window, cx);
        }
    }
}

/// The sidebar around the element that is being drawn. There is none outside a
/// [`SidebarProvider`].
///
/// shadcn: `useSidebar`.
pub fn use_sidebar() -> Option<SidebarHandle> {
    current::<Now>().map(SidebarHandle)
}

/// What a [`Sidebar`] tells the parts in it.
#[derive(Clone, Copy)]
struct Within {
    /// How much of it is there: 1 is open.
    open: f32,
    /// It is folded to its icons, or on its way there (`group-data-[collapsible=icon]`).
    icons: bool,
}

impl Within {
    const OPEN: Self = Self {
        open: 1.,
        icons: false,
    };

    /// Around the part that is being drawn.
    fn here() -> Self {
        current::<Self>().map_or(Self::OPEN, |within| *within)
    }

    /// How far it is folded to its icons: 1 is wholly.
    fn folded(self) -> f32 {
        if self.icons { 1. - self.open } else { 0. }
    }
}

/// `from` on its way to `to`.
fn between(from: Pixels, to: Pixels, part: f32) -> Pixels {
    from + (to - from) * part
}

/// What is around a [`Sidebar`] and the page: it knows whether the sidebar is open, and ⌘B or
/// Ctrl+B opens and closes it from anywhere in the window.
///
/// shadcn: `SidebarProvider`.
#[derive(IntoElement)]
pub struct SidebarProvider {
    base: Div,
    id: ElementId,
    opens: Openness,
    shortcut: bool,
    children: SmallVec<[AnyElement; 2]>,
    inset: bool,
}
part!(SidebarProvider, children);
opens!(SidebarProvider);

impl SidebarProvider {
    /// One with an open sidebar.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div(),
            id: id.into(),
            opens: Openness {
                default_open: true,
                ..Openness::default()
            },
            shortcut: true,
            children: SmallVec::new(),
            inset: false,
        }
    }

    /// A sidebar, where it stands among the children: one at the right comes after the page.
    pub fn sidebar(mut self, sidebar: Sidebar) -> Self {
        self.inset |= sidebar.variant == SidebarVariant::Inset
            && sidebar.collapsible != SidebarCollapsible::None;
        self.children.push(sidebar.into_any_element());
        self
    }

    /// Whether ⌘B and Ctrl+B are its own. A program that has keys of its own takes them away.
    pub fn shortcut(mut self, shortcut: bool) -> Self {
        self.shortcut = shortcut;
        self
    }
}

/// What a provider remembers: how it opens a sheet, and that it hears ⌘B.
struct Provided {
    mobile: SheetHandle,
    /// What ⌘B does, as it was drawn last.
    toggles: Option<SidebarHandle>,
    _keys: Subscription,
}

impl RenderOnce for SidebarProvider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (open, toggle) = self.opens.resolve(&self.id, window, cx);
        let kept = window.use_keyed_state((self.id.clone(), "sidebar"), cx, |window, cx| {
            let of = window.window_handle();
            let this = cx.weak_entity();
            let keys = cx.intercept_keystrokes(move |event: &KeystrokeEvent, window, cx| {
                let key = &event.keystroke;
                let of_it = &key.modifiers;
                let held = (of_it.platform || of_it.control) && !of_it.shift && !of_it.alt;
                if window.window_handle() != of || key.key != "b" || !held {
                    return;
                }
                let toggles = this
                    .read_with(cx, |this: &Provided, _| this.toggles.clone())
                    .ok()
                    .flatten();
                if let Some(sidebar) = toggles {
                    sidebar.toggle(window, cx);
                    cx.stop_propagation();
                }
            });
            Provided {
                mobile: SheetHandle::new(),
                toggles: None,
                _keys: keys,
            }
        });
        let is_mobile = !is_wide(window, WIDE);
        let now = Rc::new(Now {
            open,
            is_mobile,
            mobile: kept.read(cx).mobile.clone(),
            inset: self.inset,
            toggle: Rc::new(toggle),
        });
        let heard = self.shortcut.then(|| SidebarHandle(now.clone()));
        // What the keys do from now on: nobody is told.
        #[cfg_attr(dylint_lib = "lints", allow(entity_update_in_render))]
        kept.update(cx, |kept, _| kept.toggles = heard);
        let ground = colors(cx).sidebar;
        // `flex min-h-svh w-full has-data-[variant=inset]:bg-sidebar`
        let base = dressed(self.base, |base| {
            base.relative()
                .flex()
                .size_full()
                // What is beyond the edge of the window is not seen.
                .overflow_hidden()
                .when(self.inset && !is_mobile, |base| base.bg(ground))
        })
        .id(self.id)
        .children(self.children);
        provide(now, base)
    }
}

/// The sidebar itself. Its children stand one under another: a [`SidebarHeader`], a
/// [`SidebarContent`], a [`SidebarFooter`].
///
/// Styling it styles the box it stands in; its width is what it is when it is open.
///
/// shadcn: `Sidebar`.
#[derive(IntoElement)]
pub struct Sidebar {
    base: Div,
    id: ElementId,
    side: SidebarSide,
    variant: SidebarVariant,
    collapsible: SidebarCollapsible,
    width: Pixels,
    label: SharedString,
    rail: Option<SidebarRail>,
    children: SmallVec<[AnyElement; 3]>,
}
part!(Sidebar, children);

impl Sidebar {
    /// An empty one at the left.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div(),
            id: id.into(),
            side: SidebarSide::default(),
            variant: SidebarVariant::default(),
            collapsible: SidebarCollapsible::default(),
            width: SIDEBAR_WIDTH,
            label: "Sidebar".into(),
            rail: None,
            children: SmallVec::new(),
        }
    }

    /// At which side of the page it stands.
    pub fn side(mut self, side: SidebarSide) -> Self {
        self.side = side;
        self
    }

    /// How it stands beside the page.
    pub fn variant(mut self, variant: SidebarVariant) -> Self {
        self.variant = variant;
        self
    }

    /// What becomes of it when it is closed.
    pub fn collapsible(mut self, collapsible: SidebarCollapsible) -> Self {
        self.collapsible = collapsible;
        self
    }

    /// How wide it is when it is open (`--sidebar-width`).
    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    /// The name of the sheet that it is in a narrow window: "Sidebar" otherwise.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }

    /// Its edge, which opens and closes it.
    pub fn rail(mut self, rail: SidebarRail) -> Self {
        self.rail = Some(rail);
        self
    }

    /// `<Sheet>` with its `<SheetContent className="w-(--sidebar-width) bg-sidebar p-0
    /// text-sidebar-foreground [&>button]:hidden">`
    fn sheet(self, mobile: SheetHandle, cx: &App) -> Sheet {
        let c = colors(cx);
        let content = SheetContent::new()
            .side(match self.side {
                SidebarSide::Left => SheetSide::Left,
                SidebarSide::Right => SheetSide::Right,
            })
            .show_close_button(false)
            .w(SIDEBAR_WIDTH_MOBILE)
            .p_0()
            .bg(c.sidebar)
            .text_color(c.sidebar_foreground)
            .child(provide(
                Rc::new(Within::OPEN),
                // `flex h-full w-full flex-col`
                div().flex().flex_col().size_full().children(self.children),
            ));
        Sheet::new(self.id)
            .handle(mobile)
            .accessibility_label(self.label)
            .content(content)
    }
}

impl RenderOnce for Sidebar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx).clone();
        let width = self.width;
        if self.collapsible == SidebarCollapsible::None {
            // `flex h-full w-(--sidebar-width) flex-col bg-sidebar text-sidebar-foreground`
            let base = dressed(self.base, |base| {
                base.flex()
                    .flex_none()
                    .flex_col()
                    .h_full()
                    .w(width)
                    .bg(c.sidebar)
                    .text_color(c.sidebar_foreground)
            });
            return provide(
                Rc::new(Within::OPEN),
                base.id(self.id).children(self.children),
            )
            .into_any_element();
        }
        let sidebar = use_sidebar();
        if let Some(SidebarHandle(now)) = sidebar.as_ref().filter(|sidebar| sidebar.is_mobile()) {
            return self.sheet(now.mobile.clone(), cx).into_any_element();
        }
        let open = sidebar.is_none_or(|sidebar| sidebar.is_open());

        let now = cx.background_executor().now();
        let takes = moving::takes(FOLDS, cx);
        let goal = f32::from(u8::from(open));
        let shown = window.use_keyed_state((self.id.clone(), "shown"), cx, move |_, _| {
            Moving::at(goal, now)
        });
        let shown = shown.update(cx, |shown, _| {
            shown.go_along(LINEAR, goal, takes, now);
            *shown
        });
        if shown.is_moving(now) {
            window.request_animation_frame();
        }
        let within = Within {
            open: shown.value(now),
            icons: !open && self.collapsible == SidebarCollapsible::Icon,
        };

        let right = self.side == SidebarSide::Right;
        let carded = self.variant != SidebarVariant::Sidebar;
        let floats = self.variant == SidebarVariant::Floating;
        // `w-(--sidebar-width-icon)`, and of a card `w-[calc(var(--sidebar-width-icon)+
        // (--spacing(4)))]`, with `+2px` for the box itself
        let icons = SIDEBAR_WIDTH_ICON + if carded { rem(1.) } else { px(0.) };
        let (gap, wide, beyond) = match self.collapsible {
            SidebarCollapsible::Icon => {
                let own = icons + if carded { px(2.) } else { px(0.) };
                (
                    between(icons, width, within.open),
                    between(own, width, within.open),
                    px(0.),
                )
            }
            _ => (width * within.open, width, -width * (1. - within.open)),
        };
        // One that is beyond the edge takes no keyboard and says nothing.
        let gone = self.collapsible == SidebarCollapsible::Offcanvas && within.open == 0.;
        // `flex size-full flex-col bg-sidebar group-data-[variant=floating]:rounded-lg
        // group-data-[variant=floating]:shadow-sm group-data-[variant=floating]:ring-1
        // group-data-[variant=floating]:ring-sidebar-border`
        let inner = div()
            .debug_selector(|| "sidebar-inner".into())
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(c.sidebar)
            .when(floats, |inner| {
                let mut shadow = vec![tokens::ring(1., c.sidebar_border)];
                shadow.extend(tokens::shadow_sm());
                inner.rounded(tokens::rounded_lg(cx)).shadow(shadow)
            })
            .when(!gone, |inner| inner.children(self.children));
        let rail = self.rail.map(|rail| {
            rail.at(Edge {
                right,
                open,
                beyond: !open && self.collapsible == SidebarCollapsible::Offcanvas,
            })
        });
        // `fixed inset-y-0 z-10 h-svh w-(--sidebar-width) transition-[left,right,width]`, `p-2` for
        // a card, else `border-r`, `border-l`
        let container = dressed(self.base, |base| {
            base.absolute()
                .top_0()
                .bottom_0()
                .w(wide)
                .map(|base| match right {
                    true => base.right(beyond),
                    false => base.left(beyond),
                })
                .map(|base| match (carded, right) {
                    (true, _) => base.p(rem(0.5)),
                    (false, true) => base.border_l_1(),
                    (false, false) => base.border_r_1(),
                })
                .border_color(c.border)
        })
        .debug_selector(|| "sidebar-container".into())
        .child(inner)
        .children(rail);
        // `relative w-(--sidebar-width) bg-transparent transition-[width] duration-200 ease-linear`
        let gap = div()
            .id(self.id)
            .debug_selector(|| "sidebar-gap".into())
            .relative()
            .flex_none()
            .h_full()
            .w(gap)
            .text_color(c.sidebar_foreground)
            .child(container)
            .test_support();
        provide(Rc::new(within), gap).into_any_element()
    }
}

/// A button that opens and closes the sidebar.
///
/// shadcn: `SidebarTrigger`.
#[derive(IntoElement)]
pub struct SidebarTrigger {
    base: Button,
    acts: Option<Pressed>,
}

type Pressed = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

impl Styled for SidebarTrigger {
    fn style(&mut self) -> &mut gpui_kit::StyleRefinement {
        self.base.style()
    }
}

impl SidebarTrigger {
    /// One that is called "Toggle Sidebar".
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: Button::new(id)
                .ghost()
                .size(ButtonSize::IconSm)
                .icon(IconName::PanelLeft)
                .accessibility_label("Toggle Sidebar"),
            acts: None,
        }
    }

    /// Its name in another language.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.base = self.base.accessibility_label(label);
        self
    }

    /// What pressing it does besides.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.acts = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for SidebarTrigger {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let sidebar = use_sidebar();
        let acts: Act = Rc::new(move |window, cx| {
            if let Some(sidebar) = &sidebar {
                sidebar.toggle(window, cx);
            }
        });
        layer::pressed(self.base, self.acts, acts)
    }
}

/// Where a [`SidebarRail`] is.
#[derive(Clone, Copy, Default)]
struct Edge {
    right: bool,
    open: bool,
    /// The sidebar is beyond the edge of the window.
    beyond: bool,
}

/// The edge of a [`Sidebar`]: a press on it opens and closes the sidebar.
///
/// shadcn: `SidebarRail`.
#[derive(IntoElement)]
pub struct SidebarRail {
    base: Stateful<Div>,
    label: SharedString,
    at: Edge,
}
part!(SidebarRail, styled);

impl SidebarRail {
    /// One that is called "Toggle Sidebar".
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div().id("sidebar-rail"),
            label: "Toggle Sidebar".into(),
            at: Edge::default(),
        }
    }

    /// Its name in another language. It is what it says under the pointer too.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }

    fn at(mut self, at: Edge) -> Self {
        self.at = at;
        self
    }
}

impl RenderOnce for SidebarRail {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        const RAIL: &str = "sidebar-rail";
        let c = colors(cx).clone();
        let Edge {
            right,
            open,
            beyond,
        } = self.at;
        let sidebar = use_sidebar();
        let label = self.label;
        let says = label.clone();
        // `in-data-[side=left]:cursor-w-resize in-data-[side=right]:cursor-e-resize`, and the other
        // way when it is closed
        let cursor = if right == open {
            CursorStyle::ResizeRight
        } else {
            CursorStyle::ResizeLeft
        };
        let line = c.sidebar_border;
        // `absolute inset-y-0 z-20 w-4 -right-4 -translate-x-1/2`, at the other side `left-0`;
        // beyond the edge `translate-x-0`, `-right-2` and `-left-2`. All of these are its middle on
        // the edge.
        dressed(self.base, |base| {
            base.absolute()
                .top_0()
                .bottom_0()
                .w(rem(1.))
                .cursor(cursor)
                .map(|base| match right {
                    true => base.left(-rem(0.5)),
                    false => base.right(-rem(0.5)),
                })
        })
        .group(RAIL)
        .role(gpui_kit::Role::Button)
        .aria_label(label)
        // `hover:group-data-[collapsible=offcanvas]:bg-sidebar`
        .when(beyond, |rail| rail.hover(|rail| rail.bg(c.sidebar)))
        .on_any_mouse_down(|_, window, _| window.prevent_default())
        .when_some(sidebar, |rail, sidebar| {
            rail.on_click(move |_, window, cx| sidebar.toggle(window, cx))
        })
        .tooltip(move |window, cx| {
            Tooltip::new(says.clone())
                .at_pointer(window)
                .build(window, cx)
        })
        .test_support()
        .child(
            // `after:absolute after:inset-y-0 after:start-1/2 after:w-[2px]
            // hover:after:bg-sidebar-border`, beyond the edge `after:left-full`
            div()
                .debug_selector(|| "sidebar-rail-line".into())
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(if beyond { 1. } else { 0.5 }))
                .w(px(2.))
                .group_hover(RAIL, move |after| after.bg(line)),
        )
    }
}

/// The page beside a [`Sidebar`]. Beside a [`SidebarVariant::Inset`] one it is a card.
///
/// shadcn: `SidebarInset`.
#[derive(IntoElement)]
pub struct SidebarInset {
    base: Div,
}
part!(SidebarInset);

impl SidebarInset {
    /// An empty page.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for SidebarInset {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let now = current::<Now>().filter(|now| now.inset && !now.is_mobile);
        // `relative flex w-full flex-1 flex-col bg-background`; beside an inset `m-2 ml-0 rounded-xl
        // shadow-sm`, and `ml-2` when that one is closed
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_1()
                .flex_col()
                .min_w_0()
                .bg(colors(cx).background)
                .when_some(now, |base, now| {
                    base.m(rem(0.5))
                        .when(now.open, |base| base.ml_0())
                        .rounded(tokens::rounded_xl(cx))
                        .shadow(tokens::shadow_sm())
                })
        })
    }
}

/// A field in a [`Sidebar`]: [`Input`] on the ground of the page.
///
/// shadcn: `SidebarInput`.
#[derive(IntoElement)]
pub struct SidebarInput {
    base: Input,
}

impl SidebarInput {
    /// Dresses `input`.
    pub fn new(input: Input) -> Self {
        Self { base: input }
    }
}

impl RenderOnce for SidebarInput {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `h-8 w-full bg-background shadow-none`; in dark `dark:bg-input/30` of the field wins
        dressed(self.base, |input| {
            input
                .h(rem(2.))
                .w_full()
                .when(!tokens::is_dark(cx), |input| {
                    input.bg(colors(cx).background)
                })
        })
    }
}

/// `flex flex-col gap-2 p-2`
fn end(base: Div) -> Div {
    dressed(base, |base| {
        base.flex().flex_none().flex_col().gap(rem(0.5)).p(rem(0.5))
    })
}

/// What stays at the top of a [`Sidebar`].
///
/// shadcn: `SidebarHeader`.
#[derive(IntoElement)]
pub struct SidebarHeader {
    base: Div,
}
part!(SidebarHeader);

impl SidebarHeader {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for SidebarHeader {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        end(self.base)
    }
}

/// What stays at its bottom.
///
/// shadcn: `SidebarFooter`.
#[derive(IntoElement)]
pub struct SidebarFooter {
    base: Div,
}
part!(SidebarFooter);

impl SidebarFooter {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for SidebarFooter {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        end(self.base)
    }
}

/// A line in a [`Sidebar`].
///
/// shadcn: `SidebarSeparator`.
#[derive(IntoElement)]
pub struct SidebarSeparator {
    base: Div,
}
part!(SidebarSeparator, styled);

impl SidebarSeparator {
    /// The line.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for SidebarSeparator {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `bg-sidebar-border`, as wide as it can be between its margins
        dressed(self.base, |base| base.flex_none().h(px(1.)).mx(rem(0.5)))
            .child(Separator::new().bg(colors(cx).sidebar_border))
    }
}

/// The groups of a [`Sidebar`], which scroll when there are more than fit.
///
/// shadcn: `SidebarContent`.
#[derive(IntoElement)]
pub struct SidebarContent {
    base: Stateful<Div>,
}
part!(SidebarContent);
impl StatefulInteractiveElement for SidebarContent {}

impl SidebarContent {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div().id("sidebar-content"),
        }
    }
}

impl RenderOnce for SidebarContent {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let icons = Within::here().icons;
        // `no-scrollbar flex min-h-0 flex-1 flex-col gap-0 overflow-auto
        // group-data-[collapsible=icon]:overflow-hidden`
        dressed(self.base, |base| {
            base.flex()
                .flex_1()
                .flex_col()
                .min_h_0()
                .map(|base| match icons {
                    true => base.overflow_hidden(),
                    false => base.overflow_y_scroll(),
                })
        })
    }
}

/// Rows that belong together.
///
/// shadcn: `SidebarGroup`.
#[derive(IntoElement)]
pub struct SidebarGroup {
    base: Div,
}
part!(SidebarGroup);

impl SidebarGroup {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for SidebarGroup {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `relative flex w-full min-w-0 flex-col p-2`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_none()
                .flex_col()
                .w_full()
                .min_w_0()
                .p(rem(0.5))
        })
    }
}

/// The name of a group. It goes as the sidebar folds to its icons.
///
/// shadcn: `SidebarGroupLabel`.
#[derive(IntoElement)]
pub struct SidebarGroupLabel {
    base: Div,
}
part!(SidebarGroupLabel);

impl SidebarGroupLabel {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for SidebarGroupLabel {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let folded = Within::here().folded();
        let (size, line) = TEXT_XS;
        // `flex h-8 shrink-0 items-center rounded-md px-2 text-xs font-medium
        // text-sidebar-foreground/70 transition-[margin,opacity]
        // group-data-[collapsible=icon]:-mt-8 group-data-[collapsible=icon]:opacity-0`
        dressed(self.base, |base| {
            base.flex()
                .flex_none()
                .items_center()
                .h(rem(2.))
                .mt(-rem(2.) * folded)
                .px(rem(0.5))
                .rounded(tokens::rounded_md(cx))
                .text_size(size)
                .line_height(line)
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors(cx).sidebar_foreground.opacity(0.7))
                .whitespace_nowrap()
                .when(folded > 0., |base| base.opacity(1. - folded))
        })
    }
}

/// What every button in a sidebar has: `hover:bg-sidebar-accent
/// hover:text-sidebar-accent-foreground focus-visible:ring-2 ring-sidebar-ring`.
fn pressable(button: BaseButton, disabled: bool, cx: &App) -> BaseButton {
    let c = colors(cx).clone();
    let button = button
        .disabled(disabled)
        // A press leaves the keyboard where it is.
        .on_any_mouse_down(|_, window, _| window.prevent_default())
        .when(!disabled, |button| {
            button.hover(move |button| {
                button
                    .bg(c.sidebar_accent)
                    .text_color(c.sidebar_accent_foreground)
            })
        });
    focus_ring_of(
        button,
        tokens::Outline::bare(tokens::rounded_md(cx)),
        vec![(px(2.), c.sidebar_ring)],
        cx,
        |style| style,
    )
}

/// `absolute flex aspect-square w-5 items-center justify-center rounded-md p-0
/// text-sidebar-foreground [&>svg]:size-4`
fn little(button: BaseButton, disabled: bool, cx: &App) -> BaseButton {
    dressed(pressable(button, disabled, cx), |button| {
        button
            .absolute()
            .flex()
            .items_center()
            .justify_center()
            .size(rem(1.25))
            .rounded(tokens::rounded_md(cx))
            .text_color(colors(cx).sidebar_foreground)
    })
}

/// What the small buttons of a sidebar can be told.
macro_rules! little_methods {
    ($name:ty) => {
        impl $name {
            /// Its icon.
            pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
                self.base = self.base.child(icon.into().size_unless_set(rem(1.)));
                self
            }

            /// The name assistive technology reads.
            pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
                self.base = self.base.accessibility_label(label);
                self
            }

            /// It cannot be pressed now.
            pub fn disabled(mut self, disabled: bool) -> Self {
                self.disabled = disabled;
                self
            }

            /// What pressing it does.
            pub fn on_click(
                mut self,
                handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
            ) -> Self {
                self.base = self.base.on_click(handler);
                self
            }
        }
    };
}

/// A button beside the name of a group.
///
/// shadcn: `SidebarGroupAction`.
#[derive(IntoElement)]
pub struct SidebarGroupAction {
    base: BaseButton,
    disabled: bool,
}
part!(SidebarGroupAction);
little_methods!(SidebarGroupAction);

impl SidebarGroupAction {
    /// An empty one.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: BaseButton::new(id),
            disabled: false,
        }
    }
}

impl RenderOnce for SidebarGroupAction {
    fn render(mut self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `group-data-[collapsible=icon]:hidden`
        if Within::here().icons {
            return div().into_any_element();
        }
        // `top-3.5 right-3`
        let own = std::mem::take(self.base.style());
        let mut button = little(self.base, self.disabled, cx)
            .top(rem(0.875))
            .right(rem(0.75));
        gpui_kit::Refineable::refine(button.style(), &own);
        button.into_any_element()
    }
}

/// The rows of a group, under its name.
///
/// shadcn: `SidebarGroupContent`.
#[derive(IntoElement)]
pub struct SidebarGroupContent {
    base: Div,
}
part!(SidebarGroupContent);

impl SidebarGroupContent {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for SidebarGroupContent {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_SM;
        // `w-full text-sm`
        dressed(self.base, |base| {
            base.w_full().text_size(size).line_height(line)
        })
    }
}

/// Rows one under another.
///
/// shadcn: `SidebarMenu`.
#[derive(IntoElement)]
pub struct SidebarMenu {
    base: Div,
}
part!(SidebarMenu);

impl SidebarMenu {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for SidebarMenu {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `flex w-full min-w-0 flex-col gap-0`
        dressed(self.base, |base| base.flex().flex_col().w_full().min_w_0())
    }
}

/// How a row is under the pointer: what is at its end hears it from here.
const ROW: &str = "menu-item";

/// A row, with what is at its end and the rows under it.
///
/// shadcn: `SidebarMenuItem`.
#[derive(IntoElement)]
pub struct SidebarMenuItem {
    base: Div,
    button: Option<SidebarMenuButton>,
    action: Option<SidebarMenuAction>,
    badge: Option<SidebarMenuBadge>,
    children: SmallVec<[AnyElement; 1]>,
}
part!(SidebarMenuItem, children);

impl SidebarMenuItem {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            button: None,
            action: None,
            badge: None,
            children: SmallVec::new(),
        }
    }

    /// The row itself.
    pub fn button(mut self, button: SidebarMenuButton) -> Self {
        self.button = Some(button);
        self
    }

    /// A small button at its end.
    pub fn action(mut self, action: SidebarMenuAction) -> Self {
        self.action = Some(action);
        self
    }

    /// A few words at its end.
    pub fn badge(mut self, badge: SidebarMenuBadge) -> Self {
        self.badge = Some(badge);
        self
    }
}

impl RenderOnce for SidebarMenuItem {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (size, active) = self
            .button
            .as_ref()
            .map_or((SidebarMenuButtonSize::Default, false), |button| {
                (button.size, button.active)
            });
        let has_action = self.action.is_some();
        // `group/menu-item relative`
        dressed(self.base, |base| base.relative().flex().flex_col())
            .group(ROW)
            .children(self.button.map(|mut button| {
                button.has_action = has_action;
                button
            }))
            .children(self.action.map(|mut action| {
                (action.beside, action.lit) = (size, active);
                action
            }))
            .children(self.badge.map(|mut badge| {
                (badge.beside, badge.lit) = (size, active);
                badge
            }))
            .children(self.children)
    }
}

/// How a [`SidebarMenuButton`] looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidebarMenuButtonVariant {
    /// Words on the ground of the sidebar.
    #[default]
    Default,
    /// With a line around it.
    Outline,
}

/// How high a [`SidebarMenuButton`] is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidebarMenuButtonSize {
    /// 28 px.
    #[default]
    Default,
    /// 24.5 px, in small words.
    Sm,
    /// 42 px, for two lines.
    Lg,
}

impl SidebarMenuButtonSize {
    fn height(self) -> Pixels {
        match self {
            Self::Default => rem(2.),
            Self::Sm => rem(1.75),
            Self::Lg => rem(3.),
        }
    }

    /// Where a small thing at its end starts: `top-1.5`, `top-1`, `top-2.5`.
    fn beside(self) -> Pixels {
        match self {
            Self::Default => rem(0.375),
            Self::Sm => rem(0.25),
            Self::Lg => rem(0.625),
        }
    }
}

/// The row itself: an icon and words to press.
///
/// shadcn: `SidebarMenuButton`.
#[derive(IntoElement)]
pub struct SidebarMenuButton {
    base: BaseButton,
    variant: SidebarMenuButtonVariant,
    size: SidebarMenuButtonSize,
    active: bool,
    disabled: bool,
    has_action: bool,
    tooltip: Option<SharedString>,
    children: SmallVec<[AnyElement; 2]>,
}
part!(SidebarMenuButton, children);

impl SidebarMenuButton {
    /// An empty one.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: BaseButton::new(id),
            variant: SidebarMenuButtonVariant::default(),
            size: SidebarMenuButtonSize::default(),
            active: false,
            disabled: false,
            has_action: false,
            tooltip: None,
            children: SmallVec::new(),
        }
    }

    /// How it looks.
    pub fn variant(mut self, variant: SidebarMenuButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    /// How high it is.
    pub fn size(mut self, size: SidebarMenuButtonSize) -> Self {
        self.size = size;
        self
    }

    /// It is where the person is (`isActive`).
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// It cannot be pressed now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// What it says beside itself under the pointer while only its icon is there.
    pub fn tooltip(mut self, words: impl Into<SharedString>) -> Self {
        self.tooltip = Some(words.into());
        self
    }

    /// Its icon.
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        let icon = icon.into().size_unless_set(rem(1.));
        self.children.push(icon.into_any_element());
        self
    }

    /// Its words, which are cut where they do not fit. Assistive technology reads them too.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        let label = label.into();
        let words = div().min_w_0().truncate().child(label.clone());
        self.children.push(words.into_any_element());
        self.base = self.base.accessibility_label(label);
        self
    }

    /// What pressing it does.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.base = self.base.on_click(handler);
        self
    }
}

impl RenderOnce for SidebarMenuButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx).clone();
        let within = Within::here();
        let folded = within.folded();
        let (size, line) = match self.size {
            SidebarMenuButtonSize::Sm => TEXT_XS,
            _ => TEXT_SM,
        };
        let outline = self.variant == SidebarMenuButtonVariant::Outline;
        // `p-2 group-has-data-[sidebar=menu-action]/menu-item:pr-8
        // group-data-[collapsible=icon]:p-2!`, and of a high one `p-0!`
        let end = if self.has_action { rem(2.) } else { rem(0.5) };
        let last = match self.size {
            SidebarMenuButtonSize::Lg => px(0.),
            _ => rem(0.5),
        };
        let before = between(rem(0.5), last, folded);
        let after = between(end, last, folded);
        let height = between(self.size.height(), rem(2.), folded);
        let tooltip = self
            .tooltip
            // Only where its words are not: `hidden={state !== "collapsed" || isMobile}`
            .filter(|_| use_sidebar().is_some_and(|it| !it.is_open() && !it.is_mobile()));
        // `flex w-full items-center gap-2 overflow-hidden rounded-md text-left
        // transition-[width,height,padding] group-data-[collapsible=icon]:size-8!`
        dressed(pressable(self.base, self.disabled, cx), |button| {
            button
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_start()
                .w_full()
                .when(folded == 1., |button| button.w(rem(2.)))
                .h(height)
                .pl(before)
                .pr(after)
                .rounded(tokens::rounded_md(cx))
                .text_size(size)
                .line_height(line)
                .text_color(c.sidebar_foreground)
                .whitespace_nowrap()
                // `bg-background shadow-[0_0_0_1px_var(--sidebar-border)]
                // hover:shadow-[0_0_0_1px_var(--sidebar-accent)]`
                .when(outline, |button| {
                    button
                        .bg(c.background)
                        .shadow(vec![tokens::ring(1., c.sidebar_border)])
                        .when(!self.disabled, |button| {
                            button.hover(move |button| {
                                button
                                    .bg(c.sidebar_accent)
                                    .text_color(c.sidebar_accent_foreground)
                                    .shadow(vec![tokens::ring(1., c.sidebar_accent)])
                            })
                        })
                })
                // `data-active:bg-sidebar-accent data-active:font-medium
                // data-active:text-sidebar-accent-foreground`
                .when(self.active, |button| {
                    button
                        .bg(c.sidebar_accent)
                        .text_color(c.sidebar_accent_foreground)
                        .font_weight(FontWeight::MEDIUM)
                })
                .when(self.disabled, |button| button.opacity(0.5))
        })
        // What does not fit ends at the button's edge. The ring of the keyboard is around it, so it
        // is not the button itself that cuts.
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .items_center()
                .gap(rem(0.5))
                .ml(-before)
                .pl(before)
                .mr(-after)
                .pr(after)
                .overflow_hidden()
                .children(self.children),
        )
        .selected(self.active)
        .when_some(tooltip, |button, words| {
            button.tip(move |_, _| Tooltip::new(words.clone()).side(Placement::Right))
        })
    }
}

/// A small button at the end of a row.
///
/// shadcn: `SidebarMenuAction`.
#[derive(IntoElement)]
pub struct SidebarMenuAction {
    base: BaseButton,
    disabled: bool,
    show_on_hover: bool,
    open: bool,
    beside: SidebarMenuButtonSize,
    /// The row is active.
    lit: bool,
}
part!(SidebarMenuAction);
little_methods!(SidebarMenuAction);

impl SidebarMenuAction {
    /// An empty one.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: BaseButton::new(id),
            disabled: false,
            show_on_hover: false,
            open: false,
            beside: SidebarMenuButtonSize::default(),
            lit: false,
        }
    }

    /// Whether it is there only while the pointer or the keyboard is on the row.
    pub fn show_on_hover(mut self, show_on_hover: bool) -> Self {
        self.show_on_hover = show_on_hover;
        self
    }

    /// The menu it opens is open (`aria-expanded`): it stays.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }
}

impl RenderOnce for SidebarMenuAction {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // `group-data-[collapsible=icon]:hidden`
        if Within::here().icons {
            return div().into_any_element();
        }
        let lit = colors(cx).sidebar_accent_foreground;
        // `md:opacity-0`: a narrow window has no pointer to wait for.
        let waits = self.show_on_hover && !self.open && is_wide(window, WIDE);
        // `right-1`, and `top-1.5` beside a row of the usual height
        let own = std::mem::take(self.base.style());
        let mut button = little(self.base, self.disabled, cx)
            .top(self.beside.beside())
            .right(rem(0.25))
            // `peer-data-active/menu-button:text-sidebar-accent-foreground`
            .when(self.lit && self.show_on_hover, |button| {
                button.text_color(lit)
            })
            .when(waits, |button| {
                button
                    .opacity(0.)
                    .focus_visible(|button| button.opacity(1.))
            })
            // `peer-hover/menu-button:text-sidebar-accent-foreground
            // group-hover/menu-item:opacity-100`
            .group_hover(ROW, move |button| button.text_color(lit).opacity(1.));
        gpui_kit::Refineable::refine(button.style(), &own);
        button.into_any_element()
    }
}

/// A few words at the end of a row: how many there are.
///
/// shadcn: `SidebarMenuBadge`.
#[derive(IntoElement)]
pub struct SidebarMenuBadge {
    base: Div,
    beside: SidebarMenuButtonSize,
    lit: bool,
}
part!(SidebarMenuBadge);

impl SidebarMenuBadge {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            beside: SidebarMenuButtonSize::default(),
            lit: false,
        }
    }
}

impl RenderOnce for SidebarMenuBadge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `group-data-[collapsible=icon]:hidden`
        if Within::here().icons {
            return div().into_any_element();
        }
        let c = colors(cx).clone();
        let (size, line) = TEXT_XS;
        let lit = c.sidebar_accent_foreground;
        // `pointer-events-none absolute right-1 flex h-5 min-w-5 items-center justify-center
        // rounded-md px-1 text-xs font-medium text-sidebar-foreground
        // peer-data-active/menu-button:text-sidebar-accent-foreground`
        dressed(self.base, |base| {
            base.absolute()
                .top(self.beside.beside())
                .right(rem(0.25))
                .flex()
                .items_center()
                .justify_center()
                .h(rem(1.25))
                .min_w(rem(1.25))
                .px(rem(0.25))
                .rounded(tokens::rounded_md(cx))
                .text_size(size)
                .line_height(line)
                .font_weight(FontWeight::MEDIUM)
                .text_color(if self.lit { lit } else { c.sidebar_foreground })
        })
        .group_hover(ROW, move |badge| badge.text_color(lit))
        .into_any_element()
    }
}

/// Where a row will be, while it is not known what it says.
///
/// shadcn: `SidebarMenuSkeleton`.
#[derive(IntoElement)]
pub struct SidebarMenuSkeleton {
    base: Div,
    id: ElementId,
    show_icon: bool,
    width: Option<f32>,
}
part!(SidebarMenuSkeleton, styled);

impl SidebarMenuSkeleton {
    /// A line that is half to nine tenths of the row.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div(),
            id: id.into(),
            show_icon: false,
            width: None,
        }
    }

    /// Whether there is a square before the line.
    pub fn show_icon(mut self, show: bool) -> Self {
        self.show_icon = show;
        self
    }

    /// How much of the row the line takes at most (`--skeleton-width`): 1 is all of it.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }
}

impl RenderOnce for SidebarMenuSkeleton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // `Math.floor(Math.random() * 40) + 50`
        let own = window.use_keyed_state((self.id, "width"), cx, |_, _| {
            let any = RandomState::new().hash_one(0_u8) % 40;
            u8::try_from(any).unwrap_or(0) + 50
        });
        let width = self.width.unwrap_or(f32::from(*own.read(cx)) / 100.);
        // `flex h-8 items-center gap-2 rounded-md px-2`
        dressed(self.base, |base| {
            base.flex()
                .flex_none()
                .items_center()
                .gap(rem(0.5))
                .h(rem(2.))
                .px(rem(0.5))
                .rounded(tokens::rounded_md(cx))
        })
        // `size-4 rounded-md`
        .when(self.show_icon, |row| {
            row.child(
                Skeleton::new()
                    .debug_selector(|| "sidebar-skeleton-icon".into())
                    .flex_none()
                    .size(rem(1.)),
            )
        })
        // `h-4 max-w-(--skeleton-width) flex-1`
        .child(
            Skeleton::new()
                .debug_selector(|| "sidebar-skeleton-text".into())
                .flex_1()
                .h(rem(1.))
                .max_w(relative(width)),
        )
    }
}

/// Rows under a row. They go as the sidebar folds to its icons.
///
/// shadcn: `SidebarMenuSub`.
#[derive(IntoElement)]
pub struct SidebarMenuSub {
    base: Div,
}
part!(SidebarMenuSub);

impl SidebarMenuSub {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for SidebarMenuSub {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `group-data-[collapsible=icon]:hidden`
        if Within::here().icons {
            return div().into_any_element();
        }
        // `mx-3.5 flex min-w-0 translate-x-px flex-col gap-1 border-l border-sidebar-border px-2.5
        // py-0.5`
        dressed(self.base, |base| {
            base.relative()
                .left(px(1.))
                .flex()
                .flex_col()
                .min_w_0()
                .mx(rem(0.875))
                .gap(rem(0.25))
                .border_l_1()
                .border_color(colors(cx).sidebar_border)
                .px(rem(0.625))
                .py(rem(0.125))
        })
        .into_any_element()
    }
}

/// A row under a row.
///
/// shadcn: `SidebarMenuSubItem`.
#[derive(IntoElement)]
pub struct SidebarMenuSubItem {
    base: Div,
}
part!(SidebarMenuSubItem);

impl SidebarMenuSubItem {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for SidebarMenuSubItem {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `group/menu-sub-item relative`
        dressed(self.base, |base| base.relative().flex().flex_col())
    }
}

/// How large the words of a [`SidebarMenuSubButton`] are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidebarMenuSubButtonSize {
    /// Small.
    Sm,
    /// As those of the rows over it.
    #[default]
    Md,
}

/// What to press in a row under a row.
///
/// shadcn: `SidebarMenuSubButton`.
#[derive(IntoElement)]
pub struct SidebarMenuSubButton {
    base: BaseButton,
    size: SidebarMenuSubButtonSize,
    active: bool,
    disabled: bool,
    icon: Option<Icon>,
    label: Option<SharedString>,
    children: SmallVec<[AnyElement; 1]>,
}
part!(SidebarMenuSubButton, children);

impl SidebarMenuSubButton {
    /// An empty one.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: BaseButton::new(id),
            size: SidebarMenuSubButtonSize::default(),
            active: false,
            disabled: false,
            icon: None,
            label: None,
            children: SmallVec::new(),
        }
    }

    /// How large its words are.
    pub fn size(mut self, size: SidebarMenuSubButtonSize) -> Self {
        self.size = size;
        self
    }

    /// It is where the person is (`isActive`).
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// It cannot be pressed now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Its icon.
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Its words, which are cut where they do not fit. Assistive technology reads them too.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// What pressing it does.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.base = self.base.on_click(handler);
        self
    }
}

impl RenderOnce for SidebarMenuSubButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx).clone();
        // `data-[size=md]:text-sm data-[size=sm]:text-xs`
        let (size, line) = match self.size {
            SidebarMenuSubButtonSize::Sm => TEXT_XS,
            SidebarMenuSubButtonSize::Md => TEXT_SM,
        };
        // `flex h-7 min-w-0 -translate-x-px items-center gap-2 overflow-hidden rounded-md px-2
        // text-sidebar-foreground`
        dressed(pressable(self.base, self.disabled, cx), |button| {
            button
                .relative()
                .left(px(-1.))
                .flex()
                .flex_none()
                .items_center()
                .justify_start()
                .gap(rem(0.5))
                .h(rem(1.75))
                .min_w_0()
                .px(rem(0.5))
                .rounded(tokens::rounded_md(cx))
                .text_size(size)
                .line_height(line)
                .text_color(c.sidebar_foreground)
                .whitespace_nowrap()
                // `data-active:bg-sidebar-accent data-active:text-sidebar-accent-foreground`
                .when(self.active, |button| {
                    button
                        .bg(c.sidebar_accent)
                        .text_color(c.sidebar_accent_foreground)
                })
                .when(self.disabled, |button| button.opacity(0.5))
        })
        .selected(self.active)
        // `[&>svg]:size-4 [&>svg]:text-sidebar-accent-foreground`
        .children(self.icon.map(|icon| {
            icon.size_unless_set(rem(1.))
                .color(c.sidebar_accent_foreground)
        }))
        .when_some(self.label, |button, label| {
            button
                .child(div().min_w_0().truncate().child(label.clone()))
                .accessibility_label(label)
        })
        .children(self.children)
    }
}
