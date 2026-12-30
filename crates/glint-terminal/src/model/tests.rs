//! Model tests: feed escape sequences into a display-only terminal and assert the grid.

use std::time::{Duration, Instant};

use proptest::prelude::*;

use super::*;

fn term(cols: u16, rows: u16) -> Terminal {
    Terminal::display_only(GridSize::new(cols, rows), 100)
}

fn fed(cols: u16, rows: u16, bytes: &str) -> Terminal {
    let mut t = term(cols, rows);
    t.feed(bytes.as_bytes());
    t.sync();
    t
}

/// What is special about each cell of a row: `W` a wide character with `_` as its right half,
/// `^` the place a wide character left when it wrapped, `>` a cell the line wraps after.
fn marks(row: &[Cell]) -> String {
    let mark = |cell: &Cell| match cell.flags {
        CellFlags::EMPTY => '.',
        CellFlags::WIDE_CHAR => 'W',
        CellFlags::WIDE_CHAR_SPACER => '_',
        CellFlags::WRAPLINE => '>',
        flags if flags.contains(CellFlags::LEADING_WIDE_CHAR_SPACER) => '^',
        _ => '?',
    };
    let marks: String = row.iter().map(mark).collect();
    marks.trim_end_matches('.').to_owned()
}

#[test]
fn what_a_program_prints_reads_back_as_a_terminal_shows_it() {
    /// Columns, what is printed, the text and the marks of each row, and the cursor's cell.
    type Printed<'a> = (u16, &'a str, &'a [&'a str], &'a [&'a str], (usize, usize));
    #[rustfmt::skip]
    let rows: [Printed; 8] = [
        (20, "", &[], &[], (0, 0)),
        // CRLF is a new line. CR alone writes over the line, LF alone goes down in its column.
        (20, "one\r\ntwo\rTW\nx", &["one", "TWo", "  x"], &[], (2, 3)),
        (20, "a\tb", &["a       b"], &[], (0, 9)),
        (5, "abcdefgh\r\n\r\ni", &["abcde", "fgh", "", "i"], &["....>"], (3, 1)),
        (20, "héllo 日本 😀!", &["héllo 日本 😀!"], &["......W_W_.W_"], (0, 14)),
        (10, "日本\r\ne\u{301}!", &["日本", "e\u{301}!"], &["W_W_"], (1, 2)),
        // A wide character that does not fit goes to the next line as a whole.
        (5, "abcd日", &["abcd", "日"], &["....^", "W_"], (1, 2)),
        // The cursor waits on the last column.
        (5, "abcde", &["abcde"], &[], (0, 4)),
    ];
    for (cols, printed, text, marked, cursor) in rows {
        let whole = fed(cols, 4, printed);
        // As it comes from a slow program: byte by byte.
        let mut split = term(cols, 4);
        for byte in printed.as_bytes() {
            split.feed(std::slice::from_ref(byte));
        }
        split.sync();
        for t in [&whole, &split] {
            let s = t.snapshot();
            let row =
                |list: &[&str], at: usize| list.get(at).copied().unwrap_or_default().to_owned();
            for at in 0..4 {
                assert_eq!(s.row_text(at), row(text, at), "{printed:?}, row {at}");
                assert_eq!(marks(s.row(at)), row(marked, at), "{printed:?}, row {at}");
            }
            assert_eq!(s.text(), text.join("\n"), "{printed:?}");
            assert_eq!((s.cursor.row, s.cursor.col), cursor, "{printed:?}");
            assert!(s.cursor.visible, "{printed:?}");
        }
    }
}

