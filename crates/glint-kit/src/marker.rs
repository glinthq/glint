//! `marker`: a line between messages that says what happened.
//!
//! ```ignore
//! Marker::new()
//!     .variant(MarkerVariant::Separator)
//!     .content(MarkerContent::new().child("Today"))
//! ```

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ClickEvent, Div, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, Styled as _, Window, div, px,
};

use crate::Icon;
use crate::part::{Press, dressed, part};
use crate::tokens::{self, Outline, TEXT_SM, colors, rem};

/// What a marker looks like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarkerVariant {
    /// Words.
    #[default]
    Default,
    /// Words in the middle of a line.
    Separator,
    /// Words over a line.
    Border,
}

/// A line between messages that says what happened.
///
/// shadcn: `Marker`.
#[derive(IntoElement)]
pub struct Marker {
    base: Div,
    variant: MarkerVariant,
    icon: Option<MarkerIcon>,
    content: Option<MarkerContent>,
    press: Option<Press>,
}
part!(Marker, styled);

impl Marker {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            variant: MarkerVariant::Default,
            icon: None,
            content: None,
            press: None,
        }
    }

    /// What it looks like.
    pub fn variant(mut self, variant: MarkerVariant) -> Self {
        self.variant = variant;
        self
    }

    /// An icon before its words.
    pub fn icon(mut self, icon: MarkerIcon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Its words.
    pub fn content(mut self, content: MarkerContent) -> Self {
        self.content = Some(content);
        self
    }

    /// `render={<a />}`: it leads somewhere.
    pub fn on_click(
        mut self,
        id: impl Into<ElementId>,
        act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.press = Some(Press::new(id, act));
        self
    }
}

impl RenderOnce for Marker {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        let (text, over, border, ring) = (
            c.muted_foreground,
            c.foreground,
            c.border,
            c.ring.opacity(0.5),
        );
        let separator = self.variant == MarkerVariant::Separator;
        // `before:mr-1 before:h-px before:min-w-0 before:flex-1 before:bg-border`, and `after:ml-1`
        let line = || div().h(px(1.)).min_w_0().flex_1().bg(border);
        // `relative flex min-h-4 w-full items-center gap-2 text-left text-sm text-muted-foreground`
        let marker = dressed(self.base, |base| {
            base.relative()
                .flex()
                .w_full()
                .min_h(rem(1.))
                .items_center()
                .gap(rem(0.5))
                .text_size(TEXT_SM.0)
                .line_height(TEXT_SM.1)
                .text_color(text)
                // `border-b border-border pb-2`
                .when(self.variant == MarkerVariant::Border, |base| {
                    base.border_b_1().border_color(border).pb(rem(0.5))
                })
        })
        .when(separator, |base| base.child(line().mr(rem(0.25))))
        .children(self.icon)
        .children(self.content.map(|content| MarkerContent {
            separator,
            ..content
        }))
        .when(separator, |base| base.child(line().ml(rem(0.25))));
        let Some(press) = self.press else {
            return marker.into_any_element();
        };
        // `[a]:underline [a]:underline-offset-3 [a]:hover:text-foreground`
        let marker = press
            .on(marker.underline())
            .hover(move |marker| marker.text_color(over));
        let corner = Outline::bare(tokens::rounded_sm(cx));
        tokens::focus_ring_of(marker, corner, vec![(px(3.), ring)], cx, |style| style)
            .into_any_element()
    }
}

/// The icon of a marker.
///
/// shadcn: `MarkerIcon`.
#[derive(IntoElement)]
pub struct MarkerIcon {
    base: Div,
}
part!(MarkerIcon);

impl MarkerIcon {
    /// The icon `icon`.
    pub fn new(icon: impl Into<Icon>) -> Self {
        Self {
            base: div().child(icon.into().size_unless_set(rem(1.))),
        }
    }
}

impl RenderOnce for MarkerIcon {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `size-4 shrink-0`
        dressed(self.base, |base| base.size(rem(1.)).flex_none())
    }
}

/// The words of a marker. A [`Link`](crate::link::Link) among them is `inline`.
///
/// shadcn: `MarkerContent`.
#[derive(IntoElement)]
pub struct MarkerContent {
    base: Div,
    separator: bool,
}
part!(MarkerContent);

impl MarkerContent {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            separator: false,
        }
    }
}

impl RenderOnce for MarkerContent {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `min-w-0 wrap-break-word group-data-[variant=separator]/marker:flex-none
        // group-data-[variant=separator]/marker:text-center`
        dressed(self.base, |base| {
            base.min_w_0()
                .when(self.separator, |base| base.flex_none().text_center())
        })
    }
}
