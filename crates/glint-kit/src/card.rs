//! `card`.
//!
//! ```ignore
//! Card::new()
//!     .header(CardHeader::new().title(CardTitle::new().child("Server")))
//!     .child(CardContent::new().child(fields))
//!     .footer(CardFooter::new().child(save))
//! ```

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Div, FontWeight, IntoElement, ParentElement as _, Pixels, RenderOnce,
    Styled as _, Window, div,
};
use smallvec::SmallVec;

use crate::context::{OnSurface, provide};
use crate::part::{dressed, part};
use crate::tokens::{self, Elevation, TEXT_BASE, TEXT_SM, colors, rem};

/// How much room a card gives what is in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CardSize {
    /// 14 px.
    #[default]
    Default,
    /// 10.5 px.
    Sm,
}

impl CardSize {
    /// `[--card-spacing:--spacing(4)]`, `[--card-spacing:--spacing(3)]`
    fn spacing(self) -> Pixels {
        match self {
            Self::Default => rem(1.),
            Self::Sm => rem(0.75),
        }
    }
}

/// Things that belong together, on a surface of their own.
///
/// shadcn: `Card`.
#[derive(IntoElement)]
pub struct Card {
    base: Div,
    size: CardSize,
    header: Option<CardHeader>,
    contents: SmallVec<[CardContent; 1]>,
    footer: Option<CardFooter>,
}
part!(Card, styled);

impl Card {
    /// An empty card.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            size: CardSize::Default,
            header: None,
            contents: SmallVec::new(),
            footer: None,
        }
    }

    /// How much room it gives.
    pub fn size(mut self, size: CardSize) -> Self {
        self.size = size;
        self
    }

    /// `sm`.
    pub fn small(self) -> Self {
        self.size(CardSize::Sm)
    }

    /// Its title and what goes with it.
    pub fn header(mut self, header: CardHeader) -> Self {
        self.header = Some(header);
        self
    }

    /// What it holds, under what it holds already.
    pub fn child(mut self, content: CardContent) -> Self {
        self.contents.push(content);
        self
    }

    /// What is to be done with it.
    pub fn footer(mut self, footer: CardFooter) -> Self {
        self.footer = Some(footer);
        self
    }
}

impl RenderOnce for Card {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        let (fill, text) = (c.card, c.card_foreground);
        let corner = tokens::rounded_xl(cx);
        let ring = tokens::elevation(Elevation::Ring, cx);
        let spacing = self.size.spacing();
        let (size, line) = TEXT_SM;
        let of = self.size;
        // `flex flex-col gap-(--card-spacing) overflow-hidden rounded-xl bg-card
        // py-(--card-spacing) text-sm text-card-foreground ring-1 ring-foreground/10
        // has-data-[slot=card-footer]:pb-0`
        dressed(self.base, |base| {
            base.flex()
                .flex_col()
                .gap(spacing)
                .rounded(corner)
                .bg(fill)
                .py(spacing)
                .when(self.footer.is_some(), |base| base.pb_0())
                .shadow(ring)
                .text_size(size)
                .line_height(line)
                .text_color(text)
        })
        .children(self.header.map(|header| CardHeader { size: of, ..header }))
        .children(self.contents.into_iter().map(|content| CardContent {
            size: of,
            ..content
        }))
        .children(self.footer.map(|footer| CardFooter { size: of, ..footer }))
    }
}

/// The top of a card.
///
/// shadcn: `CardHeader`.
#[derive(IntoElement)]
pub struct CardHeader {
    base: Div,
    size: CardSize,
    title: Option<CardTitle>,
    description: Option<CardDescription>,
    action: Option<CardAction>,
}
part!(CardHeader, styled);