#[test]
fn what_a_program_sets_reaches_the_snapshot() {
    use TermColor::{Ansi, Background as Bg, Foreground as Fg, Indexed};
    let (none, bold, dim) = (CellFlags::EMPTY, CellFlags::BOLD, CellFlags::DIM);
    let red = TermColor::Rgb(Rgb::new(255, 0, 0));
    #[rustfmt::skip]
    let rows = [
        ("", Fg, Bg, none, None),
        ("\x1b[31m", Ansi(1), Bg, none, None),
        ("\x1b[92m", Ansi(10), Bg, none, None),
        ("\x1b[44m", Fg, Ansi(4), none, None),
        ("\x1b[107m", Fg, Ansi(15), none, None),
        // The first 16 of the 256 colors are the theme's.
        ("\x1b[38;5;3m", Ansi(3), Bg, none, None),
        ("\x1b[38;5;15m", Ansi(15), Bg, none, None),
        ("\x1b[38;5;16;48;5;196m", Indexed(16), Indexed(196), none, None),
        ("\x1b[38;2;1;2;3m", TermColor::Rgb(Rgb::new(1, 2, 3)), Bg, none, None),
        ("\x1b[1m", Fg, Bg, bold, None),
        ("\x1b[2m", Fg, Bg, dim, None),
        ("\x1b[1;2m", Fg, Bg, bold | dim, None),
        ("\x1b[3m", Fg, Bg, CellFlags::ITALIC, None),
        ("\x1b[4m", Fg, Bg, CellFlags::UNDERLINE, None),
        ("\x1b[4:2m", Fg, Bg, CellFlags::DOUBLE_UNDERLINE, None),
        ("\x1b[4:3;58;2;255;0;0m", Fg, Bg, CellFlags::UNDERCURL, Some(red)),
        ("\x1b[4:4;58;5;2m", Fg, Bg, CellFlags::DOTTED_UNDERLINE, Some(Ansi(2))),
        ("\x1b[4:5m", Fg, Bg, CellFlags::DASHED_UNDERLINE, None),
        ("\x1b[7m", Fg, Bg, CellFlags::INVERSE, None),
        ("\x1b[8m", Fg, Bg, CellFlags::HIDDEN, None),
        ("\x1b[9m", Fg, Bg, CellFlags::STRIKEOUT, None),
        ("\x1b[1;3;31;44;9m\x1b[0m", Fg, Bg, none, None),
    ];
    for (set, fg, bg, flags, underline) in rows {
        let t = fed(4, 1, &format!("{set}x"));
        let cell = &t.snapshot().row(0)[0];
        let seen = (cell.fg, cell.bg, cell.flags, cell.underline_color());
        assert_eq!(seen, (fg, bg, flags, underline), "{set:?}");
    }

    for (set, shape, blinking) in [
        ("", CursorShape::Block, false),
        ("\x1b[1 q", CursorShape::Block, true),
        ("\x1b[3 q", CursorShape::Underline, true),
        ("\x1b[4 q", CursorShape::Underline, false),
        ("\x1b[5 q", CursorShape::Beam, true),
        ("\x1b[6 q", CursorShape::Beam, false),
        ("\x1b[6 q\x1b[?25l", CursorShape::Hidden, false),
    ] {
        let cursor = fed(4, 1, set).snapshot().cursor;
        assert_eq!(
            (cursor.shape, cursor.blinking),
            (shape, blinking),
            "{set:?}"
        );
    }

    let started = TermModes {
        show_cursor: true,
        alternate_scroll: true,
        line_wrap: true,
        ..TermModes::default()
    };
    type Change = fn(&mut TermModes);
    let modes: [(&str, Change); 14] = [
        ("", |_| {}),
        ("\x1b[?1h", |modes| modes.app_cursor = true),
        ("\x1b=", |modes| modes.app_keypad = true),
        ("\x1b[?7l", |modes| modes.line_wrap = false),
        ("\x1b[?25l", |modes| modes.show_cursor = false),
        ("\x1b[?1000h", |modes| modes.mouse_report_click = true),
        ("\x1b[?1002h", |modes| modes.mouse_drag = true),
        ("\x1b[?1003h", |modes| modes.mouse_motion = true),
        ("\x1b[?1004h", |modes| modes.focus_in_out = true),
        ("\x1b[?1005h", |modes| modes.utf8_mouse = true),
        ("\x1b[?1006h", |modes| modes.sgr_mouse = true),
        ("\x1b[?1007l", |modes| modes.alternate_scroll = false),
        ("\x1b[?1049h", |modes| modes.alt_screen = true),
        ("\x1b[?2004h", |modes| modes.bracketed_paste = true),
    ];
    for (set, change) in modes {
        let mut wanted = started;
        change(&mut wanted);
        let t = fed(4, 1, set);
        assert_eq!(t.snapshot().modes, wanted, "{set:?}");
        assert_eq!(t.modes(), wanted, "{set:?}");
    }
}

