//! Every tooltip in Glint is `glint_ui::tooltip`: one width limit, longer text wraps
//! (the owner, 2026-12-16, after a task row's tooltip ran across the whole window).

extern crate gpui_kit as gpui;

use glint_ui::TOOLTIP_MAX_WIDTH;
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement, Pixels, Render, Size, Styled,
    TestAppContext, Window, div, px, size,
};

/// A short text and a long one, each in a box that shrinks to its tooltip.
struct Tips;

const SHORT: &str = "Copy";
const LONG: &str = "Read docs/specs/082-usage-bar.md and build it: the limits of every \
                    signed-in agent account in the status bar, one meter per account, with \
                    the reset time in its tooltip, then run the oracle and open a pull request";

impl Render for Tips {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let short = glint_ui::tooltip(SHORT).build(window, cx);
        let long = glint_ui::tooltip(LONG).build(window, cx);
        let lines = glint_ui::tooltip_element(|_, _| div().child(LONG)).build(window, cx);
        div()
            .flex()
            .flex_col()
            .items_start()
            .child(div().flex().debug_selector(|| "short".into()).child(short))
            .child(div().flex().debug_selector(|| "long".into()).child(long))
            .child(
                div()
                    .flex()
                    .debug_selector(|| "element".into())
                    .child(lines),
            )
    }
}

fn sizes(cx: &mut TestAppContext) -> [Size<Pixels>; 3] {
    cx.update(|cx| {
        gpui_kit::init(cx);
        glint_theme::init(cx);
        glint_ui::init(cx);
    });
    let (_, cx) = cx.add_window_view(|_, _| Tips);
    cx.simulate_resize(size(px(1600.), px(900.)));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    ["short", "long", "element"].map(|name| cx.debug_bounds(name).expect(name).size)
}

#[gpui_kit::test]
fn a_long_tooltip_wraps_at_the_one_width(cx: &mut TestAppContext) {
    let [short, long, element] = sizes(cx);
    assert!(
        long.width <= TOOLTIP_MAX_WIDTH,
        "a long tooltip is {:?} wide, the limit is {TOOLTIP_MAX_WIDTH:?}",
        long.width
    );
    assert!(
        long.height > short.height * 2.,
        "a long tooltip wraps onto several lines: {long:?} vs one line {short:?}"
    );
    assert!(
        short.width < long.width,
        "a short tooltip keeps its own width: {short:?}"
    );
    assert!(
        element.width <= TOOLTIP_MAX_WIDTH,
        "a tooltip with its own content is held too: {element:?}"
    );
}
