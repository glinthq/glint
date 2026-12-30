//! `TerminalView` in a window of GPUI's test platform (no window server, no pixels): keys and
//! typed text, the clipboard, scrolling, the mouse, what the host hears, and degenerate sizes.

extern crate gpui_kit as gpui;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use glint_terminal::actions::{CopySelection, Paste, SelectAll};
use glint_terminal::{GridSize, Terminal, TerminalStyle, TerminalView, TerminalViewEvent};
use gpui_kit::{
    ClipboardItem, Entity, Focusable as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext,
    point, px, size,
};

/// A terminal without a program in the window in front, with the keyboard. The keys and the
/// Option key's meaning are those of macOS, whatever machine runs the tests.
fn open(cx: &mut TestAppContext) -> (Entity<TerminalView>, &mut VisualTestContext) {
    cx.update(|cx| {
        glint_theme::init(cx);
        glint_theme::set_platform(glint_theme::Platform::Mac, cx);
        glint_terminal::bind_default_keys(cx);
    });
    let (view, cx) = cx.add_window_view(|window, cx| {
        let terminal = Terminal::display_only(GridSize::new(40, 10), 1000);
        TerminalView::new(terminal, window, cx)
    });
    cx.update(|window, cx| {
        // Focus events are only delivered to active windows.
        window.activate_window();
        let handle = view.focus_handle(cx);
        window.focus(&handle, cx);
    });
    redraw(cx);
    (view, cx)
}

/// Draws a frame: the view knows its geometry only from one, and focus listeners run with it.
fn redraw(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn feed(view: &Entity<TerminalView>, cx: &mut VisualTestContext, bytes: &str) {
    view.update(cx, |view, cx| {
        view.terminal_mut().feed(bytes.as_bytes());
        cx.notify();
    });
    redraw(cx);
}

/// `count` lines, "row 0" and on, above the cursor: more than any test window is tall.
fn feed_rows(count: usize, view: &Entity<TerminalView>, cx: &mut VisualTestContext) {
    let rows: String = (0..count).map(|i| format!("row {i}\r\n")).collect();
    feed(view, cx, &rows);
}

fn written(view: &Entity<TerminalView>, cx: &mut VisualTestContext) -> String {
    let bytes = view.update(cx, |view, _| view.terminal_mut().take_written());
    String::from_utf8(bytes).expect("what is typed is UTF-8")
}

fn selected(view: &Entity<TerminalView>, cx: &mut VisualTestContext) -> Option<String> {
    view.update(cx, |view, _| view.terminal().selection_text())
}

/// Lines the view is scrolled up.
fn scrolled(view: &Entity<TerminalView>, cx: &mut VisualTestContext) -> usize {
    view.update(cx, |view, _| view.terminal().display_offset())
}

fn copied(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

/// Every event the host of the terminal hears, as it comes.
fn heard(
    view: &Entity<TerminalView>,
    cx: &mut VisualTestContext,
) -> Rc<RefCell<Vec<TerminalViewEvent>>> {
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(view, move |_, event: &TerminalViewEvent, _| {
            sink.borrow_mut().push(event.clone());
        })
        .detach();
    });
    events
}

/// A point inside a visible cell (left third, so rounding of the reported cell width cannot
/// move it into the neighbor for the small columns used here).
fn cell_center(
    view: &Entity<TerminalView>,
    cx: &mut VisualTestContext,
    row: usize,
    col: usize,
) -> Point<Pixels> {
    let (style, grid) = view.update(cx, |v, _| (v.style().clone(), v.terminal().size()));
    point(
        style.padding_x + px(grid.cell_width as f32) * (col as f32 + 0.3),
        style.padding_y + px(grid.cell_height as f32) * (row as f32 + 0.5),
    )
}

fn wheel(cx: &mut VisualTestContext, position: Point<Pixels>, lines: f32, modifiers: Modifiers) {
    cx.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Lines(point(0., lines)),
        modifiers,
        ..ScrollEvent::default()
    });
}

fn click(
    cx: &mut VisualTestContext,
    position: Point<Pixels>,
    click_count: usize,
    modifiers: Modifiers,
) {
    cx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers,
        click_count,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers,
        click_count,
    });
}