#[test]
fn scrolling_through_the_history() {
    let mut t = term(10, 3);
    for i in 0..10 {
        t.feed(format!("line{i}\r\n").as_bytes());
    }
    // The cursor stands under the last line, so it is seen only on the live screen.
    for (scroll, offset, first) in [
        (Scroll::Lines(0), 0, "line8"),
        (Scroll::Lines(2), 2, "line6"),
        (Scroll::Lines(-1), 1, "line7"),
        (Scroll::PageUp, 4, "line4"),
        (Scroll::Top, 8, "line0"),
        (Scroll::PageDown, 5, "line3"),
        (Scroll::Lines(i32::MAX), 8, "line0"),
        (Scroll::Lines(i32::MIN), 0, "line8"),
        (Scroll::PageUp, 3, "line5"),
        (Scroll::Bottom, 0, "line8"),
    ] {
        t.scroll(scroll);
        assert_eq!(t.display_offset(), offset, "{scroll:?}");
        let s = t.sync();
        assert_eq!(
            (s.display_offset, s.history_size),
            (offset, 8),
            "{scroll:?}"
        );
        assert_eq!(s.row_text(0), first, "{scroll:?}");
        assert_eq!(s.cursor.visible, offset == 0, "{scroll:?}");
    }

    // A place on the screen is a line of the history, and one outside the grid its edge.
    t.scroll(Scroll::Lines(5));
    assert_eq!(t.viewport_to_grid(0, 3), GridPoint::new(-5, 3));
    assert_eq!(t.viewport_to_grid(2, 99), GridPoint::new(-3, 9));

    // What is being read stays where it is while the program prints.
    t.feed(b"new1\r\nnew2\r\n");
    assert_eq!(t.sync().row_text(0), "line3");
    assert_eq!(t.display_offset(), 7);

    // Typing goes back to the live screen.
    t.input(&b"x"[..]);
    assert_eq!(t.display_offset(), 0);
    assert_eq!(t.sync().row_text(0), "new1");
    assert_eq!(t.take_written(), b"x");
}

#[test]
fn the_scrollback_setting_bounds_the_history() {
    for (scrollback, history, oldest) in [(0, 0, "99"), (5, 5, "94")] {
        let mut t = Terminal::display_only(GridSize::new(10, 2), scrollback);
        for i in 0..100 {
            t.feed(format!("{i}\r\n").as_bytes());
        }
        assert_eq!(t.history_size(), history);
        t.scroll(Scroll::Top);
        assert_eq!(t.sync().row_text(0), oldest);
        t.select_all();
        let all = t.selection_text().expect("text");
        assert_eq!(all.lines().next(), Some(oldest));
    }
}

#[test]
fn resize_keeps_content_and_reflows() {
    let mut t = fed(10, 3, "abcdefghij\r\nxy");
    assert!(t.resize(GridSize::new(5, 4)));
    let s = t.sync();
    assert_eq!((s.cols(), s.rows()), (5, 4));
    assert!(s.text().ends_with("fghij\nxy"), "{}", s.text());
    // The long line was re-wrapped, not cut: selecting everything joins it again.
    t.select_all();
    let all = t.selection_text().unwrap_or_default();
    assert_eq!(all.trim_end(), "abcdefghij\nxy");
    t.clear_selection();
    assert!(!t.resize(GridSize::new(5, 4)), "same size is a no-op");
    assert!(t.resize(GridSize::new(20, 3)));
    let s = t.sync();
    assert_eq!(s.cols(), 20);
    assert!(s.text().contains("abcdefghij"), "{}", s.text());
}

