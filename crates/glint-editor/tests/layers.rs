//! What a line shows beside its text: a problem's note and the host's note after the line, inlays
//! inside it, blocks of rows under it.

extern crate gpui_kit as gpui;

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use glint_editor::actions::{Copy, SelectAll};
use glint_editor::test_support::drawn_notes;
use glint_editor::{
    BlockPlacement, BlockProps, Diagnostic, DiagnosticDetail, Editor, FollowCursor, Inlay,
    InlayKind, InlaySide, InlineDiagnosticsOptions, InlineNote, LineAnnotation, Severity, SoftWrap,
};
use gpui_kit::{Entity, IntoElement as _, Modifiers, TestAppContext, VisualTestContext, point, px};

use crate::common::*;

const TEXT: &str = "fn main() {\n    let a: u8 = \"x\";\n    let b = 1;\n    let c = 2;\n}\n";

/// Where `needle` is in [`TEXT`].
fn at(needle: &str) -> usize {
    TEXT.find(needle).expect("it is in the text")
}

/// A problem with the "who says it" the host adds after the message.
fn problem(range: Range<usize>, severity: Severity, message: &str) -> Diagnostic {
    let detail = DiagnosticDetail::plain(message)
        .source("rustc")
        .code("E0308");
    Diagnostic::new(range, severity, format!("{message} rustc(E0308)")).with_detail(detail)
}

/// Row 1 has a warning, then an error further on; rows 2 and 3 have one problem each.
fn problems() -> Vec<Diagnostic> {
    [
        ("a:", 1, Severity::Warning, "unused variable `a`"),
        (
            "\"x\"",
            3,
            Severity::Error,
            "mismatched types\nexpected `u8`",
        ),
        ("b =", 1, Severity::Info, "b is fine"),
        ("c =", 1, Severity::Hint, "c could be const"),
    ]
    .map(|(needle, len, severity, message)| {
        problem(at(needle)..at(needle) + len, severity, message)
    })
    .into()
}

fn set_problems(editor: &Entity<Editor>, list: Vec<Diagnostic>, cx: &mut VisualTestContext) {
    let document = editor.read_with(cx, |editor, _| editor.document().clone());
    document.update(cx, |document, cx| document.set_diagnostics(list, cx));
    frame(cx);
}

/// Turns the notes on, with the options `change` makes of the default ones.
fn turn_on(
    editor: &Entity<Editor>,
    change: impl FnOnce(&mut InlineDiagnosticsOptions),
    cx: &mut VisualTestContext,
) {
    let mut notes = InlineDiagnosticsOptions {
        enabled: true,
        ..Default::default()
    };
    change(&mut notes);
    set_options(editor, |options| options.inline_diagnostics = notes, cx);
}

/// What each row's note says.
fn said(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<(usize, String)> {
    let notes = editor.read_with(cx, |editor, cx| editor.inline_notes(cx));
    notes
        .iter()
        .map(|note| (note.row, note.text.to_string()))
        .collect()
}

/// The rows with a note.
fn rows(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<usize> {
    said(editor, cx).iter().map(|(row, _)| *row).collect()
}

#[gpui::test]
fn inline_diagnostic_most_severe_first(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, TEXT, None);
    set_problems(&editor, problems(), cx);
    assert!(rows(&editor, cx).is_empty(), "off until it is asked for");
    turn_on(&editor, |_| {}, cx);
    // The error wins over the warning before it; the hint is off by default.
    let note = |row, severity, text: &'static str, range| InlineNote {
        row,
        severity,
        text: text.into(),
        range,
    };
    let quote = at("\"x\"");
    assert_eq!(
        editor.read_with(cx, |editor, cx| editor.inline_notes(cx)),
        [
            note(1, Severity::Error, "mismatched types", quote..quote + 3),
            note(2, Severity::Info, "b is fine", at("b =")..at("b =") + 1),
        ]
    );
    // Drawn after the row's text, on its own row.
    let (bounds, line_end) = editor.read_with(cx, |editor, cx| {
        let end = editor.position_for_offset(quote + 4, cx);
        (editor.inline_note_bounds(), end.expect("visible"))
    });
    let (row, note) = bounds[0];
    assert_eq!(row, 1);
    assert!(note.left() > line_end.x + px(10.), "after the text");
    assert_eq!(note.top(), line_end.y, "on the line's own row");
}

