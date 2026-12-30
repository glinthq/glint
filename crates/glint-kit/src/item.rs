//! `item`: a row that says what something is and what can be done with it.
//!
//! ```ignore
//! Item::new()
//!     .variant(ItemVariant::Outline)
//!     .child(ItemMedia::new().variant(ItemMediaVariant::Icon).icon(IconName::Bell))
//!     .child(
//!         ItemContent::new()
//!             .child(ItemTitle::new().child("Notifications"))
//!             .child(ItemDescription::new().child("When an agent has finished")),
//!     )
//!     .child(ItemActions::new().child(Button::new("open").label("Open")))
//! ```
//!
//! Every part takes the others as children, in the order they stand in. An item tells its size to
//! those that follow it, so a part goes into the item itself, and not into something else there.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, FontWeight, ImageSource, InteractiveElement as _,
    IntoElement, ObjectFit, ParentElement as _, RenderOnce, Role, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, div, img, px, relative,
    transparent_black,
};

use crate::Icon;
use crate::part::{Press, dressed, part};
use crate::separator::Separator;
use crate::tokens::{self, TEXT_SM, colors, focus_ring_of, rem};

/// What an item looks like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ItemVariant {
    /// Nothing around it.
    #[default]
    Default,
    /// A border.
    Outline,
    /// A gray ground.
    Muted,
}

/// How much room an item takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ItemSize {
    /// The usual one.
    #[default]
    Default,
    /// With a smaller picture, and closer to the others in a group.
    Sm,
    /// Smaller words under the title, and less room around.
    Xs,
}

/// What an item starts with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ItemMediaVariant {
    /// Something in a size of its own.
    #[default]
    Default,
    /// An icon.
    Icon,
    /// A picture, cut to a square.
    Image,
}

/// What stands in an [`Item`].
enum Child {
    Media(ItemMedia),
    Content(ItemContent),
    Other(AnyElement),
}

/// A child of an item: one of its parts, or anything else.
pub struct ItemChild(Child);

impl From<ItemMedia> for ItemChild {
    fn from(media: ItemMedia) -> Self {
        Self(Child::Media(media))
    }
}

impl From<ItemContent> for ItemChild {
    fn from(content: ItemContent) -> Self {
        Self(Child::Content(content))
    }
}

/// What needs nothing from the item it is in.
macro_rules! any_child {
    ($($child:ident: $($part:ty),+;)+) => {$($(
        impl From<$part> for $child {
            fn from(part: $part) -> Self {
                part.into_any_element().into()
            }
        }
    )+)+};
}
any_child! {
    ItemChild: ItemActions, ItemHeader, ItemFooter, Div;
    ItemContentChild: ItemTitle, Div, SharedString, &'static str;
    ItemGroupChild: ItemSeparator, Div;
}

impl From<AnyElement> for ItemChild {
    fn from(element: AnyElement) -> Self {
        Self(Child::Other(element))
    }
}

/// A row that says what something is and what can be done with it.
///
/// shadcn: `Item`.
#[derive(IntoElement)]
pub struct Item {
    base: Div,
    variant: ItemVariant,
    size: ItemSize,
    press: Option<Press>,
    children: Vec<ItemChild>,
}
part!(Item, styled);

impl Item {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            variant: ItemVariant::Default,
            size: ItemSize::Default,
            press: None,
            children: Vec::new(),
        }
    }

    /// What it looks like.
    pub fn variant(mut self, variant: ItemVariant) -> Self {
        self.variant = variant;
        self
    }

    /// How much room it takes.
    pub fn size(mut self, size: ItemSize) -> Self {
        self.size = size;
        self
    }

    /// One more part after the others.
    pub fn child(mut self, child: impl Into<ItemChild>) -> Self {
        self.children.push(child.into());
        self
    }

    /// The whole of it is a button (`render={<a />}`), by the name `id`.
    pub fn on_click(
        mut self,
        id: impl Into<ElementId>,
        act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.press = Some(Press::new(id, act));
        self
    }
}

