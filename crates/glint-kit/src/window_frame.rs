//! The frame of a window that draws its own, as the one on Linux does: a line around it, a shadow,
//! and edges one takes to make it larger.
//!
//! Ported from gpui-component 0.13.0 (`window_border.rs`), Apache-2.0, Copyright Longbridge, which
//! has it from an example of GPUI. Changed for Glint: a window's corners are always square.

use glint_theme::{Platform, platform};
use gpui_kit::base::TextSelection;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Bounds, BoxShadow, CursorStyle, Decorations, Edges, InteractiveElement as _,
    IntoElement as _, MouseButton, ParentElement as _, Pixels, Point, ResizeEdge, Size,
    Styled as _, Tiling, Window, div, hsla, point, px, size,
};

use crate::tokens::colors;

/// How much room the shadow has around the window. Only Linux asks for it.
fn shadow_room(cx: &App) -> Pixels {
    match platform(cx) {
        Platform::Linux => px(20.),
        Platform::Mac | Platform::Windows => px(0.),
    }
}

const LINE: Pixels = px(1.);
/// How far from the window's edge, to either side of it, one can take it.
const REACH: Pixels = px(4.);

/// `content` as the window shows it: in a frame, if the window has to draw one.
pub(crate) fn frame(content: AnyElement, window: &mut Window, cx: &App) -> AnyElement {
    // The same name with a frame and without: what the window's elements remember hangs on it, and
    // a system may take the frame over while the window is open.
    let backdrop = div().id("window-backdrop").size_full();
    let Decorations::Client { tiling } = window.window_decorations() else {
        return backdrop.child(content).into_any_element();
    };
    // The system is told of the whole room even while the window fills the screen: without it the
    // window would jump as it comes back.
    let shadows = shadow_room(cx);
    window.set_client_inset(shadows);
    let room = if fills_the_screen(&tiling) {
        px(0.)
    } else {
        shadows
    };
    let around = insets(room, &tiling);
    let whole = window.window_bounds().get_bounds().size;
    let strength = if window.is_window_active() { 1. } else { 0.7 };

    backdrop
        .flex()
        .flex_col()
        .overflow_hidden()
        .pt(around.top)
        .pr(around.right)
        .pb(around.bottom)
        .pl(around.left)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            let Decorations::Client { tiling } = window.window_decorations() else {
                return;
            };
            if !window.is_resizable() || fills_the_screen(&tiling) {
                return;
            }
            let whole = window.window_bounds().get_bounds().size;
            let inner = inner(whole, insets(shadows, &tiling));
            if let Some(edge) = edge_at(window.mouse_position(), inner, &tiling) {
                TextSelection::end(window, cx);
                cx.stop_active_drag(window);
                cx.stop_propagation();
                window.start_window_resize(edge);
            }
        })
        .when(!tiling.is_tiled(), |backdrop| {
            backdrop.child(shadow(whole, around, strength))
        })
        .child(
            div()
                .cursor(CursorStyle::default())
                .flex_1()
                .min_h_0()
                .min_w_0()
                .overflow_hidden()
                .border_color(colors(cx).border)
                .when(!tiling.top, |frame| frame.border_t(LINE))
                .when(!tiling.right, |frame| frame.border_r(LINE))
                .when(!tiling.bottom, |frame| frame.border_b(LINE))
                .when(!tiling.left, |frame| frame.border_l(LINE))
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .child(content),
        )
        .when(
            window.is_resizable() && !fills_the_screen(&tiling),
            |backdrop| {
                let around = insets(shadows, &tiling);
                backdrop.child(div().absolute().size_full().children(cursors(
                    inner(whole, around),
                    point(around.left, around.top),
                    &tiling,
                )))
            },
        )
        .into_any_element()
}

fn fills_the_screen(tiling: &Tiling) -> bool {
    tiling.top && tiling.right && tiling.bottom && tiling.left
}

