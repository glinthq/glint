//! `empty`.
//!
//! ```ignore
//! Empty::new()
//!     .child(
//!         EmptyHeader::new()
//!             .child(EmptyMedia::new().icon(IconName::Inbox))
//!             .child(EmptyTitle::new().child("Nothing here yet"))
//!             .child(EmptyDescription::new().child("What you save is kept here.")),
//!     )
//!     .child(EmptyContent::new().child(Button::new("add").child("Add")))
//! ```

use gpui_kit::{
    App, Div, FontWeight, IntoElement, ParentElement as _, RenderOnce, Styled as _, TextAlign,
    Window, div,
};

use crate::Icon;
use crate::part::{dressed, part};
use crate::tokens::{self, TEXT_SM, colors, rem};

/// What a place says while there is nothing in it.
///
/// shadcn: `Empty`.
#[derive(IntoElement)]
pub struct Empty {
    base: Div,
}
part!(Empty);

impl Empty {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for Empty {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let corner = tokens::rounded_xl(cx);
        // `flex w-full min-w-0 flex-1 flex-col items-center justify-center gap-4 rounded-xl p-6
        // text-center`
        dressed(self.base, |base| {
            base.flex()
                .w_full()
                .min_w_0()
                .flex_1()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(rem(1.))
                .rounded(corner)
                .p(rem(1.5))
                .text_align(TextAlign::Center)
        })
    }
}

/// The picture, the title and the description, one under another.
///
/// shadcn: `EmptyHeader`.
#[derive(IntoElement)]
pub struct EmptyHeader {
    base: Div,
}
part!(EmptyHeader);

impl EmptyHeader {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for EmptyHeader {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `flex max-w-sm flex-col items-center gap-2`
        dressed(self.base, |base| {
            base.flex()
                .max_w(rem(24.))
                .flex_col()
                .items_center()
                .gap(rem(0.5))
        })
    }
}

/// What stands around the picture of an empty place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EmptyMediaVariant {
    /// Nothing.
    #[default]
    Default,
    /// A gray square with round corners.
    Icon,
}

/// The picture of an empty place.
///
/// shadcn: `EmptyMedia`.
#[derive(IntoElement)]
pub struct EmptyMedia {
    base: Div,
    variant: EmptyMediaVariant,
    icon: Option<Icon>,
}
part!(EmptyMedia);

impl EmptyMedia {
    /// Without a picture.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            variant: EmptyMediaVariant::Default,
            icon: None,
        }
    }

    /// What stands around it.
    pub fn variant(mut self, variant: EmptyMediaVariant) -> Self {
        self.variant = variant;
        self
    }

    /// An icon: 24 px by itself, as Lucide draws them, and 14 in a square.
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }
}

impl RenderOnce for EmptyMedia {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        let (fill, text) = (c.muted, c.foreground);
        let corner = tokens::rounded_lg(cx);
        // `[&_svg:not([class*='size-'])]:size-4`
        let icon = match self.variant {
            EmptyMediaVariant::Default => gpui_kit::px(24.),
            EmptyMediaVariant::Icon => rem(1.),
        };
        // `mb-2 flex shrink-0 items-center justify-center`
        dressed(self.base, |base| {
            let base = base
                .mb(rem(0.5))
                .flex()
                .flex_none()
                .items_center()
                .justify_center();
            match self.variant {
                EmptyMediaVariant::Default => base,
                // `size-8 rounded-lg bg-muted text-foreground`
                EmptyMediaVariant::Icon => {
                    base.size(rem(2.)).rounded(corner).bg(fill).text_color(text)
                }
            }
        })
        .children(self.icon.map(|it| it.size_unless_set(icon)))
    }
}

/// What the empty place is for.
///
/// shadcn: `EmptyTitle`.
#[derive(IntoElement)]
pub struct EmptyTitle {
    base: Div,
}
part!(EmptyTitle);

impl EmptyTitle {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for EmptyTitle {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_SM;
        // `text-sm font-medium`
        dressed(self.base, |base| {
            base.text_size(size)
                .line_height(line)
                .font_weight(FontWeight::MEDIUM)
        })
    }
}

/// How something gets there.
///
/// shadcn: `EmptyDescription`.
#[derive(IntoElement)]
pub struct EmptyDescription {
    base: Div,
}
part!(EmptyDescription);

impl EmptyDescription {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for EmptyDescription {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = colors(cx).muted_foreground;
        // `text-sm/relaxed text-muted-foreground`
        dressed(self.base, |base| {
            base.text_size(TEXT_SM.0)
                .line_height(TEXT_SM.0 * 1.625)
                .text_color(color)
        })
    }
}

/// What to do about it: buttons, a field.
///
/// shadcn: `EmptyContent`.
#[derive(IntoElement)]
pub struct EmptyContent {
    base: Div,
}
part!(EmptyContent);

impl EmptyContent {
    /// Nothing to do.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for EmptyContent {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_SM;
        // `flex w-full max-w-sm min-w-0 flex-col items-center gap-2.5 text-sm`
        dressed(self.base, |base| {
            base.flex()
                .w_full()
                .max_w(rem(24.))
                .min_w_0()
                .flex_col()
                .items_center()
                .gap(rem(0.625))
                .text_size(size)
                .line_height(line)
        })
    }
}
