//! `hover-card`: a card that shows while the pointer rests on what it is about.
//!
//! ```ignore
//! HoverCard::new("author").trigger("@ada").content(|_, _| {
//!     HoverCardContent::new().child("Wrote most of this file.")
//! })
//! ```
//!
//! How long the pointer rests before it opens and after it leaves is gpui-base's: 600 ms and
//! 300 ms, as on the web.

use std::time::Duration;

use gpui_kit::base::HoverCard as BaseCard;
use gpui_kit::{
    Anchor, App, Div, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    RenderOnce, Styled as _, Window, div, px,
};

use crate::part::{From, comes_in, dressed, part};
use crate::popover::{comes_from, popover_surface};
use crate::tokens::{self, Elevation, elevation, rem};

/// Between the trigger and the card, and how far the card is moved along it (`sideOffset = 4`,
/// `alignOffset = 4`).
const OFFSET: Pixels = px(4.);

/// A trigger with its card.
///
/// shadcn: `HoverCard`.
#[derive(IntoElement)]
pub struct HoverCard {
    base: BaseCard,
    anchor: Anchor,
}

impl HoverCard {
    /// One whose card opens under the middle of its trigger.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: BaseCard::new(id),
            anchor: Anchor::TopCenter,
        }
    }

    /// Which corner or edge of the card is at the trigger (`side` and `align`).
    pub fn anchor(mut self, anchor: impl Into<Anchor>) -> Self {
        self.anchor = anchor.into();
        self
    }

    /// What it is about.
    ///
    /// shadcn: `HoverCardTrigger`.
    pub fn trigger(mut self, trigger: impl IntoElement) -> Self {
        self.base = self.base.trigger(trigger);
        self
    }

    /// How long the pointer rests before the card opens.
    pub fn open_delay(mut self, delay: Duration) -> Self {
        self.base = self.base.open_delay(delay);
        self
    }

    /// How long the card stays after the pointer has left.
    pub fn close_delay(mut self, delay: Duration) -> Self {
        self.base = self.base.close_delay(delay);
        self
    }

    /// What it shows, made while it is open.
    pub fn content(
        mut self,
        content: impl FnOnce(&mut Window, &mut App) -> HoverCardContent + 'static,
    ) -> Self {
        let anchor = self.anchor;
        self.base = self.base.content(move |_, window, cx| {
            let from = comes_from(anchor);
            let card = HoverCardContent {
                from,
                ..content(window, cx)
            };
            // The gap is the card's own, so the pointer crosses it without leaving.
            let around = div().id("hover-card");
            match from {
                From::Above => around.pt(OFFSET),
                From::Below => around.pb(OFFSET),
                From::Left => around.pl(OFFSET),
                From::Right | From::Nowhere => around.pr(OFFSET),
            }
            .child(
                match anchor {
                    Anchor::TopCenter | Anchor::BottomCenter => div().relative().left(OFFSET),
                    _ => div(),
                }
                .child(card),
            )
        });
        self
    }
}

impl RenderOnce for HoverCard {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.base.anchor(self.anchor)
    }
}

/// The surface of the card.
///
/// shadcn: `HoverCardContent`.
#[derive(IntoElement)]
pub struct HoverCardContent {
    base: Div,
    from: From,
}
part!(HoverCardContent);

impl HoverCardContent {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            from: From::Above,
        }
    }
}

impl RenderOnce for HoverCardContent {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `w-64 rounded-lg bg-popover p-2.5 text-sm text-popover-foreground shadow-md ring-1
        // ring-foreground/10 duration-100`
        let base = dressed(self.base, |base| base.relative().w(rem(16.)));
        let shadow = elevation(Elevation::Md, cx);
        let from = self.from;
        comes_in(
            popover_surface(base, cx),
            "hover-card-enter",
            move || from,
            shadow,
            tokens::ENTER,
            cx,
        )
    }
}
