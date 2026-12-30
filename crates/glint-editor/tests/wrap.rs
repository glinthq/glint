//! GPUI tests for soft wrap (`EditorOptions::soft_wrap`): screen rows of a long line,
//! caret motion by screen rows, Home / End on a screen row, clicks on continuation rows,
//! toggling at runtime and the row geometry the diff view's scroll sync uses.

extern crate gpui_kit as gpui;

use std::ops::Range;

use glint_editor::actions::*;
use glint_editor::display_map::compute_breaks;
use glint_editor::{Editor, SoftWrap};
use gpui_kit::{
    Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px, size,
};

use crate::common::{self, *};

/// 45 columns; at 12 columns it wraps at [`STARTS`].
const LONG: &str = "alpha beta gamma delta epsilon zeta eta theta";
const WIDTH: u32 = 12;
/// Where the screen rows of `LONG` start: "alpha beta ", "gamma delta ", "epsilon ", "zeta eta ",
/// "theta".
const STARTS: [usize; 5] = [0, 11, 23, 31, 40];

fn open<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
    wrap: SoftWrap,
) -> (Entity<Editor>, &'a mut VisualTestContext) {
    let (editor, cx) = common::open(cx, text, None);
    set_options(&editor, |options| options.soft_wrap = wrap, cx);
    (editor, cx)
}

fn selected(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Range<usize> {
    editor.read_with(cx, |editor, _| editor.selections().primary().range())
}

/// How many screen rows each of the first `count` lines takes.
fn spans(editor: &Entity<Editor>, count: usize, cx: &mut VisualTestContext) -> Vec<f32> {
    editor.read_with(cx, |editor, _| {
        let spans = (0..count).map(|row| editor.row_span(row) / editor.line_height());
        spans.collect()
    })
}

/// The screen row and the x that `offset` is drawn at, from the first character of the text.
fn drawn_at(editor: &Entity<Editor>, offset: usize, cx: &mut VisualTestContext) -> (f32, f32) {
    let first = over(editor, 0, cx);
    let at = over(editor, offset, cx) - first;
    let line_height = editor.read_with(cx, |editor, _| editor.line_height());
    (f32::from(at.y) / line_height, f32::from(at.x))
}

/// A long line is drawn a segment a row, from the line's own indent; the next line comes after
/// all of them, and there is nothing to scroll to sideways.
#[gpui::test]
fn a_long_line_is_drawn_in_indented_segments(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, LONG, SoftWrap::Off);
    let unwrapped = over(&editor, 0, cx);
    for indent in [0, 4] {
        put(&editor, &format!("{}{LONG}\nshort", " ".repeat(indent)), cx);
        let wrap = SoftWrap::Column(WIDTH + u32::try_from(indent).expect("small"));
        set_options(&editor, |options| options.soft_wrap = wrap, cx);
        assert_eq!(over(&editor, 0, cx), unwrapped, "indent {indent}");
        let (_, left) = drawn_at(&editor, indent, cx);
        for (row, start) in STARTS.into_iter().enumerate() {
            let (at, x) = drawn_at(&editor, indent + start, cx);
            assert_eq!(at, row as f32, "segment {row}, indent {indent}");
            assert!((x - left).abs() < 0.01, "segment {row}: {x}, not {left}");
        }
        let (short, _) = drawn_at(&editor, indent + LONG.len() + 1, cx);
        assert_eq!(short, 5., "indent {indent}");
        assert_eq!(spans(&editor, 2, cx), [5., 1.], "indent {indent}");
        keys("end end", cx);
        assert_eq!(
            editor.read_with(cx, |editor, _| editor.scroll_position()).0,
            0.
        );
    }
}