/// How far the window's edge is from the surface's on each side: nowhere on a side that stands
/// against the screen's edge or another window.
fn insets(room: Pixels, tiling: &Tiling) -> Edges<Pixels> {
    let on = |tiled: bool| if tiled { px(0.) } else { room };
    Edges {
        top: on(tiling.top),
        right: on(tiling.right),
        bottom: on(tiling.bottom),
        left: on(tiling.left),
    }
}

/// The window without the room around it.
fn inner(whole: Size<Pixels>, around: Edges<Pixels>) -> Bounds<Pixels> {
    Bounds::from_corners(
        point(around.left, around.top),
        point(whole.width - around.right, whole.height - around.bottom),
    )
}

/// The shadow, only around the window: GPUI paints one under the whole box too, and it would show
/// through a window that is not opaque.
fn shadow(whole: Size<Pixels>, around: Edges<Pixels>, strength: f32) -> AnyElement {
    let window = inner(whole, around);
    let ink = hsla(0., 0., 0., 0.18 * strength);
    // It ends before the room does: GPUI would cut it off there.
    let shadows = vec![
        BoxShadow::new(px(0.), px(2.), ink)
            .blur_radius(px(10.))
            .spread_radius(px(-1.)),
        BoxShadow::new(px(0.), px(1.), ink).blur_radius(px(3.)),
    ];
    div()
        .absolute()
        .size_full()
        .children(bands(whole, around).into_iter().map(|band| {
            let at = band.origin - window.origin;
            let caster = window.origin - band.origin;
            div()
                .absolute()
                .left(at.x)
                .top(at.y)
                .w(band.size.width)
                .h(band.size.height)
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .left(caster.x)
                        .top(caster.y)
                        .w(window.size.width)
                        .h(window.size.height)
                        .shadow(shadows.clone()),
                )
        }))
        .into_any_element()
}

/// The four strips of the surface around the window.
fn bands(whole: Size<Pixels>, around: Edges<Pixels>) -> Vec<Bounds<Pixels>> {
    let window = inner(whole, around);
    let across = |top, height| Bounds::new(point(px(0.), top), size(whole.width, height));
    let down =
        |left, width| Bounds::new(point(left, window.top()), size(width, window.size.height));
    [
        across(px(0.), around.top),
        across(window.bottom(), around.bottom),
        down(px(0.), around.left),
        down(window.right(), around.right),
    ]
    .into_iter()
    .filter(|band| band.size.width > px(0.) && band.size.height > px(0.))
    .collect()
}

/// Where the pointer says that one can take the edge. The press itself is the backdrop's.
fn cursors(window: Bounds<Pixels>, origin: Point<Pixels>, tiling: &Tiling) -> Vec<AnyElement> {
    let band = REACH * 2.;
    let outer = window.dilate(REACH);
    let (left, right) = (outer.left(), outer.right() - band);
    let (top, bottom) = (outer.top(), outer.bottom() - band);
    let along = size(outer.size.width, band);
    let down = size(band, outer.size.height);
    let corner = size(band, band);
    let Tiling {
        top: no_top,
        right: no_right,
        bottom: no_bottom,
        left: no_left,
    } = *tiling;
    // The corners come last: they are over the edges they end.
    [
        (ResizeEdge::Top, no_top, point(left, top), along),
        (ResizeEdge::Bottom, no_bottom, point(left, bottom), along),
        (ResizeEdge::Left, no_left, point(left, top), down),
        (ResizeEdge::Right, no_right, point(right, top), down),
        (
            ResizeEdge::TopLeft,
            no_top || no_left,
            point(left, top),
            corner,
        ),
        (
            ResizeEdge::TopRight,
            no_top || no_right,
            point(right, top),
            corner,
        ),
        (
            ResizeEdge::BottomLeft,
            no_bottom || no_left,
            point(left, bottom),
            corner,
        ),
        (
            ResizeEdge::BottomRight,
            no_bottom || no_right,
            point(right, bottom),
            corner,
        ),
    ]
    .into_iter()
    .filter(|(_, tiled, ..)| !tiled)
    .map(|(edge, _, at, size)| {
        let at = at - origin;
        div()
            .absolute()
            .left(at.x)
            .top(at.y)
            .w(size.width)
            .h(size.height)
            .cursor(cursor_for(edge))
            .into_any_element()
    })
    .collect()
}

