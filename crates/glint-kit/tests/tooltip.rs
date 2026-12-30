//! `tooltip`: what it says can be read on its fill, it stands where shadcn's does, and it is gone
//! when a button of the mouse is pressed.

use std::time::Duration;

use glint_kit::context_menu::ContextMenuExt as _;
use glint_kit::menu::PopupMenuItem;
use glint_kit::tooltip::{Tooltip, TooltipContent, TooltipTrigger as _, arrow};
use glint_theme::Theme;
use gpui_kit::base::Placement;
use gpui_kit::{
    Bounds, Hsla, InteractiveElement as _, IntoElement as _, Modifiers, MouseButton,
    ParentElement as _, Pixels, Rgba, Styled as _, TestAppContext, VisualTestContext, div, point,
    px, size,
};

use crate::shadcn::{nova, place_of};
use crate::support::show;

/// Half a pixel, as for every box.
const NEAR: f32 = 0.501;

/// The contrast of WCAG 2.1.
fn contrast(a: Hsla, b: Hsla) -> f32 {
    let light = |color: Hsla| {
        let color = Rgba::from(color);
        let linear = |channel: f32| {
            if channel <= 0.04045 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[gpui_kit::test]
fn what_it_says_reads(cx: &mut TestAppContext) {
    let window = show(cx, |_, _| {
        div()
            .flex()
            .child(
                TooltipContent::new()
                    .debug_selector(|| "tooltip".into())
                    .child(crate::cases::ink("words")),
            )
            .into_any_element()
    });
    for (look, mut theme) in [("dark", Theme::dark()), ("light", Theme::light())] {
        theme.motion.animations = false;
        window.update(|window, cx| {
            glint_theme::set_theme(theme, cx);
            window.refresh();
        });
        window.run_until_parked();
        let words = window.debug_bounds("words").expect("the words");
        let surface = window.debug_bounds("tooltip").expect("the tooltip");
        let painted = |place: Bounds<Pixels>, window: &mut VisualTestContext| {
            window.update(|window, _| {
                let place = place.scale(window.scale_factor());
                window
                    .painted_quads()
                    .iter()
                    .filter(|quad| {
                        let off = quad.bounds.origin - place.origin;
                        off.x.as_f32().abs() < 1.
                            && off.y.as_f32().abs() < 1.
                            && (quad.bounds.size.width - place.size.width).as_f32().abs() < 1.
                    })
                    .find_map(|quad| quad.background.as_solid().filter(|fill| fill.a == 1.))
                    .expect("a fill")
            })
        };
        let (words, fill) = (painted(words, window), painted(surface, window));
        let contrast = contrast(words, fill);
        assert!(contrast >= 4.5, "{look}: the contrast is {contrast:.2}");
    }
}

const SIDES: [(&str, Placement); 4] = [
    ("tooltip", Placement::Top),
    ("tooltip/bottom", Placement::Bottom),
    ("tooltip/left", Placement::Left),
    ("tooltip/right", Placement::Right),
];

fn measured(part: &serde_json::Value) -> Bounds<Pixels> {
    let [x, y, width, height] = place_of(part).map(|n| {
        // At most a few hundred pixels, in quarters.
        #[allow(clippy::cast_possible_truncation)]
        let n = n as f32;
        px(n)
    });
    Bounds::new(point(x, y), size(width, height))
}

fn near(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    let near = |a: Pixels, b: Pixels| (a - b).abs() <= px(NEAR);
    near(a.left(), b.left())
        && near(a.top(), b.top())
        && near(a.right(), b.right())
        && near(a.bottom(), b.bottom())
}

/// The arrow is a path, of which GPUI's test window says nothing: its box is compared.
#[test]
fn the_arrow_is_the_originals() {
    let nova = nova();
    for (case, side) in SIDES {
        let parts = &nova["cases"][case]["dark"];
        let towards = measured(&parts["trigger"]).center();
        let drawn = arrow(side, measured(&parts["content"]), towards);
        let wanted = measured(&parts["arrow"]);
        assert!(
            near(drawn, wanted),
            "{case}: {drawn:?}, and shadcn's {wanted:?}"
        );
    }
}

/// Rests the pointer on `selector` until its tooltip shows.
fn rest_on(window: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    let trigger = window.debug_bounds(selector).expect(selector);
    window.simulate_mouse_move(trigger.center(), None, Modifiers::default());
    window.executor().advance_clock(Duration::from_millis(600));
    window.run_until_parked();
    window.update(|window, _| window.refresh());
    window.run_until_parked();
    trigger
}

#[gpui_kit::test]
fn it_stands_as_shadcns(cx: &mut TestAppContext) {
    let nova = nova();
    let window = show(cx, |_, _| {
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(60.))
            .p(px(120.))
            .children(SIDES.map(|(case, side)| {
                div()
                    .id(case)
                    .debug_selector(|| case.into())
                    .w(px(100.))
                    .h(px(28.))
                    .tip(move |_, _| {
                        Tooltip::element(|_, _| {
                            div()
                                .debug_selector(|| "words".into())
                                .w(px(40.))
                                .h(px(14.))
                        })
                        .side(side)
                    })
            }))
            .into_any_element()
    });
    window.simulate_resize(size(px(600.), px(600.)));
    window.simulate_scale_factor_change(4.);
    window.update(|_, cx| {
        let mut theme = Theme::dark();
        theme.motion.animations = false;
        glint_theme::set_theme(theme, cx);
    });
    window.run_until_parked();
    for (case, _) in SIDES {
        let trigger = rest_on(window, case);
        let words = window.debug_bounds("words").expect("a tooltip");
        let parts = &nova["cases"][case]["dark"];
        let wanted = measured(&parts["content-text"]) - measured(&parts["trigger"]).origin;
        let drawn = words - trigger.origin;
        assert!(
            near(drawn, wanted),
            "{case}: {drawn:?}, and shadcn's {wanted:?}"
        );
    }
}

/// The right button too: no tooltip stays over the menu that it opens.
#[gpui_kit::test]
fn a_context_menu_hides_it(cx: &mut TestAppContext) {
    let window = show(cx, |_, _| {
        div()
            .p(px(100.))
            .child(
                div()
                    .id("trigger")
                    .debug_selector(|| "trigger".into())
                    .size(px(28.))
                    .tip(|_, _| {
                        Tooltip::element(|_, _| {
                            div()
                                .debug_selector(|| "words".into())
                                .child("What it does")
                        })
                    })
                    .context_menu(|menu, _, _| menu.item(PopupMenuItem::new("Copy"))),
            )
            .into_any_element()
    });
    let trigger = rest_on(window, "trigger");
    assert!(window.debug_bounds("words").is_some(), "the tooltip shows");
    window.simulate_mouse_down(trigger.center(), MouseButton::Right, Modifiers::default());
    window.simulate_mouse_up(trigger.center(), MouseButton::Right, Modifiers::default());
    window.run_until_parked();
    assert!(
        window.debug_bounds("menu-content 0").is_some(),
        "the menu is open"
    );
    assert!(
        window.debug_bounds("words").is_none(),
        "the tooltip is gone"
    );
    window.executor().advance_clock(Duration::from_secs(2));
    window.run_until_parked();
    assert!(window.debug_bounds("words").is_none(), "and stays gone");
}