#[test]
fn a_selection_reads_as_the_text_it_covers() {
    use SelectionKind::{Block, Line, Simple, Word};
    use Side::{Left, Right};
    /// Columns, what is printed, the selection's kind, start and end, its text and the selected
    /// columns of the first two rows.
    type Selected<'a> = (
        u16,
        &'a str,
        SelectionKind,
        (i32, usize, Side),
        Option<(i32, usize, Side)>,
        Option<&'a str>,
        [Option<std::ops::Range<usize>>; 2],
    );
    let two = "hello world\r\nsecond line";
    #[rustfmt::skip]
    let rows: [Selected; 14] = [
        (20, two, Simple, (0, 0, Left), Some((0, 4, Right)), Some("hello"), [Some(0..5), None]),
        // A cell is taken in with the half of it that the pointer has crossed.
        (20, two, Simple, (0, 0, Right), Some((0, 4, Left)), Some("ell"), [Some(1..4), None]),
        (20, two, Simple, (1, 1, Right), Some((0, 6, Left)), Some("world\nse"), [Some(6..20), Some(0..2)]),
        (20, two, Simple, (0, 1, Left), None, None, [None, None]),
        (20, two, Word, (0, 7, Left), None, Some("world"), [Some(6..11), None]),
        (20, two, Line, (1, 3, Left), None, Some("second line\n"), [None, Some(0..20)]),
        (20, two, Block, (0, 1, Left), Some((1, 3, Right)), Some("ell\neco"), [Some(1..4), Some(1..4)]),
        // A line that wrapped is one line.
        (5, "abcdefgh", Simple, (0, 2, Left), Some((1, 1, Right)), Some("cdefg"), [Some(2..5), Some(0..2)]),
        // Points outside the grid are its edges.
        (10, "abc", Simple, (-50, 0, Left), Some((99, 99, Right)), Some("abc\n\n"), [Some(0..10), Some(0..10)]),
        (30, "a\tb\tc\r\n日本", Simple, (0, 0, Left), Some((1, 9, Right)), Some("a\tb\tc\n日本"), [Some(0..30), Some(0..10)]),
        // Half of a wide character copies it whole.
        (30, "日本", Simple, (0, 1, Left), Some((0, 2, Right)), Some("日本"), [Some(1..3), None]),
        // alacritty 0.26 adds the character of the line above to a line that ends where a
        // wide character wrapped, and panics on the oldest line of the history.
        (5, "abcd日", Simple, (0, 0, Left), Some((0, 4, Right)), Some("abcd日"), [Some(0..5), None]),
        (5, "xyz\r\nabcd日", Simple, (1, 0, Left), Some((1, 4, Right)), Some("abcd日"), [None, Some(0..5)]),
        (5, "xyz\r\nabcd日", Block, (0, 4, Left), Some((1, 4, Right)), Some("\n日"), [Some(4..5), Some(4..5)]),
    ];
    for (cols, printed, kind, start, end, text, columns) in rows {
        let mut t = fed(cols, 3, printed);
        t.start_selection(GridPoint::new(start.0, start.1), start.2, kind);
        if let Some((line, column, side)) = end {
            t.update_selection(GridPoint::new(line, column), side);
        }
        let case = format!("{kind:?} from {start:?} to {end:?} of {printed:?}");
        assert_eq!(t.selection_text().as_deref(), text, "{case}");
        assert_eq!(t.has_selection(), text.is_some(), "{case}");
        let s = t.sync();
        assert_eq!(
            [s.selection_columns(0), s.selection_columns(1)],
            columns,
            "{case}"
        );
        t.clear_selection();
        assert_eq!(
            (t.selection_text(), t.has_selection()),
            (None, false),
            "{case}"
        );
        assert_eq!(t.sync().selection, None, "{case}");
    }

    // All of it is the history too.
    let mut t = fed(10, 2, "one\r\ntwo\r\nthree");
    t.select_all();
    assert_eq!(t.selection_text().as_deref(), Some("one\ntwo\nthree"));
}

#[test]
fn title_bell_and_reset() {
    let mut t = fed(10, 2, "\x1b]0;my title\x07\x07");
    let events = t.pump_events();
    assert!(events.contains(&TerminalEvent::TitleChanged));
    assert!(events.contains(&TerminalEvent::Bell));
    assert_eq!(t.title(), Some("my title"));
    t.feed(b"\x1b]2;\x07");
    t.pump_events();
    assert_eq!(t.title(), None, "an empty title resets it");
}

#[test]
fn queries_are_answered_in_order() {
    let mut t = Terminal::display_only(GridSize::new(80, 24).with_cell_size(8, 19), 0);
    let mut ansi = [Rgb::default(); 16];
    ansi[1] = Rgb::from_hex(0xFF6467);
    ansi[2] = Rgb::from_hex(0x00BC7D);
    t.set_default_colors(DefaultColors {
        foreground: Rgb::from_hex(0xFAFAFA),
        background: Rgb::from_hex(0x171717),
        cursor: Rgb::from_hex(0x3377FF),
        ansi,
    });
    let queries = [
        ("ab\x1b[6n", "\x1b[1;3R"),
        ("\x1b]10;?\x1b\\", "\x1b]10;rgb:fafa/fafa/fafa\x1b\\"),
        ("\x1b]11;?\x07", "\x1b]11;rgb:1717/1717/1717\x07"),
        ("\x1b]12;?\x07", "\x1b]12;rgb:3333/7777/ffff\x07"),
        ("\x1b]4;1;?\x07", "\x1b]4;1;rgb:ffff/6464/6767\x07"),
        ("\x1b]4;196;?\x07", "\x1b]4;196;rgb:ffff/0000/0000\x07"),
        // A color the program has set itself.
        (
            "\x1b]4;2;rgb:01/02/03\x07\x1b]4;2;?\x07",
            "\x1b]4;2;rgb:0101/0202/0303\x07",
        ),
        ("\x1b[14t", "\x1b[4;456;640t"),
        ("\x1b[18t", "\x1b[8;24;80t"),
        ("\x1b[c", "\x1b[?6c"),
    ];
    for (query, _) in queries {
        t.feed(query.as_bytes());
    }
    assert_eq!(t.pump_events(), [], "an answer is no event of the window");
    let written = String::from_utf8(t.take_written()).expect("utf8");
    assert_eq!(written, queries.map(|(_, answer)| answer).concat());
}