/// The bytes of each key are the table's in `input/keys.rs`: here they are on their way.
#[gpui::test]
fn what_is_typed_reaches_the_program(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    cx.simulate_keystrokes("ctrl-c up enter backspace tab shift-tab escape f5 alt-left");
    let sent = "\x03\x1b[A\r\x7f\t\x1b[Z\x1b\x1b[15~\x1bb";
    assert_eq!(written(&view, cx), sent);
    // The program asked for the other form of the arrows.
    feed(&view, cx, "\x1b[?1h");
    cx.simulate_keystrokes("up home");
    assert_eq!(written(&view, cx), "\x1bOA\x1bOH");
    // Text comes through the input method, and a shortcut of the window does not come.
    cx.simulate_input("ls -la жэ");
    assert_eq!(written(&view, cx), "ls -la жэ");
    cx.simulate_keystrokes("cmd-x");
    assert_eq!(written(&view, cx), "");

    let style = TerminalStyle {
        option_as_meta: true,
        ..TerminalStyle::default()
    };
    view.update(cx, |view, cx| view.set_style(style, cx));
    cx.simulate_keystrokes("alt-b alt-f alt-backspace ctrl-alt-x");
    assert_eq!(written(&view, cx), "\x1bb\x1bf\x1b\x7f\x1b\x18");
}

#[gpui::test]
fn the_history_scrolls_by_keys_and_wheel_and_typing_returns(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    feed_rows(300, &view, cx);
    let rows = view.update(cx, |view, _| usize::from(view.terminal().size().rows));
    let all = 301 - rows;
    for (keys, offset) in [
        ("shift-pageup", rows),
        ("alt-cmd-pageup", rows + 1),
        ("alt-cmd-pagedown", rows),
        ("cmd-home", all),
        ("shift-pagedown", all - rows),
        ("cmd-end", 0),
    ] {
        cx.simulate_keystrokes(keys);
        assert_eq!(scrolled(&view, cx), offset, "{keys}");
    }
    let at = cell_center(&view, cx, 1, 1);
    wheel(cx, at, 3., Modifiers::none());
    assert_eq!(scrolled(&view, cx), 3);
    wheel(cx, at, -1., Modifiers::none());
    assert_eq!(scrolled(&view, cx), 2);
    assert_eq!(written(&view, cx), "", "the program hears nothing of it");
    cx.simulate_input("x");
    assert_eq!(scrolled(&view, cx), 0);
    assert_eq!(written(&view, cx), "x");

    // In a program that fills the screen (vim, less) the wheel is arrow keys.
    feed(&view, cx, "\x1b[?1049h");
    wheel(cx, at, 2., Modifiers::none());
    wheel(cx, at, -1., Modifiers::none());
    assert_eq!(written(&view, cx), "\x1b[A\x1b[A\x1b[B");
    feed(&view, cx, "\x1b[?1049l");

    cx.simulate_keystrokes("cmd-k");
    let history = view.update(cx, |view, _| view.terminal().history_size());
    assert_eq!(history, 0);
}

#[gpui::test]
fn the_mouse_selects_text_words_and_lines_and_copies(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    feed(&view, cx, "alpha beta gamma\r\nnext");
    let (start, end) = (cell_center(&view, cx, 0, 6), cell_center(&view, cx, 1, 2));
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    assert_eq!(selected(&view, cx).as_deref(), Some("beta gamma\nne"));
    for (clicks, text) in [
        (2, Some("beta")),
        (3, Some("alpha beta gamma\n")),
        (1, None),
    ] {
        click(cx, start, clicks, Modifiers::none());
        assert_eq!(selected(&view, cx).as_deref(), text, "{clicks} clicks");
    }
    assert_eq!(copied(cx), None, "selecting copies nothing by itself");

    let style = TerminalStyle {
        copy_on_select: true,
        ..TerminalStyle::default()
    };
    view.update(cx, |view, cx| view.set_style(style, cx));
    redraw(cx);
    click(cx, start, 2, Modifiers::none());
    assert_eq!(copied(cx).as_deref(), Some("beta"));
    // Copy with nothing selected leaves the clipboard alone.
    click(cx, start, 1, Modifiers::none());
    cx.dispatch_action(CopySelection);
    assert_eq!(copied(cx).as_deref(), Some("beta"));
}