fn cursor_for(edge: ResizeEdge) -> CursorStyle {
    match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
        ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    }
}

/// The edge of `window` that a press at `at` takes, near it and not anywhere in the shadow.
fn edge_at(at: Point<Pixels>, window: Bounds<Pixels>, tiling: &Tiling) -> Option<ResizeEdge> {
    if !window.dilate(REACH).contains(&at) {
        return None;
    }
    let near = |a: Pixels, b: Pixels| (a - b).abs() <= REACH;
    let top = !tiling.top && near(at.y, window.top());
    let right = !tiling.right && near(at.x, window.right());
    let bottom = !tiling.bottom && near(at.y, window.bottom());
    let left = !tiling.left && near(at.x, window.left());
    match (top, right, bottom, left) {
        (true, _, _, true) => Some(ResizeEdge::TopLeft),
        (true, true, _, _) => Some(ResizeEdge::TopRight),
        (_, _, true, true) => Some(ResizeEdge::BottomLeft),
        (_, true, true, _) => Some(ResizeEdge::BottomRight),
        (true, ..) => Some(ResizeEdge::Top),
        (_, _, true, _) => Some(ResizeEdge::Bottom),
        (_, _, _, true) => Some(ResizeEdge::Left),
        (_, true, ..) => Some(ResizeEdge::Right),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHOLE: Size<Pixels> = Size {
        width: px(300.),
        height: px(200.),
    };

    fn free() -> Tiling {
        Tiling::default()
    }

    #[test]
    fn the_shadow_stays_out_of_the_window() {
        let around = insets(px(20.), &free());
        let window = inner(WHOLE, around);
        let area = |size: Size<Pixels>| size.width.as_f32() * size.height.as_f32();
        let bands = bands(WHOLE, around);
        assert!(bands.iter().all(|band| !band.intersects(&window)));
        let covered: f32 = bands.iter().map(|band| area(band.size)).sum();
        assert_eq!(covered, area(WHOLE) - area(window.size));
    }

    #[test]
    fn a_press_takes_the_edge_it_is_near() {
        use ResizeEdge as E;
        let half = Tiling {
            top: true,
            bottom: true,
            left: true,
            right: false,
        };
        // The window is from 20, 20 to 280, 180; a tiled side of it is the surface's.
        for (x, y, tiling, edge) in [
            (20., 100., free(), Some(E::Left)),
            (16., 100., free(), Some(E::Left)),
            (24., 100., free(), Some(E::Left)),
            (280., 100., free(), Some(E::Right)),
            (150., 20., free(), Some(E::Top)),
            (150., 180., free(), Some(E::Bottom)),
            (21., 21., free(), Some(E::TopLeft)),
            (279., 21., free(), Some(E::TopRight)),
            (21., 179., free(), Some(E::BottomLeft)),
            (279., 179., free(), Some(E::BottomRight)),
            // In the window, and out in its shadow.
            (150., 100., free(), None),
            (25., 100., free(), None),
            (5., 100., free(), None),
            (20., 5., free(), None),
            // Half of the screen: only one side is free.
            (280., 100., half, Some(E::Right)),
            (280., 0., half, Some(E::Right)),
            (0., 100., half, None),
            (150., 0., half, None),
        ] {
            let window = inner(WHOLE, insets(px(20.), &tiling));
            let taken = edge_at(point(px(x), px(y)), window, &tiling);
            assert_eq!(taken, edge, "at {x}, {y} of {tiling:?}");
        }
    }
}
