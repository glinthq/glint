//! ⌘+ / ⌘− / ⌘0 through the real keymap zoom the whole window (GPUI's window zoom, patched in
//! `vendor/gpui-pre`).

extern crate gpui_kit as gpui;

use gpui_kit::{Modifiers, Pixels, TestAppContext, point, px};

use crate::common::*;

/// The keys as a keyboard sends them (⇧⌘= arrives as `cmd-+`), and the pointer as the platform
/// does: in points, which the window divides by its zoom as it does its size.
#[gpui_kit::test]
fn zoom_keys_zoom_the_window(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (_workspace, cx) = window(Some(project.root()), options(), cx);
    let full = cx.update(|window, _| window.viewport_size());
    let rows = [
        ("cmd-=", 1, 1.2_f32),
        ("cmd-+", 1, 1.44),
        ("cmd--", 1, 1.2),
        ("cmd-0", 1, 1.),
        ("cmd-_", 1, 1. / 1.2),
        ("cmd-0", 1, 1.),
        // Eight steps from 100%, and a key more is no step to take back.
        ("cmd-=", 20, 1.2_f32.powi(8)),
        ("cmd--", 8, 1.),
        // GPUI draws no smaller than a quarter.
        ("cmd--", 40, 0.25),
        ("cmd-=", 8, 1.),
    ];
    for (key, times, zoom) in rows {
        for _ in 0..times {
            keys(key, cx);
        }
        let at = point(px(240.), px(120.));
        cx.simulate_mouse_move(at, None, Modifiers::none());
        cx.update(|window, _| {
            let near = |a: Pixels, b: Pixels| (a - b).abs() < px(0.1);
            assert!((window.zoom() - zoom).abs() < 1e-3, "{times} × {key}");
            let size = window.viewport_size();
            assert!(near(size.width, full.width / zoom), "{times} × {key}");
            assert!(near(size.height, full.height / zoom), "{times} × {key}");
            let pointer = window.mouse_position();
            assert!(near(pointer.x, at.x / zoom), "{times} × {key}");
            assert!(near(pointer.y, at.y / zoom), "{times} × {key}");
        });
    }
    // The info bar says how much, and a click there takes it back.
    keys("cmd-= cmd-=", cx);
    assert_eq!(cx.update(|_, cx| glint_app::zoom::percent(cx)), 144);
    frame(cx);
    let percent = cx.debug_bounds("info-zoom").expect("the zoom");
    // The platform's points again, as the pointer above.
    let at = percent.center().map(|length| length * 1.44);
    cx.simulate_click(at, Modifiers::none());
    assert_eq!(cx.update(|window, _| window.zoom()), 1.);
}