impl RenderOnce for Item {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx).clone();
        let size = self.size;
        let described = self
            .children
            .iter()
            .any(|child| matches!(&child.0, Child::Content(content) if content.is_described()));
        let mut after_content = false;
        let children: Vec<_> = self
            .children
            .into_iter()
            .map(|child| match child.0 {
                Child::Media(media) => {
                    after_content = false;
                    media.draw(size, described, cx)
                }
                Child::Content(content) => {
                    // `[&+[data-slot=item-content]]:flex-none`
                    let second = std::mem::replace(&mut after_content, true);
                    content.draw(size, second)
                }
                Child::Other(element) => {
                    after_content = false;
                    element
                }
            })
            .collect();
        let corner = tokens::rounded_lg(cx);
        let (text, line) = TEXT_SM;
        // `border-transparent`, `border-border`, `border-transparent bg-muted/50`
        let (border, fill) = match self.variant {
            ItemVariant::Default => (transparent_black(), None),
            ItemVariant::Outline => (c.border, None),
            ItemVariant::Muted => (transparent_black(), Some(c.muted.opacity(0.5))),
        };
        // `gap-2.5 px-3 py-2.5`, `gap-2 px-2.5 py-2`
        let (gap, x, y) = match size {
            ItemSize::Xs => (rem(0.5), rem(0.625), rem(0.5)),
            _ => (rem(0.625), rem(0.75), rem(0.625)),
        };
        // `flex w-full flex-wrap items-center rounded-lg border text-sm`
        let base = dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_wrap()
                .w_full()
                .items_center()
                .gap(gap)
                .px(x)
                .py(y)
                .rounded(corner)
                .border_1()
                .border_color(border)
                .when_some(fill, |base, fill| base.bg(fill))
                .text_size(text)
                .line_height(line)
        });
        let Some(press) = self.press else {
            return base.children(children).into_any_element();
        };
        // `[a]:hover:bg-muted`, `focus-visible:border-ring focus-visible:ring-[3px]
        // focus-visible:ring-ring/50`
        let ring = vec![(px(3.), c.ring.opacity(0.5))];
        let base = press
            .on(base)
            .hover(move |base| base.bg(c.muted))
            .children(children);
        focus_ring_of(base, corner, ring, cx, |style| style.border_color(c.ring)).into_any_element()
    }
}

/// What an item starts with: an icon, a picture.
///
/// shadcn: `ItemMedia`.
pub struct ItemMedia {
    base: Div,
    variant: ItemMediaVariant,
    icon: Option<Icon>,
    image: Option<ImageSource>,
}
part!(ItemMedia);

impl ItemMedia {
    /// Nothing.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            variant: ItemMediaVariant::Default,
            icon: None,
            image: None,
        }
    }

    /// What it is.
    pub fn variant(mut self, variant: ItemMediaVariant) -> Self {
        self.variant = variant;
        self
    }

    /// An icon.
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self.variant(ItemMediaVariant::Icon)
    }

    /// A picture, cut to a square.
    pub fn image(mut self, image: impl Into<ImageSource>) -> Self {
        self.image = Some(image.into());
        self.variant(ItemMediaVariant::Image)
    }

    fn draw(self, size: ItemSize, described: bool, cx: &App) -> AnyElement {
        let corner = tokens::rounded_sm(cx);
        // `size-10`, `size-8`, `size-6`
        let side = match size {
            ItemSize::Default => rem(2.5),
            ItemSize::Sm => rem(2.),
            ItemSize::Xs => rem(1.5),
        };
        // `flex shrink-0 items-center justify-center gap-2`
        dressed(self.base, |base| {
            base.flex()
                .flex_none()
                .items_center()
                .justify_center()
                .gap(rem(0.5))
                // `group-has-data-[slot=item-description]/item:translate-y-0.5 …:self-start`
                .when(described, |base| {
                    base.relative().top(rem(0.125)).self_start()
                })
                // `overflow-hidden rounded-sm`
                .when(self.variant == ItemMediaVariant::Image, |base| {
                    base.size(side).overflow_hidden().rounded(corner)
                })
        })
        // `[&_svg:not([class*='size-'])]:size-4`
        .children(self.icon.map(|icon| icon.size_unless_set(rem(1.))))
        // `[&_img]:size-full [&_img]:object-cover`. GPUI cuts along straight lines only, so the
        // picture has the corners itself.
        .children(self.image.map(|image| {
            img(image)
                .size_full()
                .rounded(corner)
                .object_fit(ObjectFit::Cover)
        }))
        .into_any_element()
    }
}