/// What each option makes of the same problems, with the caret at a place.
#[gpui::test]
fn what_a_rows_note_says_for_each_option(cx: &mut TestAppContext) {
    type Change = fn(&mut InlineDiagnosticsOptions);
    type Notes = [(usize, &'static str)];
    let (editor, cx) = open(cx, TEXT, None);
    set_problems(&editor, problems(), cx);
    let (a, b) = ((1, "mismatched types"), (2, "b is fine"));
    let options: [(Change, &str, &Notes); 10] = [
        (|o| o.enabled = false, "let a", &[]),
        // Without the errors, row 1 shows its warning.
        (
            |o| o.levels = [false, true, false, true],
            "let a",
            &[(1, "unused variable `a`"), (3, "c could be const")],
        ),
        (
            |o| o.template = "$source($code): $message".into(),
            "let a",
            &[
                (1, "rustc(E0308): mismatched types"),
                (2, "rustc(E0308): b is fine"),
            ],
        ),
        (
            |o| o.max_chars = 8,
            "let a",
            &[(1, "mismatch…"), (2, "b is fin…")],
        ),
        // Row 1's message just fits.
        (|o| o.max_chars = 16, "let a", &[a, b]),
        (
            |o| o.follow_cursor = FollowCursor::AllLinesExceptActive,
            "let b",
            &[a],
        ),
        (
            |o| o.follow_cursor = FollowCursor::ActiveLine,
            "let b",
            &[b],
        ),
        (|o| o.follow_cursor = FollowCursor::ActiveLine, "let c", &[]),
        (
            |o| o.follow_cursor = FollowCursor::ClosestProblem,
            "let c",
            &[b],
        ),
        (
            |o| o.follow_cursor = FollowCursor::ClosestProblem,
            "fn main",
            &[a],
        ),
    ];
    for (n, (change, caret, want)) in options.into_iter().enumerate() {
        turn_on(&editor, change, cx);
        select(&editor, at(caret)..at(caret), cx);
        let want: Vec<(usize, String)> = want.iter().map(|(r, t)| (*r, t.to_string())).collect();
        assert_eq!(said(&editor, cx), want, "options {n}");
        let drawn = editor.read_with(cx, |editor, _| editor.inline_note_bounds());
        assert_eq!(drawn.len(), want.len(), "options {n}");
    }
    // A message that itself says `$code` stays as it is written, and a problem with no source or
    // code leaves no stray space.
    let range = at("b =")..at("b =") + 1;
    let signs = "Undefined variable $code in $source";
    let templates = [
        (
            "$message",
            problem(range.clone(), Severity::Error, signs),
            signs,
        ),
        (
            "[$code] $message $",
            problem(range.clone(), Severity::Error, signs),
            "[E0308] Undefined variable $code in $source $",
        ),
        (
            "$message $code",
            Diagnostic::new(range, Severity::Error, "plain"),
            "plain",
        ),
    ];
    for (template, problem, want) in templates {
        turn_on(&editor, |options| options.template = template.into(), cx);
        set_problems(&editor, vec![problem], cx);
        assert_eq!(said(&editor, cx), [(2, want.to_string())]);
    }
}

/// `errorLens.delay` holds back a message that changed, and a row that was edited shows nothing
/// until its problems are new, or its text is the saved one again.
#[gpui::test]
fn a_note_never_shows_an_old_message(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, TEXT, None);
    let wait = |ms, cx: &mut VisualTestContext| {
        cx.executor().advance_clock(Duration::from_millis(ms));
        cx.run_until_parked();
        frame(cx);
    };
    turn_on(&editor, |options| options.delay = 500, cx);
    set_problems(&editor, problems(), cx);
    wait(499, cx);
    assert!(rows(&editor, cx).is_empty(), "not before the delay");
    wait(1, cx);
    assert_eq!(rows(&editor, cx), [1, 2], "once it has passed");
    // Another message for row 1, twice inside one delay. Row 2's did not change: the caret
    // brings it into view at once.
    turn_on(
        &editor,
        |options| {
            options.delay = 500;
            options.follow_cursor = FollowCursor::ActiveLine;
        },
        cx,
    );
    let quote = at("\"x\"")..at("\"x\"") + 3;
    let mut changed = problems();
    changed[1] = problem(quote.clone(), Severity::Error, "changed");
    set_problems(&editor, changed.clone(), cx);
    wait(300, cx);
    set_problems(&editor, changed, cx);
    for (row, caret) in [(1, "let a"), (2, "let b")] {
        select(&editor, at(caret)..at(caret), cx);
        let want: &[usize] = if row == 2 { &[2] } else { &[] };
        assert_eq!(rows(&editor, cx), want, "with the caret on row {row}");
    }
    wait(500, cx);
    select(&editor, at("let a")..at("let a"), cx);
    assert_eq!(said(&editor, cx), [(1, "changed".to_string())]);

    turn_on(&editor, |_| {}, cx);
    set_problems(&editor, problems(), cx);
    select(&editor, quote.end..quote.end, cx);
    typed("1", cx);
    assert_eq!(rows(&editor, cx), [2]);
    // A server can publish again for an older text; a linter speaks of the saved file.
    set_problems(&editor, problems(), cx);
    assert_eq!(rows(&editor, cx), [2], "an old message on the changed row");
    keys("cmd-z", cx);
    set_problems(&editor, problems(), cx);
    assert_eq!(rows(&editor, cx), [1, 2], "the saved text again");
    typed("12", cx);
    select(&editor, 0..0, cx);
    keys("enter", cx);
    assert_eq!(rows(&editor, cx), [3], "a note moves with its row");
    let moved = quote.start + 1..quote.end + 1;
    let new = problem(moved, Severity::Error, "still mismatched");
    set_problems(&editor, vec![new], cx);
    assert_eq!(said(&editor, cx), [(2, "still mismatched".to_string())]);
}

/// A click on a note opens the squiggle's card and leaves the caret; the second click of a double
/// one selects nothing. With Shift the click is the text's: it selects up to the line's end.
#[gpui::test]
fn a_click_on_a_note(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, TEXT, None);
    turn_on(&editor, |_| {}, cx);
    set_problems(&editor, problems(), cx);
    let note = editor.read_with(cx, |editor, _| editor.inline_note_bounds()[0].1);
    let note = note.origin + point(px(20.), px(4.));
    for clicks in 1..=2 {
        click_with(note, Modifiers::none(), clicks, cx);
        assert_eq!(shown(&editor, cx), format!("ˇ{TEXT}"), "{clicks} clicks");
    }
    click_with(note, Modifiers::none(), 1, cx);
    let card = editor.read_with(cx, |editor, _| {
        editor
            .hover_card_shown()
            .then(|| editor.hover_problem_text())
    });
    let card = card.flatten().unwrap_or_default().join("\n");
    assert!(card.contains("mismatched types"), "{card}");
    click_with(note, Modifiers::shift(), 1, cx);
    assert!(!editor.read_with(cx, |editor, _| editor.hover_card_shown()));
    let (selected, rest) = TEXT.split_at(at("\"x\";") + 4);
    assert_eq!(shown(&editor, cx), format!("«{selected}»{rest}"));
}

