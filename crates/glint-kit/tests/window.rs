//! What the kit gives a window beside its components: the theme for what gpui-base draws, the size
//! of a rem, and places that scroll.

use std::cell::Cell;
use std::rc::Rc;

use glint_kit::dialog::DIALOG_PAD;
use glint_kit::scroll_area::{ScrollArea, ScrollBar};
use glint_kit::table::{Table, TableBody, TableCell, TableRow};
use glint_theme::{Appearance, theme};
use gpui_kit::base::Theme as BaseTheme;
use gpui_kit::{
    InteractiveElement as _, IntoElement as _, ParentElement as _, Pixels, ScrollDelta,
    ScrollEvent, Styled as _, TestAppContext, VisualTestContext, blue, div, point, px, red, size,
};

use crate::support::show;

/// gpui-base draws the fields, the text one can select and the bars: they follow the theme from the
/// start and through every change of it, with nobody told to do it.
#[gpui_kit::test]
fn what_gpui_base_draws_follows_the_theme(cx: &mut TestAppContext) {
    let cx = show(cx, |_, _| div().into_any_element());
    let same = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let (base, t) = (BaseTheme::global(cx), theme(cx));
            let colors = &base.tokens.colors;
            assert_eq!(colors.foreground, t.text.primary);
            assert_eq!(colors.selection, t.editor.selection);
            assert_eq!(colors.muted_foreground, t.text.muted);
            assert_eq!(base.tokens.typography.sans, t.font.ui_family);
            assert_eq!(base.tokens.typography.mono, t.font.code_family);
            t.appearance
        })
    };
    let first = same(cx);
    cx.update(|_, cx| {
        let other = match first {
            Appearance::Dark => glint_theme::Theme::light(),
            Appearance::Light => glint_theme::Theme::dark(),
        };
        glint_theme::set_theme(other, cx);
    });
    cx.run_until_parked();
    assert_ne!(same(cx), first);
}

fn wheel(by: f32, across: f32, over: &'static str, cx: &mut VisualTestContext) {
    let position = cx.debug_bounds(over).expect(over).center();
    cx.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(across), px(by))),
        ..Default::default()
    });
    cx.run_until_parked();
}

fn top(name: &'static str, cx: &mut VisualTestContext) -> Pixels {
    cx.debug_bounds(name).expect(name).top()
}

/// The place is as high as what is in it, up to the height it is given; the rest scrolls, and stops
/// at its end.
#[gpui_kit::test]
fn a_scroll_area_is_as_high_as_what_is_in_it_until_it_scrolls(cx: &mut TestAppContext) {
    let cx = show(cx, |_, _| {
        let area = |id: &'static str, inside: &'static str, high: f32| {
            div().flex().flex_col().max_h(px(100.)).child(
                ScrollArea::new(id).debug_selector(move || id.into()).child(
                    div()
                        .debug_selector(move || inside.into())
                        .p(DIALOG_PAD)
                        .h(px(high)),
                ),
            )
        };
        div()
            .w(px(200.))
            .child(area("short", "in short", 60.))
            .child(area("long", "in long", 300.))
            .into_any_element()
    });
    let mut high = |name| cx.debug_bounds(name).expect(name).size;
    assert_eq!(high("short"), size(px(200.), px(60.)));
    assert_eq!(high("long"), size(px(200.), px(100.)));

    let start = top("in long", cx);
    wheel(-50., 0., "long", cx);
    assert_eq!(top("in long", cx), start - px(50.));
    wheel(-900., 0., "long", cx);
    assert_eq!(top("in long", cx), start - px(200.));
}

