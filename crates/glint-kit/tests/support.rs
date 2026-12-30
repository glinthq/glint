//! What the tests of this crate share.

use std::convert::Infallible;

use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, TestAppContext, VisualTestContext, Window, div,
};

/// Binds the kit's keys, as `glint_ui::init` does in the application.
pub fn init(cx: &mut App) -> Result<(), Infallible> {
    glint_kit::init(cx);
    Ok(())
}

/// A window's content, drawn by a function.
pub struct Page<F>(F);

impl<F: Fn(&mut Window, &mut App) -> AnyElement + 'static> Render for Page<F> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "page".into())
            .size_full()
            .child((self.0)(window, cx))
    }
}

/// A window that shows what `draw` draws, with the kit ready.
pub fn show(
    cx: &mut TestAppContext,
    draw: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
) -> &mut VisualTestContext {
    cx.update(|cx| {
        gpui_kit::init(cx);
        glint_theme::init(cx);
        glint_kit::init(cx);
    });
    let (_, cx) = cx.add_window_view(move |_, _| Page(draw));
    cx.run_until_parked();
    cx
}