/// A title, a bell, output (a terminal chat counts as working while its program prints), and Ctrl+C
/// typed into the program: a host tells a program the person interrupted from one that failed by it
/// (a dev server's tab).
#[gpui::test]
fn the_host_hears_titles_bells_output_and_interrupts(cx: &mut TestAppContext) {
    use TerminalViewEvent::{Bell, Interrupted, Output, TitleChanged};
    let (view, cx) = open(cx);
    let events = heard(&view, cx);
    feed(&view, cx, "\x1b]0;build\x07\x07");
    assert_eq!(events.take(), [TitleChanged, Bell]);
    let title = view.update(cx, |view, _| view.title().map(str::to_owned));
    assert_eq!(title.as_deref(), Some("build"));
    view.update(cx, |view, cx| view.feed(b"hello", cx));
    cx.run_until_parked();
    assert_eq!(events.take(), [Output]);
    cx.simulate_keystrokes("a enter");
    assert_eq!(events.take(), [], "typing is no interrupt");
    cx.simulate_keystrokes("ctrl-c");
    assert_eq!(events.take(), [Interrupted]);
    assert_eq!(written(&view, cx), "a\r\x03");
}

#[gpui::test]
fn select_all_copy_and_bracketed_paste(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    feed(&view, cx, "hello\r\nworld");
    cx.dispatch_action(SelectAll);
    cx.dispatch_action(CopySelection);
    let copied = copied(cx);
    assert_eq!(copied.as_deref().map(str::trim_end), Some("hello\nworld"));

    cx.write_to_clipboard(ClipboardItem::new_string("echo 1\necho 2".into()));
    cx.dispatch_action(Paste);
    assert_eq!(written(&view, cx), "echo 1\recho 2");

    feed(&view, cx, "\x1b[?2004h");
    cx.dispatch_action(Paste);
    assert_eq!(written(&view, cx), "\x1b[200~echo 1\necho 2\x1b[201~");

    // The same through the default key bindings.
    cx.simulate_keystrokes("cmd-v");
    assert_eq!(written(&view, cx), "\x1b[200~echo 1\necho 2\x1b[201~");
}

#[gpui::test]
fn ime_composition_is_shown_then_committed(cx: &mut TestAppContext) {
    use gpui_kit::EntityInputHandler as _;

    let (view, cx) = open(cx);
    view.update_in(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "に", None, window, cx);
        assert_eq!(view.marked_text_range(window, cx), Some(0..1));
    });
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert!(written(&view, cx).is_empty(), "composition is not sent");
    view.update_in(cx, |view, window, cx| {
        view.replace_text_in_range(None, "日", window, cx);
        assert_eq!(view.marked_text_range(window, cx), None);
    });
    assert_eq!(written(&view, cx), "日");
}

#[gpui::test]
fn focus_reports_follow_window_focus(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    feed(&view, cx, "\x1b[?1004h");
    // Focus listeners fire when the next frame is drawn.
    cx.update(|window, cx| {
        window.blur(cx);
        window.refresh();
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        let handle = view.focus_handle(cx);
        window.focus(&handle, cx);
        window.refresh();
    });
    cx.run_until_parked();
    assert_eq!(written(&view, cx), "\x1b[O\x1b[I");
}

#[gpui::test]
fn mouse_reports_go_to_the_program_unless_shift_is_held(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    feed(&view, cx, "some text\r\n\x1b[?1000h\x1b[?1006h");
    let at = cell_center(&view, cx, 0, 2);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    assert_eq!(written(&view, cx), "\x1b[<0;3;1M\x1b[<0;3;1m");
    assert!(!view.update(cx, |v, _| v.terminal().has_selection()));

    wheel(cx, at, 1., Modifiers::none());
    assert_eq!(written(&view, cx), "\x1b[<64;3;1M");

    // Shift bypasses reporting and selects locally.
    let end = cell_center(&view, cx, 0, 6);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::shift());
    cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::shift());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::shift());
    assert!(written(&view, cx).is_empty());
    assert_eq!(selected(&view, cx).as_deref(), Some("me t"));
}