/// Up, Down, Home and End go by what is on the screen, and so does a page. The caret after End
/// is drawn at the end of its row, though the text there goes on in the next one.
#[gpui::test]
fn the_caret_moves_by_screen_rows(cx: &mut TestAppContext) {
    let text = format!("{LONG}\nshort\n{LONG}\n{LONG}");
    let (editor, cx) = open(cx, &text, SoftWrap::Column(WIDTH));
    // Ten rows in view: a page is nine of them.
    cx.simulate_resize(size(px(800.), px(220.)));
    frame(cx);
    let short = LONG.len() + 1;
    let third = short + "short\n".len();
    for (start, pressed, head_at, row) in [
        (0, "down", STARTS[1], 1.),
        (0, "down down down down", STARTS[4], 4.),
        (0, "down down down down down", short, 5.),
        (short, "up", STARTS[4], 4.),
        // The column is kept, on the screen.
        (3, "down", STARTS[1] + 3, 1.),
        (3, "down down", STARTS[2] + 3, 2.),
        // The end of the row, and the end of the shorter one below; then the line's.
        (2, "end", STARTS[1], 0.),
        (STARTS[1] + 2, "end", STARTS[2], 1.),
        (STARTS[1] + 2, "end down", STARTS[3], 2.),
        (2, "end end", LONG.len(), 4.),
        (LONG.len(), "home", STARTS[4], 4.),
        (LONG.len(), "home home", 0, 0.),
        // Five rows and one, then the fourth of the third line.
        (0, "pagedown", third + STARTS[3], 9.),
        (0, "pagedown pageup", 0, 0.),
    ] {
        select(&editor, start..start, cx);
        keys(pressed, cx);
        let caret = selected(&editor, cx);
        assert_eq!(caret, head_at..head_at, "{pressed} from {start}");
        editor.update(cx, |editor, cx| editor.scroll_to_row(0., cx));
        frame(cx);
        let (drawn, _) = drawn_at(&editor, head_at, cx);
        assert_eq!(drawn, row, "{pressed} from {start}");
    }
    // A caret put there by anything else is drawn where the text goes on.
    select(&editor, STARTS[1]..STARTS[1], cx);
    assert_eq!(drawn_at(&editor, STARTS[1], cx).0, 1.);
    select(&editor, STARTS[1] + 2..STARTS[1] + 2, cx);
    keys("shift-end", cx);
    assert_eq!(selected(&editor, cx), STARTS[1] + 2..STARTS[2]);
    run(SelectDown, cx);
    assert_eq!(selected(&editor, cx), STARTS[1] + 2..STARTS[3]);
}

#[gpui::test]
fn clicks_land_on_the_segment_under_the_pointer(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, &format!("{LONG}\nshort\n"), SoftWrap::Column(WIDTH));
    let far = point(px(600.), px(0.));
    let (first, second, last) = (
        over(&editor, 0, cx),
        over(&editor, STARTS[1] + 3, cx),
        over(&editor, STARTS[4], cx),
    );
    for (position, want, row) in [
        (second, STARTS[1] + 3, 1.),
        // Right of a row's end: the end of that row, and drawn there.
        (first + far, STARTS[1], 0.),
        (last + far, LONG.len(), 4.),
    ] {
        cx.simulate_click(position, Modifiers::none());
        frame(cx);
        assert_eq!(selected(&editor, cx), want..want);
        assert_eq!(drawn_at(&editor, want, cx).0, row);
    }
    // A drag from the first row into the third selects across the wrap.
    let (from, to) = (over(&editor, 1, cx), over(&editor, STARTS[2] + 2, cx));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    frame(cx);
    assert_eq!(selected(&editor, cx), 1..STARTS[2] + 2);
}

/// The lines wrap at the column, at the view's edge or at the nearer of the two, and again when
/// the setting or the view's width changes. The caret is on the screen each time.
#[gpui::test]
fn the_text_rewraps_and_keeps_the_caret_in_view(cx: &mut TestAppContext) {
    // 100 columns a line, in words of five, after one that no window has room for.
    let line = |words| format!("{}\n", "word ".repeat(words));
    let text = line(400) + &line(20).repeat(300);
    let (editor, cx) = open(cx, &text, SoftWrap::Off);
    cx.simulate_resize(size(px(1600.), px(700.)));
    let mut rows = Vec::new();
    for (wrap, width) in [
        (SoftWrap::Off, 1600.),
        (SoftWrap::Column(10), 1600.),
        (SoftWrap::Off, 300.),
        (SoftWrap::Viewport, 1600.),
        (SoftWrap::Viewport, 300.),
        (SoftWrap::Viewport, 1600.),
        (SoftWrap::Bounded(20), 1600.),
        (SoftWrap::Bounded(1000), 300.),
        (SoftWrap::Off, 1600.),
    ] {
        // From afar the caret comes to the middle of the view, where lines that grow above it
        // would push it out.
        for line in [1, 200] {
            editor.update(cx, |editor, cx| editor.go_to(line, 30, cx));
            frame(cx);
        }
        let caret = selected(&editor, cx);
        cx.simulate_resize(size(px(width), px(700.)));
        set_options(&editor, |options| options.soft_wrap = wrap, cx);
        frame(cx);
        rows.push(spans(&editor, 1, cx)[0]);
        let at = editor.read_with(cx, |editor, cx| editor.position_for_offset(caret.end, cx));
        let y = f32::from(at.expect("the caret is drawn").y);
        assert!((0. ..700.).contains(&y), "{wrap:?} at {width}: {y}");
        assert_eq!(selected(&editor, cx), caret);
    }
    let (wide, narrow) = (rows[3], rows[4]);
    assert!(1. < wide && wide < narrow, "{rows:?}");
    // Two words in ten columns, four in twenty.
    assert_eq!(rows, [1., 200., 1., wide, narrow, wide, 100., narrow, 1.]);
}

