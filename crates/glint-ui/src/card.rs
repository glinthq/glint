//! A card inside a panel: the kit's `Card` at its small size. The chat says with one what it asks
//! or what came of something; a task's board and panel use it too.

use glint_kit::card::{Card as KitCard, CardContent, CardFooter, CardHeader, CardTitle};
use gpui_kit::base::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ElementId, Hsla, InteractiveElement, Interactivity, IntoElement,
    ParentElement, RenderOnce, StatefulInteractiveElement, StyleRefinement, Styled, Window, div,
    px,
};

/// How much of its color a card's border keeps.
const BORDER: f32 = 0.45;

/// How much of its color the fill of a [`Card::tinted`] keeps.
const FILL: f32 = 0.06;

/// How high a line of the title is.
const TITLE_LINE: gpui_kit::Pixels = px(12.25 * 1.375);

/// What the color of a card says.
#[derive(Clone, Copy)]
enum Tone {
    /// It tells: the kit's own ring.
    Quiet,
    /// It asks: a border in this color.
    Asks(Hsla),
    /// It asks about something to be careful with: the border and a faint fill in this color.
    Tinted(Hsla),
}

/// A card: its title with an icon, what it says, and its buttons on a strip at the bottom, in a
/// row that wraps.
///
/// What is set on it as a style (`.bg(…)`, `.border_color(…)`) wins over the card's own; how it
/// lays out what it says (`.gap(…)`, `.flex_row()`, the padding at the sides) goes to that part.
///
/// shadcn: the kit's `Card` at `sm`; this adds the colors a card asks in.
#[derive(IntoElement)]
pub struct Card {
    base: KitCard,
    style: StyleRefinement,
    tone: Tone,
    title: Option<(AnyElement, AnyElement)>,
    children: Vec<AnyElement>,
    actions: Vec<AnyElement>,
}

impl Card {
    /// An empty card.
    pub fn new(id: impl Into<ElementId>) -> Self {
        let mut base = KitCard::new().small();
        base.interactivity().element_id = Some(id.into());
        Self {
            base,
            style: StyleRefinement::default(),
            tone: Tone::Quiet,
            title: None,
            children: Vec::new(),
            actions: Vec::new(),
        }
    }

    /// The card waits for the person: its border is in `color`.
    pub fn asks(mut self, color: Hsla) -> Self {
        self.tone = Tone::Asks(color);
        self
    }

    /// The card is about something to be careful with: its border is in `color`, and its fill
    /// has a little of it.
    pub fn tinted(mut self, color: Hsla) -> Self {
        self.tone = Tone::Tinted(color);
        self
    }

    /// The card's first line: `mark`, a 14 px icon, and `title`, which wraps.
    pub fn title(mut self, mark: impl IntoElement, title: impl IntoElement) -> Self {
        self.title = Some((mark.into_any_element(), title.into_any_element()));
        self
    }

    /// Buttons under what the card says, in one row while they fit.
    pub fn actions(mut self, buttons: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.actions
            .extend(buttons.into_iter().map(IntoElement::into_any_element));
        self
    }
}

impl ParentElement for Card {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Styled for Card {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl InteractiveElement for Card {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }
}

impl StatefulInteractiveElement for Card {}

impl RenderOnce for Card {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let mut own = self.style;
        let within = StyleRefinement {
            flex_direction: own.flex_direction.take(),
            align_items: own.align_items.take(),
            justify_content: own.justify_content.take(),
            gap: std::mem::take(&mut own.gap),
            ..Default::default()
        };
        let mut sides = StyleRefinement::default();
        sides.padding.left = own.padding.left.take();
        sides.padding.right = own.padding.right.take();
        // A color of its own is a line in place of the kit's ring.
        let framed = own.border_color.is_some();
        self.base
            .w_full()
            .min_w_0()
            .map(|card| match self.tone {
                Tone::Quiet if !framed => card,
                Tone::Quiet => card.border_1().shadow(Vec::new()),
                Tone::Asks(color) => asks(card, color),
                Tone::Tinted(color) => asks(card, color).bg(color.opacity(FILL)),
            })
            .refine_style(&own)
            .when_some(self.title, |card, (mark, title)| {
                let title = CardTitle::new().child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .child(
                            // Beside the middle of the title's first line.
                            div()
                                .flex_none()
                                .min_h(TITLE_LINE)
                                .flex()
                                .items_center()
                                .child(mark),
                        )
                        // Wraps in a narrow panel rather than running past the card.
                        .child(div().min_w_0().child(title)),
                );
                card.header(CardHeader::new().refine_style(&sides).title(title))
            })
            .when(!self.children.is_empty(), |card| {
                let content = CardContent::new()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    // A card held to a height gives it to what scrolls in it.
                    .min_h_0()
                    .gap(px(8.))
                    .refine_style(&within)
                    .refine_style(&sides)
                    .children(self.children);
                card.child(content)
            })
            .when(!self.actions.is_empty(), |card| {
                let footer = CardFooter::new()
                    .flex_wrap()
                    .gap(px(6.))
                    .refine_style(&sides)
                    .children(self.actions);
                card.footer(footer)
            })
    }
}

/// `card` with a line in `color` in place of its ring.
fn asks(card: KitCard, color: Hsla) -> KitCard {
    card.border_1()
        .border_color(color.opacity(BORDER))
        .shadow(Vec::new())
}
