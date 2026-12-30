//! What every window of the application has around its content: shadcn's `html` and `body`, and the
//! frame of a window that Linux leaves without one.

use gpui_kit::base::{LayoutDirection, Root, RootPlugin};
use gpui_kit::{
    AnyElement, App, Context, Div, Empty, IntoElement, Render, Stateful, Styled as _, TextAlign,
    Window,
};

use crate::tokens::{self, rem};
use crate::window_frame;

/// Every window that opens from now on has it.
pub(crate) fn init(cx: &mut App) {
    Root::register_plugin(cx, |_, _| Page);
}

struct Page;

impl RootPlugin for Page {
    fn prepare(&mut self, window: &mut Window, _: &mut Context<Self>) {
        // What is written in rem is on the kit's scale too.
        window.set_rem_size(rem(1.));
    }

    fn style(&self, surface: &mut Stateful<Div>, _: &mut Window, cx: &mut App) {
        // `font-sans`, `bg-background text-foreground`
        let style = surface.style();
        style.text.font_family = Some(tokens::font(cx));
        style.background = Some(tokens::page(cx).into());
        style.text.color = Some(tokens::colors(cx).foreground);
        if LayoutDirection::global(cx).is_rtl() {
            style.text.text_align = Some(TextAlign::Right);
        }
    }

    fn decorate(
        &self,
        surface: AnyElement,
        _: &Root,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        window_frame::frame(surface, window, cx)
    }

    fn has_open_layers(&self, _: &App) -> bool {
        false
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}