#[test]
fn osc52_copy_surfaces_and_paste_requests_are_refused() {
    // "aGk=" is base64 for "hi".
    let mut t = fed(10, 1, "\x1b]52;c;aGk=\x07\x1b]52;c;?\x07");
    let events = t.pump_events();
    assert!(
        events.contains(&TerminalEvent::ClipboardStore("hi".into())),
        "{events:?}"
    );
    assert!(
        t.take_written().is_empty(),
        "clipboard reads are not answered"
    );
}

#[test]
fn focus_reports_only_when_requested() {
    let mut t = term(10, 2);
    t.set_focused(true);
    assert!(t.take_written().is_empty());
    t.feed(b"\x1b[?1004h");
    t.set_focused(false);
    t.set_focused(false);
    t.set_focused(true);
    assert_eq!(t.take_written(), b"\x1b[O\x1b[I");
}

#[test]
fn clear_keeps_the_prompt_line_and_drops_the_rest() {
    let lines: String = (0..8).map(|i| format!("l{i}\r\n")).collect();
    for (printed, left, cursor) in [
        (format!("{lines}$ ls"), "$ ls", (0, 4)),
        ("$ ".to_owned(), "$", (0, 2)),
        (format!("{lines}$ \r\nbelow\x1b[A"), "$\nbelow", (0, 5)),
        // The screen of a program that fills it is the program's.
        ("\x1b[?1049h\x1b[2;1Hfull".to_owned(), "\nfull", (1, 4)),
    ] {
        let mut t = fed(10, 4, &printed);
        t.scroll(Scroll::Top);
        t.select_all();
        t.clear();
        assert!(!t.has_selection(), "{printed:?}");
        let s = t.sync();
        assert_eq!((s.history_size, s.display_offset), (0, 0), "{printed:?}");
        assert_eq!(s.text(), left, "{printed:?}");
        assert_eq!((s.cursor.row, s.cursor.col), cursor, "{printed:?}");
    }
}

#[test]
fn an_update_that_never_ends_is_shown() {
    let before = Instant::now();
    let mut t = term(10, 2);
    t.feed(b"\x1b[?2026hhalf");
    assert_eq!(t.sync_at(before).text(), "", "a program is drawing");
    // When the terminal is asked again, not a hang guard: it gives a program 150 ms.
    let later = Instant::now() + Duration::from_secs(1);
    assert_eq!(t.sync_at(later).text(), "half");
}

/// Measures `sync()` for a large, fully colored grid. Reported in the crate summary.
///
/// Budget (`cargo perf-test`): at most 20 ms an unchanged sync on average.
#[glint_perf_macros::perf]
fn sync_cost_for_a_large_grid() {
    let (cols, rows) = (200u16, 60u16);
    let mut t = term(cols, rows);
    let mut out = String::new();
    for r in 0..rows {
        for c in 0..cols {
            out.push_str(&format!(
                "\x1b[38;5;{}m{}",
                (r as usize + c as usize) % 256,
                (b'a' + (c % 26) as u8) as char
            ));
        }
        if r + 1 < rows {
            out.push_str("\r\n");
        }
    }
    t.feed(out.as_bytes());
    t.sync();
    let iterations = 50;
    for _ in 0..iterations {
        t.sync();
    }
    let started = Instant::now();
    for i in 0..iterations {
        // Change one cell per row so every row is rewritten.
        t.feed(format!("\x1b[H\x1b[{}m", 31 + i % 7).as_bytes());
        for r in 0..rows {
            t.feed(format!("\x1b[{};1HZ", r + 1).as_bytes());
        }
        t.sync();
    }
    let changed = started.elapsed() / iterations;
    eprintln!("sync {cols}x{rows}: all rows changed {changed:?}");
}

#[derive(Clone, Debug)]
enum Op {
    Feed(Vec<u8>),
    Resize(u16, u16),
    Scroll(Scroll),
    Select(SelectionKind, (i32, usize, Side), (i32, usize, Side)),
    SelectAll,
    Clear,
    ClearSelection,
    Focus(bool),
}

