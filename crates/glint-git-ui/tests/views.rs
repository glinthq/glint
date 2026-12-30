//! The diff view in a headless window: its hunks and their keys, long lines, its two sides.

extern crate gpui_kit as gpui;

use crate::common;

use std::path::Path;

use common::*;
use glint_editor::{Editor, EditorOptions, SoftWrap};
use glint_git_ui::diff::{DiffEvent, DiffView, HunkActions};
use gpui_kit::{Entity, TestAppContext};

/// F7 goes round the changes and ⇧F7 back, and the stage key gives the patch of the one that is
/// current. The app then makes the diff again without it, and the next change is current, until
/// none is left. The layout chosen is told, for the app to remember.
#[gpui_kit::test]
fn the_keys_go_round_the_hunks_and_stage_one(cx: &mut TestAppContext) {
    let old: String = (0..60).map(|n| format!("l{n}\n")).collect();
    let staged = old.replace("l25\n", "L25\n");
    let new = staged.replace("l5\n", "L5\n").replace("l45\n", "L45\n");
    let (window, view) = open(cx, DiffView::new);
    let events = record::<_, DiffEvent>(cx, &view);
    let set = |old: &str, cx: &mut TestAppContext| {
        view.update(cx, |view, cx| {
            view.set_texts(old, &new, Some(Path::new("src/a.txt")), cx);
            view.set_hunk_actions(HunkActions::StageRevert, cx);
        });
        cx.update(|cx| {
            (
                view.read(cx).model().hunks().len(),
                view.read(cx).current_hunk(),
            )
        })
    };
    assert_eq!(set(&old, cx), (3, Some(0)));
    let current = |keys: &[&str], cx: &mut TestAppContext| {
        for key in keys {
            press(cx, window, key);
        }
        cx.update(|cx| view.read(cx).current_hunk())
    };
    assert_eq!(current(&["f7", "f7"], cx), Some(2));
    assert_eq!(current(&["f7"], cx), Some(0));
    assert_eq!(current(&["shift-f7"], cx), Some(2));
    assert_eq!(current(&["shift-f7"], cx), Some(1));

    current(&["cmd-k", "alt-cmd-s"], cx);
    let asked = events.borrow_mut().pop();
    let Some(DiffEvent::StageHunk { index: 1, patch }) = asked else {
        panic!("{asked:?}");
    };
    let file = "diff --git a/src/a.txt b/src/a.txt\n";
    assert!(
        patch.starts_with(file) && patch.contains("\n-l25\n+L25\n"),
        "{patch}"
    );
    assert_eq!(set(&staged, cx), (2, Some(1)));

    view.update(cx, |view, cx| view.set_side_by_side(true, cx));
    let told = events.borrow_mut().pop();
    assert_eq!(told, Some(DiffEvent::ModeChanged { side_by_side: true }));
    assert_eq!(set(&new, cx), (0, None));
}

/// A long line scrolls sideways (a trackpad's sideways swipe), its line
/// numbers staying put, until its end is in view and no further; back to
/// the start, and no further either.
#[gpui_kit::test]
fn a_long_line_scrolls_sideways(cx: &mut TestAppContext) {
    use gpui_kit::{AppContext as _, PlatformInput, ScrollDelta, ScrollEvent, point, px};
    let long = format!("let s = \"{}\";\n", "x".repeat(400));
    let (window, view) = open(cx, move |window, cx| {
        let mut diff = DiffView::new(window, cx);
        diff.set_texts(
            "fn a() {}\n",
            &format!("fn a() {{}}\n{long}"),
            Some(Path::new("a.rs")),
            cx,
        );
        diff
    });
    let swipe = |cx: &mut TestAppContext, dx: f32| {
        cx.update_window(window, |_, window, cx| {
            window.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position: point(px(450.), px(200.)),
                    delta: ScrollDelta::Pixels(point(px(dx), px(0.))),
                    ..Default::default()
                }),
                cx,
            );
            window.draw(cx).clear(cx);
        })
        .expect("window");
        cx.update(|cx| view.read(cx).sideways_scroll())
    };
    assert_eq!(cx.update(|cx| view.read(cx).sideways_scroll()), px(0.));
    let moved = swipe(cx, -300.);
    assert_eq!(moved, px(300.), "the code moved left");
    // As far as the end of the longest line, and no further.
    let end = swipe(cx, -100_000.);
    assert!(end > moved && end < px(100_000.), "{end:?}");
    assert_eq!(swipe(cx, -500.), end);
    assert_eq!(
        swipe(cx, 100_000.),
        px(0.),
        "back to the start, and no further"
    );
}

/// Side by side, the two texts scroll together, whichever side is moved: the row in the middle of
/// that side stands beside its counterpart, above a change and under it. Where a long line wraps,
/// the other side glides through all its rows as well, instead of waiting and then jumping.
#[gpui_kit::test]
fn the_sides_of_a_diff_scroll_together(cx: &mut TestAppContext) {
    let line = |n: usize| match n % 3 {
        0 => format!("let line_{n} = \"{}\";\n", "wrapped text ".repeat(30)),
        _ => format!("line {n}\n"),
    };
    let old: String = (0..120).map(line).collect();
    let new = old.replace("line 100\n", "line 100\nextra\n");
    for soft_wrap in [SoftWrap::Off, SoftWrap::Viewport] {
        let (old, new) = (old.clone(), new.clone());
        let (window, view) = open(cx, move |window, cx| {
            let mut diff = DiffView::new(window, cx);
            diff.set_texts(&old, &new, Some(Path::new("a.rs")), cx);
            diff.set_side_by_side(true, cx);
            let options = EditorOptions {
                soft_wrap,
                ..Default::default()
            };
            diff.set_editor_options(options, cx);
            diff
        });
        let (left, right) = cx.update(|cx| view.read(cx).editors()).expect("two sides");
        // Where the other side stands once `moved` was scrolled to `y`.
        let other = |moved: &Entity<Editor>, y: f32, cx: &mut TestAppContext| {
            moved.update(cx, |editor, cx| editor.set_scroll_position(0., y, cx));
            for _ in 0..2 {
                frame(cx, window);
                cx.run_until_parked();
            }
            let other = if *moved == left { &right } else { &left };
            cx.update(|cx| {
                let stays = moved.read(cx).scroll_position().1;
                assert!((stays - y).abs() < 1., "{soft_wrap:?}: {y} became {stays}");
                other.read(cx).scroll_position().1
            })
        };
        frame(cx, window);
        let (rows, height) = right.read_with(cx, |right, _| {
            (right.row_span(0) / right.line_height(), right.line_height())
        });
        assert_eq!(rows >= 2., soft_wrap == SoftWrap::Viewport, "{rows} rows");
        for step in 1..=20_u8 {
            let y = f32::from(step) * 7.;
            let left = other(&right, y, cx);
            assert!((left - y).abs() < 1., "{soft_wrap:?}: {left} beside {y}");
        }

        let middle_on = |row: usize, side: &Entity<Editor>, cx: &mut TestAppContext| {
            side.read_with(cx, |side, _| {
                side.row_top(row) - side.viewport_height() / 2.
            })
        };
        let y = middle_on(110, &right, cx);
        let above = other(&right, y, cx);
        assert!(
            (above - (y - height)).abs() < 1.,
            "{soft_wrap:?}: {above} beside {y}"
        );
        let y = middle_on(105, &left, cx);
        let under = other(&left, y, cx);
        assert!(
            (under - (y + height)).abs() < 1.,
            "{soft_wrap:?}: {under} beside {y}"
        );
    }
}