#[gpui::test]
fn tiny_window_does_not_collapse_the_grid(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    let before = view.update(cx, |v, _| v.terminal().size());
    assert!(before.cols > 10 && before.rows > 2, "{before:?}");
    feed(&view, cx, "prompt$ ");
    cx.simulate_resize(size(px(0.), px(0.)));
    redraw(cx);
    let after = view.update(cx, |v, _| v.terminal().size());
    assert_eq!(
        (after.cols, after.rows),
        (before.cols, before.rows),
        "a collapsed island must not reflow the shell to 2x1"
    );
    cx.simulate_resize(size(px(500.), px(300.)));
    redraw(cx);
    let resized = view.update(cx, |v, _| v.terminal().size());
    assert!(resized.cols > 10, "{resized:?}");
    assert!(
        view.update(cx, |v, _| v.terminal().snapshot().text())
            .contains("prompt$")
    );
}

#[gpui::test]
fn holding_a_drag_above_the_grid_keeps_scrolling(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    feed_rows(300, &view, cx);
    let inside = cell_center(&view, cx, 2, 2);
    cx.simulate_mouse_down(inside, MouseButton::Left, Modifiers::none());
    // Two rows above the grid, then hold still.
    let above = point(inside.x, px(-30.));
    cx.simulate_mouse_move(above, MouseButton::Left, Modifiers::none());
    cx.executor().advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
    let offset = scrolled(&view, cx);
    assert!(
        offset >= 5,
        "auto-scroll kept going while holding: {offset}"
    );
    cx.simulate_mouse_up(above, MouseButton::Left, Modifiers::none());
    cx.executor().advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
    assert_eq!(
        scrolled(&view, cx),
        offset,
        "auto-scroll stops with the drag"
    );
    let selected = selected(&view, cx);
    assert!(
        selected.is_some_and(|s| s.lines().count() > 5),
        "the selection grew with the scroll"
    );
}

/// An address in the text is a link: under the pointer it is underlined, with
/// ⌘ held the pointer says a click opens it, and ⌘-click asks for it to be
/// opened (the host opens it) instead of starting a selection. A plain click
/// still selects; text that is no address is no link.
#[gpui::test]
fn cmd_click_on_an_address_asks_to_open_it(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    feed(
        &view,
        cx,
        "- Local:  http://localhost:3000\r\n- Network: plain text\r\n",
    );
    let events = heard(&view, cx);
    let hover = |cx: &mut VisualTestContext, position: Point<Pixels>, modifiers: Modifiers| {
        cx.simulate_event(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers,
        });
        redraw(cx);
    };
    let hovered = |cx: &mut VisualTestContext| {
        view.update(cx, |v, _| v.hovered_link().map(|link| link.target.clone()))
    };

    // On the address: it is the link under the pointer.
    let on_url = cell_center(&view, cx, 0, 14);
    hover(cx, on_url, Modifiers::none());
    assert_eq!(hovered(cx).as_deref(), Some("http://localhost:3000"));
    // Off it: none.
    let on_text = cell_center(&view, cx, 1, 14);
    hover(cx, on_text, Modifiers::none());
    assert_eq!(hovered(cx), None);

    // A plain click selects as before, and opens nothing.
    click(cx, on_url, 1, Modifiers::none());
    assert_eq!(events.take(), []);

    // ⌘-click opens it, and starts no selection.
    hover(cx, on_url, Modifiers::command());
    click(cx, on_url, 1, Modifiers::command());
    let asked = TerminalViewEvent::OpenLink {
        target: "http://localhost:3000".into(),
        position: None,
    };
    assert_eq!(events.take(), [asked]);
    assert!(!view.update(cx, |v, _| v.terminal().has_selection()));
    // ⌘-click on plain text opens nothing.
    click(cx, on_text, 1, Modifiers::command());
    assert_eq!(events.take(), []);
}
