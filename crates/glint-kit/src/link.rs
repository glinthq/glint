//! A link. shadcn has no file for one: it is a button with the variant `link`, or an `<a>` in a
//! text, whose look the text gives it.
//!
//! ```ignore
//! Link::new("docs").href("https://example.com").child("Documentation")
//! Link::new("change").inline(true).on_click(show_change).child("the change")
//! ```

use gpui_kit::base::Link as BaseLink;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ClickEvent, ElementId, InteractiveElement as _, IntoElement, MouseButton, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled as _, Window, px,
};

use crate::part::{dressed, part};
use crate::tokens::{self, Outline, colors, focus_ring_of};

/// Words that lead somewhere. They are as big as the words around them.
///
/// shadcn: `Button`'s variant `link`.
#[derive(IntoElement)]
pub struct Link {
    base: BaseLink,
    inline: bool,
    disabled: bool,
}
part!(Link);
impl StatefulInteractiveElement for Link {}

impl Link {
    /// A link that leads nowhere yet.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: BaseLink::new(id),
            inline: false,
            disabled: false,
        }
    }

    /// The address it opens in the browser.
    pub fn href(mut self, href: impl Into<SharedString>) -> Self {
        self.base = self
            .base
            .href(href)
            .open_with(|href, _, _, cx| cx.open_url(href));
        self
    }

    /// It stands in a text: underlined at rest, in the text's color
    /// (`[&>a]:underline [&>a:hover]:text-primary` of a description).
    pub fn inline(mut self, inline: bool) -> Self {
        self.inline = inline;
        self
    }

    /// It leads nowhere now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self.base = self.base.disabled(disabled);
        self
    }

    /// The name assistive technology reads, for a link without words.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.base = self.base.accessibility_label(label);
        self
    }

    /// What pressing it does, after its address is opened.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.base = self.base.on_activate(handler);
        self
    }
}

impl RenderOnce for Link {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx).clone();
        let inline = self.inline;
        // `rounded-sm`, which the ring follows.
        let corner = tokens::rounded_sm(cx);
        // `text-primary underline-offset-4 hover:underline`
        let link = dressed(self.base, |link| {
            link.relative()
                .cursor_pointer()
                .map(|link| {
                    if inline {
                        link.underline()
                    } else {
                        link.text_color(c.primary)
                    }
                })
                .when(self.disabled, |link| link.opacity(0.5).cursor_default())
        })
        // What it stands in is often pressed too: a row, a card.
        .on_any_mouse_down(|event, window, cx| {
            window.prevent_default();
            if event.button == MouseButton::Left {
                cx.stop_propagation();
            }
        })
        .when(!self.disabled, |link| {
            link.hover(move |link| {
                if inline {
                    link.text_color(c.primary)
                } else {
                    link.underline()
                }
            })
        });
        let ring = vec![(px(3.), c.ring.opacity(0.5))];
        focus_ring_of(link, Outline::bare(corner), ring, cx, |style| style)
    }
}