/// The keys of a browser scroll a place that Tab comes to, and only while it has the keyboard.
#[gpui_kit::test]
fn the_keys_scroll_a_place_that_has_the_keyboard(cx: &mut TestAppContext) {
    let cx = show(cx, |_, _| {
        ScrollArea::new("area")
            .bar(ScrollBar::horizontal())
            .focusable(true)
            .w(px(200.))
            .h(px(100.))
            .child(
                div()
                    .debug_selector(|| "inside".into())
                    .w(px(400.))
                    .h(px(300.)),
            )
            .into_any_element()
    });
    let at = |cx: &mut VisualTestContext| {
        let origin = cx.debug_bounds("inside").expect("inside").origin;
        (origin.x, origin.y)
    };
    let (x, y) = at(cx);
    cx.simulate_keystrokes("down");
    assert_eq!(at(cx), (x, y), "it has no keyboard yet");
    cx.update(|window, cx| window.focus_next(cx));
    for (key, right, down) in [
        ("down", 0., 40.),
        ("pagedown", 0., 140.),
        ("end", 0., 200.),
        ("pageup", 0., 100.),
        ("right", 40., 100.),
        ("up", 40., 60.),
        ("left", 0., 60.),
        ("home", 0., 0.),
        ("up", 0., 0.),
    ] {
        cx.simulate_keystrokes(key);
        assert_eq!(at(cx), (x - px(right), y - px(down)), "{key}");
    }
}

/// A table wider than its place goes to the side with a wheel that turns there, and leaves the wheel
/// that turns down to the page.
#[gpui_kit::test]
fn a_wide_table_scrolls_to_the_side_only(cx: &mut TestAppContext) {
    let cx = show(cx, |_, _| {
        ScrollArea::new("page")
            .w(px(200.))
            .h(px(60.))
            .child(
                Table::new("table")
                    .min_w(px(300.))
                    .body(TableBody::new("rows").rows((0..5usize).map(|row| {
                        TableRow::new(("row", row), row + 1).child(
                            TableCell::new(1)
                                .debug_selector(move || format!("cell-{row}"))
                                .child("Words"),
                        )
                    }))),
            )
            .into_any_element()
    });
    let first = cx.debug_bounds("cell-0").expect("a cell");
    assert_eq!(first.size.width, px(300.));
    wheel(0., -40., "cell-0", cx);
    let aside = cx.debug_bounds("cell-0").expect("a cell").origin;
    assert_eq!(aside, first.origin - point(px(40.), px(0.)));
    cx.simulate_event(ScrollEvent {
        position: point(px(50.), px(30.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(-20.))),
        ..Default::default()
    });
    cx.run_until_parked();
    let down = cx.debug_bounds("cell-0").expect("a cell").origin;
    assert_eq!(down, aside - point(px(0.), px(20.)));
}

/// A place shows what is in it up to its own edges and not a pixel past them, at every zoom and
/// wherever it is: GPUI used to cut a pixel later there (vendor/README.md, "Clip edges").
#[gpui_kit::test]
fn what_is_cut_ends_at_the_edges_of_its_place(cx: &mut TestAppContext) {
    let at = Rc::new(Cell::new(0_u16));
    let cx = show(cx, {
        let at = at.clone();
        move |_, _| {
            let at = f32::from(at.get());
            div()
                .pt(px(at))
                .pl(px(2. * at))
                .child(
                    div()
                        .relative()
                        .overflow_hidden()
                        .w(px(100. + at))
                        .h(px(200. + at))
                        .bg(blue())
                        .child(
                            div()
                                .absolute()
                                .top(px(-50.))
                                .left(px(-50.))
                                .size(px(900.))
                                .bg(red()),
                        ),
                )
                .into_any_element()
        }
    });
    for zoom in [1., 1.2, 1.44, 1.728] {
        cx.update(|window, cx| window.set_zoom(zoom, cx));
        for step in 0..100 {
            at.set(step);
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
            let quads = cx.update(|window, _| window.painted_quads());
            let of = |color| {
                let quad = quads
                    .iter()
                    .find(|quad| quad.background.as_solid() == Some(color))
                    .expect("both are painted");
                quad.bounds.intersect(&quad.content_mask.bounds)
            };
            assert_eq!(of(red()), of(blue()), "step {step} at {zoom}");
        }
    }
}
