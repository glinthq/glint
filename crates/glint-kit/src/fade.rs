//! `scroll-fade-*`: what is scrolled goes out of sight little by little, and not at a line.
//!
//! shadcn's is a mask, which GPUI does not have: here a strip of the color behind it lies over
//! each edge that has something past it.

use gpui_kit::{
    App, Axis, Bounds, Hsla, IntoElement, Pixels, ScrollHandle, Styled as _, Window, canvas, fill,
    linear_color_stop, linear_gradient, point, px, size,
};

use crate::tokens::rem;

/// `min(12%, calc(var(--spacing) * 10))`: how wide a strip is at most.
const WIDEST: Pixels = rem(2.5);
/// `calc(var(--spacing) * 24)`: how far from its end a scroll starts to take the strip away.
const REVEAL: Pixels = rem(6.);

/// The strips over the two edges of what `scroll` scrolls along `axis`, to be the last child of an
/// element around it. `ground` is the color behind it.
pub(crate) fn scroll_fade(scroll: &ScrollHandle, axis: Axis, ground: Hsla) -> impl IntoElement {
    let scroll = scroll.clone();
    fades(axis, ground, move || {
        let (at, end) = (scroll.offset(), scroll.max_offset());
        let (at, end) = match axis {
            Axis::Horizontal => (-at.x, end.x),
            Axis::Vertical => (-at.y, end.y),
        };
        (at, end - at)
    })
}

/// [`scroll_fade`] for what says by itself how much there is past its start and past its end.
pub(crate) fn fades(
    axis: Axis,
    ground: Hsla,
    past: impl Fn() -> (Pixels, Pixels) + 'static,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _: &mut App| {
            let (before, after) = past();
            for (hidden, at_end) in [(before, false), (after, true)] {
                if let Some(strip) = strip(bounds, axis, hidden, at_end) {
                    paint(strip, axis, at_end, ground, window);
                }
            }
        },
    )
    .absolute()
    .inset_0()
}

/// Where the strip over one edge is, while `hidden` px are past that edge.
fn strip(
    bounds: Bounds<Pixels>,
    axis: Axis,
    hidden: Pixels,
    at_end: bool,
) -> Option<Bounds<Pixels>> {
    let along = match axis {
        Axis::Horizontal => bounds.size.width,
        Axis::Vertical => bounds.size.height,
    };
    let shown = (hidden / REVEAL).clamp(0., 1.);
    let width = (along * 0.12).min(WIDEST) * shown;
    if width < px(0.5) {
        return None;
    }
    let start = if at_end { along - width } else { px(0.) };
    Some(match axis {
        Axis::Horizontal => Bounds::new(
            bounds.origin + point(start, px(0.)),
            size(width, bounds.size.height),
        ),
        Axis::Vertical => Bounds::new(
            bounds.origin + point(px(0.), start),
            size(bounds.size.width, width),
        ),
    })
}

fn paint(strip: Bounds<Pixels>, axis: Axis, at_end: bool, ground: Hsla, window: &mut Window) {
    // CSS counts the angle from the bottom to the top, clockwise.
    let angle = match (axis, at_end) {
        (Axis::Horizontal, true) => 90.,
        (Axis::Horizontal, false) => 270.,
        (Axis::Vertical, true) => 180.,
        (Axis::Vertical, false) => 0.,
    };
    let ground = linear_gradient(
        angle,
        linear_color_stop(ground.opacity(0.), 0.),
        linear_color_stop(ground, 1.),
    );
    window.paint_quad(fill(strip, ground));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_strip_is_there_while_something_is_past_its_edge() {
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(200.), px(100.)));
        let at = |hidden: f32, at_end| strip(bounds, Axis::Horizontal, px(hidden), at_end);
        assert_eq!(at(0., true), None, "nothing is past it");
        // 12% of 200 px, at the right edge.
        let full = at(500., true).expect("a strip");
        assert_eq!(full.size, size(px(24.), px(100.)));
        assert_eq!(full.right(), bounds.right());
        assert_eq!(at(500., false).expect("a strip").left(), bounds.left());
        // Half of the way out.
        assert_eq!(at(42., true).expect("a strip").size.width, px(12.));
        let wide = Bounds::new(point(px(0.), px(0.)), size(px(200.), px(1000.)));
        let down = strip(wide, Axis::Vertical, px(500.), true).expect("a strip");
        assert_eq!(down.size.height, WIDEST, "no wider than 2.5 rem");
    }
}
