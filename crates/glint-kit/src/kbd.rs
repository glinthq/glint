//! `kbd`.

use gpui_kit::{
    AnyElement, App, Div, FontWeight, IntoElement, ParentElement as _, RenderOnce, Styled as _,
    Window, div,
};
use smallvec::SmallVec;

use crate::Icon;
use crate::part::{dressed, part};
use crate::tokens::{self, TEXT_XS, colors, rem};

/// A key, or keys that are pressed together.
///
/// shadcn: `Kbd`.
#[derive(IntoElement)]
pub struct Kbd {
    base: Div,
    children: SmallVec<[AnyElement; 1]>,
    in_tooltip: bool,
}
part!(Kbd, children);

impl Kbd {
    /// A key with nothing on it.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            children: SmallVec::new(),
            in_tooltip: false,
        }
    }

    /// A key that is a picture (`[&_svg:not([class*='size-'])]:size-3`).
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        let icon = icon.into().size_unless_set(rem(0.75));
        self.children.push(icon.into_any_element());
        self
    }

    /// It is in a tooltip, whose fill is the color of the page's text.
    pub fn in_tooltip(mut self, in_tooltip: bool) -> Self {
        self.in_tooltip = in_tooltip;
        self
    }
}

impl RenderOnce for Kbd {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        // `bg-muted text-muted-foreground`, `in-data-[slot=tooltip-content]:bg-background/20
        // in-data-[slot=tooltip-content]:text-background
        // dark:in-data-[slot=tooltip-content]:bg-background/10`
        let (fill, text) = match (self.in_tooltip, tokens::is_dark(cx)) {
            (false, _) => (c.muted, c.muted_foreground),
            (true, false) => (c.background.opacity(0.2), c.background),
            (true, true) => (c.background.opacity(0.1), c.background),
        };
        let corner = tokens::rounded_sm(cx);
        let font = tokens::font(cx);
        let (size, line) = TEXT_XS;
        // `inline-flex h-5 w-fit min-w-5 items-center justify-center gap-1 rounded-sm px-1
        // font-sans text-xs font-medium`
        dressed(self.base, |base| {
            base.flex()
                .flex_none()
                .h(rem(1.25))
                .min_w(rem(1.25))
                .items_center()
                .justify_center()
                .gap(rem(0.25))
                .rounded(corner)
                .px(rem(0.25))
                .bg(fill)
                .font_family(font)
                .text_size(size)
                .line_height(line)
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .text_color(text)
        })
        .children(self.children)
    }
}

/// Keys that are pressed one after another.
///
/// shadcn: `KbdGroup`.
#[derive(IntoElement)]
pub struct KbdGroup {
    base: Div,
}
part!(KbdGroup);

impl KbdGroup {
    /// No keys.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for KbdGroup {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `inline-flex items-center gap-1`
        dressed(self.base, |base| {
            base.flex().flex_none().items_center().gap(rem(0.25))
        })
    }
}