/// What stands in an [`ItemContent`].
enum Words {
    Description(ItemDescription),
    Other(AnyElement),
}

/// A child of an item's content: its description, its title, or anything else.
pub struct ItemContentChild(Words);

impl From<ItemDescription> for ItemContentChild {
    fn from(description: ItemDescription) -> Self {
        Self(Words::Description(description))
    }
}

impl From<AnyElement> for ItemContentChild {
    fn from(element: AnyElement) -> Self {
        Self(Words::Other(element))
    }
}

/// The words of an item: its title and its description. A second one after it is only as wide as
/// what is in it.
///
/// shadcn: `ItemContent`.
pub struct ItemContent {
    base: Div,
    children: Vec<ItemContentChild>,
}
part!(ItemContent, styled);

impl ItemContent {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            children: Vec::new(),
        }
    }

    /// One more part under the others.
    pub fn child(mut self, child: impl Into<ItemContentChild>) -> Self {
        self.children.push(child.into());
        self
    }

    fn is_described(&self) -> bool {
        self.children
            .iter()
            .any(|child| matches!(child.0, Words::Description(_)))
    }

    fn draw(self, size: ItemSize, second: bool) -> AnyElement {
        let small = size == ItemSize::Xs;
        // `flex flex-1 flex-col gap-1`, `gap-0`
        dressed(self.base, |base| {
            base.flex()
                .flex_col()
                .items_start()
                .min_w_0()
                .map(|base| {
                    if second {
                        base.flex_none()
                    } else {
                        base.flex_1()
                    }
                })
                .when(!small, |base| base.gap(rem(0.25)))
        })
        .children(self.children.into_iter().map(|child| {
            match child.0 {
                Words::Description(description) => ItemDescription {
                    small,
                    ..description
                }
                .into_any_element(),
                Words::Other(element) => element,
            }
        }))
        .into_any_element()
    }
}

/// What an item is, in a line.
///
/// shadcn: `ItemTitle`.
#[derive(IntoElement)]
pub struct ItemTitle {
    base: Div,
}
part!(ItemTitle);

impl ItemTitle {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for ItemTitle {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let size = TEXT_SM.0;
        // `line-clamp-1 flex w-fit items-center gap-2 text-sm leading-snug font-medium`
        dressed(self.base, |base| {
            base.flex()
                .max_w_full()
                .items_center()
                .gap(rem(0.5))
                .text_size(size)
                .line_height(size * 1.375)
                .font_weight(FontWeight::MEDIUM)
                .line_clamp(1)
        })
    }
}

/// More about an item, in two lines at most.
///
/// shadcn: `ItemDescription`.
#[derive(IntoElement)]
pub struct ItemDescription {
    base: Div,
    small: bool,
}
part!(ItemDescription);

impl ItemDescription {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            small: false,
        }
    }
}

impl RenderOnce for ItemDescription {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `text-sm`, `text-xs`
        let size = if self.small {
            tokens::TEXT_XS.0
        } else {
            TEXT_SM.0
        };
        // `line-clamp-2 text-left leading-normal font-normal text-muted-foreground`
        dressed(self.base, |base| {
            base.w_full()
                .text_size(size)
                .line_height(size * 1.5)
                .font_weight(FontWeight::NORMAL)
                .text_color(colors(cx).muted_foreground)
                .line_clamp(2)
        })
    }
}

