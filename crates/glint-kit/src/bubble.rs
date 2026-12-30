//! `bubble`: the words of a message, on a ground of their own.
//!
//! ```ignore
//! Bubble::new()
//!     .variant(BubbleVariant::Muted)
//!     .content(BubbleContent::new().child("On it."))
//!     .reactions(BubbleReactions::new().child("👍"))
//! ```

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ClickEvent, Div, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, Styled as _, Window, div, px, relative, transparent_black,
};

use crate::button::Button;
use crate::part::{Press, dressed, own_corner, part};
use crate::tokens::{self, Outline, TEXT_SM, colors, rem};

/// Bubbles under one another.
///
/// shadcn: `BubbleGroup`.
#[derive(IntoElement)]
pub struct BubbleGroup {
    base: Div,
}
part!(BubbleGroup);

impl BubbleGroup {
    /// Without bubbles.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for BubbleGroup {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `flex min-w-0 flex-col gap-2`
        dressed(self.base, |base| {
            base.flex().flex_col().min_w_0().gap(rem(0.5))
        })
    }
}

/// What a bubble looks like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BubbleVariant {
    /// Filled with the accent.
    #[default]
    Default,
    /// Filled with gray.
    Secondary,
    /// Filled with a quieter gray.
    Muted,
    /// Filled with a trace of the accent.
    Tinted,
    /// A border.
    Outline,
    /// The words alone.
    Ghost,
    /// Red: what went wrong.
    Destructive,
}

/// A variant's colors.
#[derive(Clone, Copy)]
struct Look {
    fill: Hsla,
    /// Under the pointer, for one that can be pressed.
    hover: Hsla,
    border: Hsla,
    text: Option<Hsla>,
}

impl BubbleVariant {
    fn look(self, cx: &App) -> Look {
        let c = colors(cx);
        let dark = tokens::is_dark(cx);
        let none = transparent_black();
        let (fill, hover, text) = match self {
            // `bg-primary text-primary-foreground hover:bg-primary/80`
            Self::Default => (
                c.primary,
                c.primary.opacity(0.8),
                Some(c.primary_foreground),
            ),
            // `bg-secondary text-secondary-foreground
            // hover:bg-[color-mix(in_oklch,var(--secondary),var(--foreground)_5%)]`
            Self::Secondary => (
                c.secondary,
                tokens::mixed(c.secondary, c.foreground, 0.05),
                Some(c.secondary_foreground),
            ),
            // `bg-muted hover:bg-[color-mix(in_oklch,var(--muted),var(--foreground)_5%)]`
            Self::Muted => (c.muted, tokens::mixed(c.muted, c.foreground, 0.05), None),
            // `bg-[oklch(from_var(--primary)_0.93_calc(c*0.4)_h)] text-foreground
            // dark:bg-[oklch(from_var(--primary)_0.3_calc(c*0.4)_h)]`, and under the pointer
            // `0.88_calc(c*0.5)`, `0.35_calc(c*0.5)`
            Self::Tinted => {
                let of = |light, part| {
                    tokens::from_oklch(c.primary, |[_, chroma, alpha]| {
                        [light, chroma * part, alpha]
                    })
                };
                let (fill, hover) = if dark {
                    (of(0.3, 0.4), of(0.35, 0.5))
                } else {
                    (of(0.93, 0.4), of(0.88, 0.5))
                };
                (fill, hover, Some(c.foreground))
            }
            // `border-border bg-background hover:bg-muted dark:hover:bg-input/30`
            Self::Outline => (
                c.background,
                if dark { c.input.opacity(0.3) } else { c.muted },
                None,
            ),
            // `bg-transparent hover:bg-muted dark:hover:bg-muted/50`
            Self::Ghost => (
                none,
                if dark { c.muted.opacity(0.5) } else { c.muted },
                None,
            ),
            // `bg-destructive/10 text-destructive hover:bg-destructive/20
            // dark:bg-destructive/20 dark:hover:bg-destructive/30`
            Self::Destructive => {
                let at = if dark { 0.2 } else { 0.1 };
                (
                    c.destructive.opacity(at),
                    c.destructive.opacity(at + 0.1),
                    Some(c.destructive),
                )
            }
        };
        Look {
            fill,
            hover,
            border: if self == Self::Outline {
                c.border
            } else {
                none
            },
            text,
        }
    }
}

/// On which side something stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BubbleAlign {
    /// At the start.
    #[default]
    Start,
    /// At the end.
    End,
}

/// Words on a ground of their own, as wide as they need, up to four fifths of the room.
///
/// shadcn: `Bubble`.
#[derive(IntoElement)]
pub struct Bubble {
    base: Div,
    pub(crate) variant: BubbleVariant,
    align: BubbleAlign,
    content: Option<BubbleContent>,
    reactions: Option<BubbleReactions>,
}
part!(Bubble, styled);

impl Bubble {
    /// An empty bubble.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            variant: BubbleVariant::Default,
            align: BubbleAlign::Start,
            content: None,
            reactions: None,
        }
    }

    /// What it looks like.
    pub fn variant(mut self, variant: BubbleVariant) -> Self {
        self.variant = variant;
        self
    }

    /// On which side it stands.
    pub fn align(mut self, align: BubbleAlign) -> Self {
        self.align = align;
        self
    }

    /// What is in it.
    pub fn content(mut self, content: BubbleContent) -> Self {
        self.content = Some(content);
        self
    }

    /// What people think of it, at its edge.
    pub fn reactions(mut self, reactions: BubbleReactions) -> Self {
        self.reactions = Some(reactions);
        self
    }
}