fn op() -> impl Strategy<Value = Op> {
    let text = prop_oneof![
        proptest::collection::vec(any::<u8>(), 0..64),
        "[a-z 日é\\r\\n\\t]{0,64}".prop_map(String::into_bytes),
        Just(b"\x1b[?1049h".to_vec()),
        Just(b"\x1b[?1049l".to_vec()),
        Just(b"\x1b[2J\x1b[3J".to_vec()),
        Just(b"\x1b[5;10r\x1b[10S".to_vec()),
        Just(b"\x1b[?2026h".to_vec()),
    ];
    let scroll = prop_oneof![
        (-50i32..50).prop_map(Scroll::Lines),
        Just(Scroll::PageUp),
        Just(Scroll::PageDown),
    ];
    let kind = prop_oneof![
        Just(SelectionKind::Simple),
        Just(SelectionKind::Block),
        Just(SelectionKind::Word),
        Just(SelectionKind::Line),
    ];
    let point = || {
        let side = prop_oneof![Just(Side::Left), Just(Side::Right)];
        (-40i32..20, 0usize..60, side)
    };
    prop_oneof![
        4 => text.prop_map(Op::Feed),
        1 => (0u16..50, 0u16..20).prop_map(|(c, r)| Op::Resize(c, r)),
        2 => scroll.prop_map(Op::Scroll),
        2 => (kind, point(), point()).prop_map(|(kind, from, to)| Op::Select(kind, from, to)),
        1 => Just(Op::SelectAll),
        1 => Just(Op::Clear),
        1 => Just(Op::ClearSelection),
        1 => any::<bool>().prop_map(Op::Focus),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    /// Any sequence of operations keeps the model consistent and never panics.
    #[test]
    fn operation_sequences_are_safe(ops in proptest::collection::vec(op(), 1..40)) {
        let mut t = Terminal::display_only(GridSize::new(12, 5), 50);
        for op in ops {
            match op {
                Op::Feed(bytes) => t.feed(&bytes),
                Op::Resize(c, r) => { t.resize(GridSize::new(c, r)); }
                Op::Scroll(scroll) => t.scroll(scroll),
                Op::Select(kind, from, to) => {
                    t.start_selection(GridPoint::new(from.0, from.1), from.2, kind);
                    t.update_selection(GridPoint::new(to.0, to.1), to.2);
                }
                Op::SelectAll => t.select_all(),
                Op::Clear => t.clear(),
                Op::ClearSelection => t.clear_selection(),
                Op::Focus(f) => t.set_focused(f),
            }
            t.pump_events();
            let _ = t.selection_text();
            let size = t.size();
            let s = t.sync();
            prop_assert_eq!(s.cols(), size.cols as usize);
            prop_assert_eq!(s.rows(), size.rows as usize);
            prop_assert!(s.display_offset <= s.history_size);
            prop_assert!(s.cursor.col < s.cols());
            if s.cursor.visible {
                prop_assert!(s.cursor.row < s.rows());
            }
            for row in 0..s.rows() {
                prop_assert_eq!(s.row(row).len(), s.cols());
                if let Some(r) = s.selection_columns(row) {
                    prop_assert!(r.start < r.end && r.end <= s.cols());
                }
            }
        }
    }
}

/// Two cases of `operation_sequences_are_safe` in which alacritty 0.26 panicked: a selection
/// over the oldest line of the history when a wide character wrapped after it, and a wide
/// character that does not fit a screen of two columns, after a scroll region that reaches
/// past the screen and a scroll in the history.
#[test]
fn wide_characters_on_a_narrow_screen_are_safe() {
    let mut t = Terminal::display_only(GridSize::new(12, 5), 50);
    t.feed("éééa日".as_bytes());
    t.resize(GridSize::new(5, 0));
    t.start_selection(GridPoint::new(0, 4), Side::Right, SelectionKind::Block);
    t.update_selection(GridPoint::new(-1, 1), Side::Left);
    assert!(t.selection_text().is_some());

    let mut t = Terminal::display_only(GridSize::new(12, 5), 50);
    t.feed(b"\t");
    t.resize(GridSize::new(0, 6));
    t.feed(b"\x1b[5;10r\x1b[10S");
    t.scroll(Scroll::Lines(1));
    t.feed("         \u{3000}     ".as_bytes());
    t.pump_events();
    let s = t.sync();
    assert_eq!(s.cols(), 2);
    assert!(s.display_offset <= s.history_size);
}