impl CardHeader {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            size: CardSize::Default,
            title: None,
            description: None,
            action: None,
        }
    }

    /// What the card is about.
    pub fn title(mut self, title: CardTitle) -> Self {
        self.title = Some(title);
        self
    }

    /// A line or two about it.
    pub fn description(mut self, description: CardDescription) -> Self {
        self.description = Some(description);
        self
    }

    /// A button beside them.
    pub fn action(mut self, action: CardAction) -> Self {
        self.action = Some(action);
        self
    }
}

impl RenderOnce for CardHeader {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let size = self.size;
        // `grid auto-rows-min items-start gap-1 px-(--card-spacing)
        // has-data-[slot=card-action]:grid-cols-[1fr_auto]`
        dressed(self.base, |base| {
            base.flex().items_start().gap(rem(0.25)).px(size.spacing())
        })
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(rem(0.25))
                .children(self.title.map(|title| CardTitle { size, ..title }))
                .children(self.description),
        )
        .children(self.action)
    }
}

/// What a card is about.
///
/// shadcn: `CardTitle`.
#[derive(IntoElement)]
pub struct CardTitle {
    base: Div,
    size: CardSize,
}
part!(CardTitle);

impl CardTitle {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            size: CardSize::Default,
        }
    }
}

impl RenderOnce for CardTitle {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `text-base leading-snug font-medium group-data-[size=sm]/card:text-sm`
        let size = match self.size {
            CardSize::Default => TEXT_BASE.0,
            CardSize::Sm => TEXT_SM.0,
        };
        dressed(self.base, |base| {
            base.text_size(size)
                .line_height(size * 1.375)
                .font_weight(FontWeight::MEDIUM)
        })
    }
}

/// A line or two about a card.
///
/// shadcn: `CardDescription`.
#[derive(IntoElement)]
pub struct CardDescription {
    base: Div,
}
part!(CardDescription);

impl CardDescription {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for CardDescription {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_SM;
        let color = colors(cx).muted_foreground;
        // `text-sm text-muted-foreground`
        dressed(self.base, |base| {
            base.text_size(size).line_height(line).text_color(color)
        })
    }
}

/// The place of a button in the corner of a card.
///
/// shadcn: `CardAction`.
#[derive(IntoElement)]
pub struct CardAction {
    base: Div,
}
part!(CardAction);

impl CardAction {
    /// Without a button.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for CardAction {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `col-start-2 row-span-2 row-start-1 self-start justify-self-end`
        dressed(self.base, |base| base.flex_none())
    }
}

/// What a card holds.
///
/// shadcn: `CardContent`.
#[derive(IntoElement)]
pub struct CardContent {
    base: Div,
    children: SmallVec<[AnyElement; 1]>,
    size: CardSize,
}
part!(CardContent, children);

impl CardContent {
    /// Nothing.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            children: SmallVec::new(),
            size: CardSize::Default,
        }
    }
}

impl RenderOnce for CardContent {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `px-(--card-spacing)`
        let children = self.children.into_iter();
        dressed(self.base, |base| base.px(self.size.spacing()))
            .children(children.map(|child| provide(Rc::new(OnSurface), child)))
    }
}

/// The bottom of a card: what is to be done with it.
///
/// shadcn: `CardFooter`.
#[derive(IntoElement)]
pub struct CardFooter {
    base: Div,
    children: SmallVec<[AnyElement; 1]>,
    size: CardSize,
}
part!(CardFooter, children);

impl CardFooter {
    /// Nothing.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            children: SmallVec::new(),
            size: CardSize::Default,
        }
    }
}

impl RenderOnce for CardFooter {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        let (border, fill) = (c.border, c.muted.opacity(0.5));
        let corner = tokens::rounded_xl(cx);
        // `flex items-center rounded-b-xl border-t bg-muted/50 p-(--card-spacing)`
        dressed(self.base, |base| {
            base.flex()
                .items_center()
                .rounded_b(corner)
                .border_t_1()
                .border_color(border)
                .bg(fill)
                .p(self.size.spacing())
        })
        .children(self.children)
    }
}