/// A host's note after a line (blame) is no part of the text: it makes no line wrap and nothing to
/// scroll to, it is cut with "…" at the view's edge, a click on it or past it goes to the line's
/// end, and neither Copy nor the search finds it.
#[gpui::test]
fn a_note_after_the_line_takes_no_room(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, TEXT, None);
    let end = at("\"x\";") + 4;
    let short = "Ada Lovelace, 3 days ago • Editor: soft wrap";
    let long = short.repeat(40);
    // Row 1 has 20 characters: it just fits.
    for wrap in [SoftWrap::Off, SoftWrap::Column(20)] {
        set_options(&editor, |options| options.soft_wrap = wrap, cx);
        for note in [short, &long] {
            editor.update(cx, |editor, cx| {
                editor.set_line_annotations(vec![LineAnnotation::new(1, note.to_string())], cx);
                editor.set_scroll_position(1000., 0., cx);
            });
            frame(cx);
            frame(cx);
            let (drawn, line_end) = editor.read_with(cx, |editor, cx| {
                assert_eq!(editor.scroll_position().0, 0., "nothing to scroll to");
                assert_eq!(editor.row_span(1), editor.line_height(), "no wrap");
                let end = editor.position_for_offset(end, cx);
                (editor.annotation_bounds().to_vec(), end.expect("visible"))
            });
            let [(1, bounds)] = drawn[..] else {
                panic!("one note on row 1: {drawn:?}");
            };
            assert!(bounds.left() > line_end.x + px(10.), "after the text");
            assert_eq!(bounds.top(), line_end.y, "on the line's own row");
            let width = cx.update(|window, _| window.viewport_size().width);
            let text = drawn_notes(&editor, cx).remove(0);
            if note == short {
                assert_eq!(text, short);
            } else {
                assert!(text.starts_with(short) && text.ends_with('…'), "{text}");
                assert!(bounds.right() <= width && bounds.right() > width - px(40.));
            }
            let past = (bounds.right() + px(20.)).min(width - px(20.));
            for x in [bounds.left() + px(4.), past] {
                select(&editor, 0..0, cx);
                click_with(point(x, bounds.top() + px(4.)), Modifiers::none(), 1, cx);
                let (before, after) = TEXT.split_at(end);
                assert_eq!(shown(&editor, cx), format!("{before}ˇ{after}"));
            }
        }
    }
    run(SelectAll, cx);
    run(Copy, cx);
    let copied = cx.read_from_clipboard().and_then(|clip| clip.text());
    assert_eq!(copied.as_deref(), Some(TEXT));
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.set_find_query("Lovelace", window, cx)
        });
    });
    frame(cx);
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.find_match_count()),
        0
    );
}