#[gpui::test]
fn edits_rewrap_the_edited_line(cx: &mut TestAppContext) {
    let text = format!("short\n{LONG}\nend\n");
    let (editor, cx) = open(cx, &text, SoftWrap::Column(WIDTH));
    assert_eq!(spans(&editor, 3, cx), [1., 5., 1.]);
    // Typing on the short line makes it wrap; the rows below move down.
    select(&editor, 5..5, cx);
    typed(" and some more words", cx);
    assert_eq!(spans(&editor, 3, cx), [3., 5., 1.]);
    let end = text.len() - 4 + " and some more words".len();
    assert_eq!(drawn_at(&editor, end, cx).0, 8.);
    // A newline before "zeta" splits the long line: its first three rows stay.
    let line = "short and some more words\n".len();
    select(&editor, line + STARTS[3]..line + STARTS[3], cx);
    run(Newline, cx);
    assert_eq!(spans(&editor, 4, cx), [3., 3., 2., 1.]);
    keys("cmd-z", cx);
    assert_eq!(spans(&editor, 3, cx), [3., 5., 1.]);
}

/// A line's place in pixels and back, with lines wrapped and folded: what the diff view's scroll
/// sync and the restored scroll of a tab go by.
#[gpui::test]
fn rows_and_pixels_stay_inverse(cx: &mut TestAppContext) {
    let text: String = (0..40)
        .map(|i| {
            let line = if i % 3 == 0 { LONG } else { "short" };
            format!("{line}\n")
        })
        .collect();
    let (editor, cx) = open(cx, &text, SoftWrap::Column(WIDTH));
    editor.update(cx, |editor, cx| editor.fold_rows(4, 8, cx));
    frame(cx);
    let mut top = editor.read_with(cx, |editor, _| editor.row_top(0));
    for row in (0..40).filter(|row| !(5..=8).contains(row)) {
        let span = editor.read_with(cx, |editor, _| {
            // The folded rows take no room.
            assert_eq!(editor.row_top(row), top, "row {row}");
            let span = editor.row_span(row);
            for part in [0., 0.25, 0.5, 0.75] {
                let at = editor.row_at(top + span * part);
                assert!((at - row as f32 - part).abs() < 1e-3, "{row} {part}: {at}");
            }
            span
        });
        if row < 25 {
            // Scrolled a quarter into the row, the view says so.
            let scrolled = row as f32 + 0.25;
            editor.update(cx, |editor, cx| editor.scroll_to_row(scrolled, cx));
            frame(cx);
            editor.read_with(cx, |editor, _| {
                assert!((editor.top_row() - scrolled).abs() < 1e-3, "row {row}");
                let y = editor.scroll_position().1;
                assert!((y - top - span * 0.25).abs() < 1e-2, "row {row}: {y}");
            });
        }
        top += span;
    }
}

#[gpui::test]
fn a_frame_drawn_before_the_edit_event_catches_up(cx: &mut TestAppContext) {
    let text = format!("{LONG}\n{LONG}\nend\n");
    let (editor, cx) = open(cx, &text, SoftWrap::Column(WIDTH));
    select(&editor, LONG.len() + 1..LONG.len() + 1, cx);
    // One update edits and draws: the frame runs before the edit's event arrives.
    cx.update(|window, cx| {
        use gpui_kit::test::TestWindowExt as _;
        editor.update(cx, |e, cx| e.handle_text_input("x\ny\nz ", cx));
        window.render_frame(cx);
        editor.update(cx, |e, cx| e.handle_text_input("and more words here", cx));
        window.render_frame(cx);
    });
    frame(cx);
    let text = common::text(&editor, cx);
    let rows = |line: &str| compute_breaks(line, 4, WIDTH as usize).breaks.len() + 1;
    let want: Vec<f32> = text.lines().take(5).map(|line| rows(line) as f32).collect();
    assert_eq!(spans(&editor, 5, cx), want, "{text:?}");
    keys("down down end home up", cx);
}
