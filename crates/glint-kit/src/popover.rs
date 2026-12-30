//! `popover`: a small surface that a button opens beside itself.
//!
//! ```ignore
//! Popover::new("limits")
//!     .trigger(Button::new("limits").variant(ButtonVariant::Outline).child("Limits"))
//!     .content(|_, _, _| {
//!         PopoverContent::new().child(
//!             PopoverHeader::new()
//!                 .child(PopoverTitle::new().child("Limits"))
//!                 .child(PopoverDescription::new().child("What is left this week.")),
//!         )
//!     })
//! ```
//!
//! Opening it, its place, the focus and what closes it are gpui-base's `Popover`.

use std::rc::Rc;

use gpui_kit::base::{Popover as BasePopover, PopoverState, Selectable};
use gpui_kit::{
    Anchor, AnyElement, App, Context, Div, ElementId, FocusHandle, FontWeight, IntoElement,
    ParentElement as _, Pixels, RenderOnce, Styled, Window, div, px,
};
use smallvec::SmallVec;

use crate::context::{OnSurface, provide};
use crate::part::{From, comes_in, dressed, part};
use crate::tokens::{self, Elevation, TEXT_SM, colors, elevation, rem};

/// Between the trigger and the surface (`sideOffset = 4`).
const SIDE_OFFSET: Pixels = px(4.);

/// A trigger with its surface.
///
/// shadcn: `Popover`.
#[derive(IntoElement)]
pub struct Popover {
    base: BasePopover,
    anchor: Anchor,
}

impl Popover {
    /// One whose surface opens under the middle of its trigger.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: BasePopover::new(id),
            anchor: Anchor::TopCenter,
        }
    }

    /// Which corner or edge of the surface is at the trigger (`side` and `align`): `TopRight`
    /// opens it under the trigger along its right edge, `BottomLeft` over it along its left one.
    pub fn anchor(mut self, anchor: impl Into<Anchor>) -> Self {
        self.anchor = anchor.into();
        self
    }

    /// The button that opens it.
    ///
    /// shadcn: `PopoverTrigger`.
    pub fn trigger<T: Selectable + IntoElement + 'static>(mut self, trigger: T) -> Self {
        self.base = self.base.trigger(trigger);
        self
    }

    /// Whether it is open, for a caller that keeps it.
    pub fn open(mut self, open: bool) -> Self {
        self.base = self.base.open(open);
        self
    }

    /// What has the keyboard as it opens, in place of the surface.
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.base = self.base.track_focus(focus);
        self
    }

    /// Told `true` as it opens and `false` as it closes.
    pub fn on_open_change(
        mut self,
        handler: impl Fn(&bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.base = self.base.on_open_change(handler);
        self
    }

    /// What it shows, made while it is open.
    pub fn content(
        mut self,
        content: impl FnOnce(
            &mut PopoverState,
            &mut Window,
            &mut Context<PopoverState>,
        ) -> PopoverContent
        + 'static,
    ) -> Self {
        let from = comes_from(self.anchor);
        self.base = self.base.content(move |state, window, cx| PopoverContent {
            from,
            ..content(state, window, cx)
        });
        self
    }
}

impl RenderOnce for Popover {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.base.anchor(self.anchor).offset(SIDE_OFFSET)
    }
}

/// `data-[side=bottom]:slide-in-from-top-2`, and so for the other sides.
pub(crate) fn comes_from(anchor: Anchor) -> From {
    match anchor {
        Anchor::TopLeft | Anchor::TopCenter | Anchor::TopRight => From::Above,
        Anchor::BottomLeft | Anchor::BottomCenter | Anchor::BottomRight => From::Below,
        Anchor::LeftCenter => From::Left,
        Anchor::RightCenter => From::Right,
    }
}

/// The look that `popover` and `hover-card` share, for a layer that its application places, sizes
/// and fills itself too.
///
/// shadcn: the classes of `PopoverContent` and `HoverCardContent`, but for their widths.
pub fn popover_surface<E: Styled>(base: E, cx: &App) -> E {
    let (size, line) = TEXT_SM;
    dressed(base, |base| {
        base.p(rem(0.625))
            .rounded(tokens::rounded_lg(cx))
            .bg(colors(cx).popover)
            .shadow(elevation(Elevation::Md, cx))
            .text_color(colors(cx).popover_foreground)
            .text_size(size)
            .line_height(line)
    })
}

/// The surface of a popover.
///
/// shadcn: `PopoverContent`.
#[derive(IntoElement)]
pub struct PopoverContent {
    base: Div,
    from: From,
    children: SmallVec<[AnyElement; 1]>,
}
part!(PopoverContent, children);

impl PopoverContent {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            from: From::Above,
            children: SmallVec::new(),
        }
    }
}

impl RenderOnce for PopoverContent {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `flex w-72 flex-col gap-2.5 rounded-lg bg-popover p-2.5 text-sm text-popover-foreground
        // shadow-md ring-1 ring-foreground/10 duration-100`
        let base = dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_col()
                .w(rem(18.))
                .gap(rem(0.625))
        });
        let children = self.children.into_iter();
        let base = base.children(children.map(|child| provide(Rc::new(OnSurface), child)));
        let shadow = elevation(Elevation::Md, cx);
        let from = self.from;
        comes_in(
            popover_surface(base, cx),
            "popover-enter",
            move || from,
            shadow,
            tokens::ENTER,
            cx,
        )
    }
}

/// The title and the description.
///
/// shadcn: `PopoverHeader`.
#[derive(IntoElement)]
pub struct PopoverHeader {
    base: Div,
}
part!(PopoverHeader);

impl PopoverHeader {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for PopoverHeader {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `flex flex-col gap-0.5 text-sm`
        dressed(self.base, |base| base.flex().flex_col().gap(rem(0.125)))
    }
}

/// What it is about.
///
/// shadcn: `PopoverTitle`.
#[derive(IntoElement)]
pub struct PopoverTitle {
    base: Div,
}
part!(PopoverTitle);

impl PopoverTitle {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for PopoverTitle {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `font-medium`
        dressed(self.base, |base| base.font_weight(FontWeight::MEDIUM))
    }
}

/// A sentence under the title.
///
/// shadcn: `PopoverDescription`.
#[derive(IntoElement)]
pub struct PopoverDescription {
    base: Div,
}
part!(PopoverDescription);

impl PopoverDescription {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for PopoverDescription {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `text-muted-foreground`
        dressed(self.base, |base| {
            base.text_color(colors(cx).muted_foreground)
        })
    }
}