impl RenderOnce for Bubble {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (variant, align) = (self.variant, self.align);
        // `relative flex w-fit max-w-[80%] min-w-0 flex-col gap-1 data-[align=end]:self-end
        // data-[variant=ghost]:max-w-full`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(rem(0.25))
                .max_w(relative(if variant == BubbleVariant::Ghost {
                    1.
                } else {
                    0.8
                }))
                .map(|base| match align {
                    BubbleAlign::Start => base.self_start(),
                    BubbleAlign::End => base.self_end(),
                })
        })
        .children(self.content.map(|content| BubbleContent {
            variant,
            align,
            ..content
        }))
        .children(self.reactions)
    }
}

/// The words of a bubble, and its ground.
///
/// shadcn: `BubbleContent`.
#[derive(IntoElement)]
pub struct BubbleContent {
    base: Div,
    variant: BubbleVariant,
    align: BubbleAlign,
    press: Option<Press>,
}
part!(BubbleContent);

impl BubbleContent {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            variant: BubbleVariant::Default,
            align: BubbleAlign::Start,
            press: None,
        }
    }

    /// `render={<button />}`: pressing it does something.
    pub fn on_click(
        mut self,
        id: impl Into<ElementId>,
        act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.press = Some(Press::new(id, act));
        self
    }
}

impl RenderOnce for BubbleContent {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = self.variant.look(cx);
        let bare = self.variant == BubbleVariant::Ghost;
        // `rounded-xl`, `rounded-none`
        let corner = if bare { px(0.) } else { tokens::rounded_xl(cx) };
        let corner = own_corner(&mut self.base, corner, window);
        let pressed = self.press.is_some();
        // `w-fit max-w-full min-w-0 overflow-hidden rounded-xl border border-transparent px-3 py-2
        // text-sm leading-relaxed wrap-break-word group-data-[align=end]/bubble:self-end`
        let content = dressed(self.base, |base| {
            base.relative()
                .max_w_full()
                .min_w_0()
                .rounded(corner)
                .border_1()
                .border_color(look.border)
                .bg(look.fill)
                // `p-0`
                .when(!bare, |base| base.px(rem(0.75)).py(rem(0.5)))
                .text_size(TEXT_SM.0)
                .line_height(TEXT_SM.0 * 1.625)
                .when_some(look.text, |base, color| base.text_color(color))
                .map(|base| match self.align {
                    BubbleAlign::Start => base.self_start(),
                    BubbleAlign::End => base.self_end(),
                })
                // A ring is around it, and would be cut off.
                .when(!pressed, |base| base.overflow_hidden())
        });
        let Some(press) = self.press else {
            return content.into_any_element();
        };
        let ring = colors(cx).ring;
        // `focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50`
        let content = content.border_color(transparent_black());
        let lines = tokens::focus_lines(
            corner,
            vec![(px(3.), ring.opacity(0.5))],
            Some((look.border, ring)),
            cx,
        );
        tokens::focus_mark(press.on(content), cx, |style| style)
            .hover(move |content| content.bg(look.hover))
            .child(lines)
            .into_any_element()
    }
}

/// Over which edge of a bubble its reactions stand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BubbleReactionsSide {
    /// The upper one.
    Top,
    /// The lower one.
    #[default]
    Bottom,
}

/// What people think of a message, over the edge of its bubble.
///
/// shadcn: `BubbleReactions`.
#[derive(IntoElement)]
pub struct BubbleReactions {
    base: Div,
    side: BubbleReactionsSide,
    align: BubbleAlign,
    buttons: bool,
}
part!(BubbleReactions);

impl BubbleReactions {
    /// `text-sm` in `py-0.5`: how high they are, which how far they stand out goes by.
    const HEIGHT: gpui_kit::Pixels = rem(1.5);

    /// Nobody thinks anything.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            side: BubbleReactionsSide::Bottom,
            align: BubbleAlign::End,
            buttons: false,
        }
    }

    /// Over which edge they stand.
    pub fn side(mut self, side: BubbleReactionsSide) -> Self {
        self.side = side;
        self
    }

    /// At which end of it.
    pub fn align(mut self, align: BubbleAlign) -> Self {
        self.align = align;
        self
    }

    /// One that can be pressed, of the size `xs`.
    pub fn button(mut self, button: Button) -> Self {
        self.buttons = true;
        self.base = self.base.child(button);
        self
    }
}

impl RenderOnce for BubbleReactions {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        let (fill, ring) = (c.muted, c.card);
        let corner = Self::HEIGHT / 2.;
        // `top-0 -translate-y-3/4`, `bottom-0 translate-y-3/4`
        let out = -Self::HEIGHT * 0.75;
        // `absolute z-10 flex w-fit shrink-0 items-center justify-center gap-1 rounded-full bg-muted
        // px-1.5 py-0.5 text-sm ring-3 ring-card has-[button]:p-0`
        dressed(self.base, |base| {
            base.absolute()
                .flex()
                .flex_none()
                .h(Self::HEIGHT)
                .items_center()
                .justify_center()
                .gap(rem(0.25))
                .rounded(corner)
                .bg(fill)
                .when(!self.buttons, |base| base.px(rem(0.375)))
                .text_size(TEXT_SM.0)
                .line_height(TEXT_SM.1)
                .map(|base| match self.side {
                    BubbleReactionsSide::Top => base.top(out),
                    BubbleReactionsSide::Bottom => base.bottom(out),
                })
                // `left-3`, `right-3`
                .map(|base| match self.align {
                    BubbleAlign::Start => base.left(rem(0.75)),
                    BubbleAlign::End => base.right(rem(0.75)),
                })
        })
        .child(tokens::ring_line(px(3.), ring, Outline::bare(corner)))
    }
}