/// What can be done with an item, at its end.
///
/// shadcn: `ItemActions`.
#[derive(IntoElement)]
pub struct ItemActions {
    base: Div,
}
part!(ItemActions);

impl ItemActions {
    /// Nothing.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for ItemActions {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `flex items-center gap-2`
        dressed(self.base, |base| {
            base.flex().flex_none().items_center().gap(rem(0.5))
        })
    }
}

/// The classes a header and a footer share: a line of its own, with what is in it at its ends.
fn whole_line(base: Div) -> Div {
    // `flex basis-full items-center justify-between gap-2`
    dressed(base, |base| {
        base.flex()
            .flex_basis(relative(1.))
            .items_center()
            .justify_between()
            .gap(rem(0.5))
    })
}

/// A line over the rest of an item.
///
/// shadcn: `ItemHeader`.
#[derive(IntoElement)]
pub struct ItemHeader {
    base: Div,
}
part!(ItemHeader);

impl ItemHeader {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for ItemHeader {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        whole_line(self.base)
    }
}

/// A line under the rest of an item.
///
/// shadcn: `ItemFooter`.
#[derive(IntoElement)]
pub struct ItemFooter {
    base: Div,
}
part!(ItemFooter);

impl ItemFooter {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for ItemFooter {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        whole_line(self.base)
    }
}

/// What stands in an [`ItemGroup`].
enum Row {
    Item(Box<Item>),
    Other(AnyElement),
}

/// A child of a group: an item, a line between two, or anything else.
pub struct ItemGroupChild(Row);

impl From<Item> for ItemGroupChild {
    fn from(item: Item) -> Self {
        Self(Row::Item(Box::new(item)))
    }
}

impl From<AnyElement> for ItemGroupChild {
    fn from(element: AnyElement) -> Self {
        Self(Row::Other(element))
    }
}

/// Items under each other. How far apart they stand follows the size of those in it.
///
/// shadcn: `ItemGroup`.
#[derive(IntoElement)]
pub struct ItemGroup {
    base: Stateful<Div>,
    children: Vec<ItemGroupChild>,
}
part!(ItemGroup, styled);

impl ItemGroup {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div().id("items"),
            children: Vec::new(),
        }
    }

    /// One more under the others.
    pub fn child(mut self, child: impl Into<ItemGroupChild>) -> Self {
        self.children.push(child.into());
        self
    }

    /// More under the others.
    pub fn children<C: Into<ItemGroupChild>>(
        mut self,
        children: impl IntoIterator<Item = C>,
    ) -> Self {
        self.children.extend(children.into_iter().map(Into::into));
        self
    }
}

impl RenderOnce for ItemGroup {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let has = |size| {
            self.children
                .iter()
                .any(|child| matches!(&child.0, Row::Item(item) if item.size == size))
        };
        // `gap-4 has-data-[size=sm]:gap-2.5 has-data-[size=xs]:gap-2`
        let gap = if has(ItemSize::Xs) {
            rem(0.5)
        } else if has(ItemSize::Sm) {
            rem(0.625)
        } else {
            rem(1.)
        };
        // `flex w-full flex-col`
        dressed(self.base, |base| base.flex().flex_col().w_full().gap(gap))
            .role(Role::List)
            .children(self.children.into_iter().map(|child| match child.0 {
                Row::Item(item) => item.into_any_element(),
                Row::Other(element) => element,
            }))
    }
}

/// A line between two items of a group.
///
/// shadcn: `ItemSeparator`.
#[derive(IntoElement)]
pub struct ItemSeparator {
    base: Div,
}
part!(ItemSeparator, styled);

impl ItemSeparator {
    /// The line.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for ItemSeparator {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `my-2`
        dressed(self.base, |base| base.flex_none().w_full().my(rem(0.5))).child(Separator::new())
    }
}