/// Right from just before an inlay is past it in one press, and Left comes back the same way. A
/// click on an inlay goes to its place in the text.
#[gpui::test]
fn caret_steps_over_inlays(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "let x = f(1);", None);
    let cell = over(&editor, 1, cx).x - over(&editor, 0, cx).x;
    let inlays = vec![
        Inlay::hint(5, InlaySide::After, ": i32"),
        Inlay::hint(10, InlaySide::Before, "a: "),
    ];
    editor.update(cx, |editor, cx| {
        editor.replace_inlays(InlayKind("hint"), inlays, cx);
    });
    frame(cx);
    let caret = |cx: &mut VisualTestContext| {
        let head = editor.read_with(cx, |editor, _| editor.selections().primary().head);
        over(&editor, head, cx).x
    };
    for (from, key, to, cells) in [
        // The hint and the space after it.
        ("let xˇ = f(1);", "right", "let x ˇ= f(1);", 6.),
        // The bracket and the hint after it.
        ("let x = fˇ(1);", "right", "let x = f(ˇ1);", 4.),
        ("let x = f(ˇ1);", "left", "let x = fˇ(1);", -4.),
        ("let x ˇ= f(1);", "left", "let xˇ = f(1);", -6.),
    ] {
        put(&editor, from, cx);
        frame(cx);
        let before = caret(cx);
        keys(key, cx);
        assert_eq!(shown(&editor, cx), to);
        let moved = caret(cx) - before;
        assert!((moved - cell * cells).abs() < px(0.5), "{from}: {moved:?}");
    }
    for (offset, cells, want) in [(5, 2.5, "let xˇ = f(1);"), (9, 2.5, "let x = f(ˇ1);")] {
        let on_the_hint = over(&editor, offset, cx) + point(cell * cells, px(0.));
        click_with(on_the_hint, Modifiers::none(), 1, cx);
        assert_eq!(shown(&editor, cx), want);
    }
}

#[gpui::test]
fn a_block_is_drawn_with_soft_wrap_on(cx: &mut TestAppContext) {
    let source = "let first = 1;\nlet a_long_second_line = 2 + 3 + 4;\nthird\n";
    let (editor, cx) = open(cx, source, None);
    for wrap in [SoftWrap::Off, SoftWrap::Column(12)] {
        set_options(&editor, |options| options.soft_wrap = wrap, cx);
        let drawn = Rc::new(Cell::new(false));
        let seen = drawn.clone();
        let block = BlockProps {
            row: 1,
            placement: BlockPlacement::Below,
            height: 2,
            render: Rc::new(move |_, _| {
                seen.set(true);
                gpui_kit::Empty.into_any_element()
            }),
        };
        let id = editor.update(cx, |editor, cx| editor.insert_block(block, cx));
        frame(cx);
        frame(cx);
        assert!(drawn.get(), "drawn with {wrap:?}");
        editor.update(cx, |editor, cx| {
            // Row 1's own rows, then the block's two.
            let height = editor.row_top(2) - editor.row_top(1);
            assert_eq!(height, editor.row_span(1) + 2. * editor.line_height());
            editor.remove_blocks(&[id], cx);
        });
    }
}
