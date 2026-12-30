//! Command tests as tables of marked text (`ˇ` caret, `«…»` selection): what the text was,
//! what it becomes.

use super::*;
use crate::test_support::{add_selection, assert_render, editor, editor_with, render};
use crate::{EditConfig, SearchQuery};

fn cfg() -> EditConfig {
    EditConfig::default()
}

/// Tabs instead of spaces.
fn tabs() -> EditConfig {
    EditConfig {
        insert_spaces: false,
        ..cfg()
    }
}

/// Runs an edit on every row. A row whose text changes is one undo step, which gives the text
/// and the selections back, and a redo brings both again; a row that stays as it was is none.
#[track_caller]
fn edits(
    config: &EditConfig,
    edit: impl Fn(&mut Editor) -> Option<Applied>,
    rows: &[(&str, &str)],
) {
    for (start, want) in rows {
        let mut e = editor_with(start, config.clone());
        let applied = edit(&mut e);
        assert_eq!(render(&e), *want, "from {start:?}");
        assert_eq!(applied.is_some(), start != want, "a step from {start:?}");
        assert_eq!(e.undo().is_some(), start != want, "one step from {start:?}");
        assert_eq!(render(&e), *start, "undone");
        e.redo();
        assert_eq!(render(&e), *want, "redone from {start:?}");
    }
}

/// Runs a motion or a selection command on every row.
#[track_caller]
fn moves(act: impl Fn(&mut Editor), rows: &[(&str, &str)]) {
    for (start, want) in rows {
        let mut e = editor(start);
        act(&mut e);
        assert_eq!(render(&e), *want, "from {start:?}");
    }
}

/// Presses the keys one by one: `⌫` is Backspace, `⌦` Delete, `⏎` Enter, `←` and `→` the
/// arrows; anything else types itself.
fn press(e: &mut Editor, keys: &str) {
    for key in keys.chars() {
        match key {
            '⌫' => drop(e.backspace()),
            '⌦' => drop(e.delete()),
            '⏎' => drop(e.newline()),
            '←' => e.move_cursors(Motion::Left, false),
            '→' => e.move_cursors(Motion::Right, false),
            c => drop(e.insert(c.encode_utf8(&mut [0; 4]))),
        }
    }
}

// ---------------------------------------------------------------------------
// Typing, Enter, deleting

#[test]
fn typing_brackets_and_quotes() {
    let off = |change: fn(&mut EditConfig)| {
        let mut config = cfg();
        change(&mut config);
        config
    };
    let no_brackets = off(|c| c.auto_closing_brackets = false);
    let no_quotes = off(|c| c.auto_closing_quotes = false);
    let no_surround = off(|c| c.auto_surround = false);
    let rows: &[(&EditConfig, &str, &str, &str)] = &[
        (&cfg(), "ˇ", "([\"", "([\"ˇ\"])"),
        // The closers that came by themselves are stepped over.
        (&cfg(), "ˇ", "([\"\"])", "([\"\"])ˇ"),
        (&cfg(), "fooˇ)", ")", "foo)ˇ)"),
        // Not before a word, nor a quote after one.
        (&cfg(), "ˇfoo", "(", "(ˇfoo"),
        (&cfg(), "donˇ", "'", "don'ˇ"),
        (&cfg(), "中ˇ", "\"", "中\"ˇ"),
        (&cfg(), "x = ˇ;", "'", "x = 'ˇ';"),
        // A selection is wrapped and stays selected.
        (
            &cfg(),
            "«foo» «ˇbar»",
            "(\"[",
            "(\"[«foo»]\") (\"[«ˇbar»]\")",
        ),
        // All carets or none: one before a word, one without a selection.
        (&cfg(), "ˇ\nˇ", "(", "(ˇ)\n(ˇ)"),
        (&cfg(), "ˇ\nˇfoo", "(", "(ˇ\n(ˇfoo"),
        (&cfg(), "«ab» ˇ", "(", "(ˇ (ˇ"),
        // Backspace takes a pair that came by itself, and only such a pair.
        (&cfg(), "ˇ\nˇ", "{⌫", "ˇ\nˇ"),
        (&cfg(), "(ˇ)", "⌫", "ˇ)"),
        // A closer that starts its line goes back to its opener's indentation.
        (&cfg(), "fn f() {\n    x\n    ˇ", "}", "fn f() {\n    x\n}ˇ"),
        // The settings, each by itself.
        (&no_brackets, "ˇ", "(\"", "(\"ˇ\""),
        (&no_quotes, "ˇ", "(\"", "(\"ˇ)"),
        (&no_surround, "«abc»", "(", "(ˇ"),
    ];
    for (config, start, keys, want) in rows {
        let mut e = editor_with(start, (*config).clone());
        press(&mut e, keys);
        assert_eq!(render(&e), *want, "{keys:?} typed into {start:?}");
    }

    // A second caret that is not before a closer of its own: plain typing at both.
    let mut e = editor("ˇ");
    e.insert("(");
    let end = e.buffer().len();
    add_selection(&mut e, end, end);
    e.insert(")");
    assert_render(&e, "()ˇ))ˇ");
}

#[test]
fn enter_keeps_and_adds_indentation() {
    edits(
        &cfg(),
        Editor::newline,
        &[
            ("    fooˇ", "    foo\n    ˇ"),
            ("  ˇ  foo", "  \n  ˇ  foo"),
            // A line of spaces only is left empty.
            ("    ˇ", "\n    ˇ"),
            ("if x {ˇ", "if x {\n    ˇ"),
            ("fn main() {ˇ}", "fn main() {\n    ˇ\n}"),
            ("call( ˇ )", "call(\n    ˇ\n)"),
            ("aˇb «c»d", "a\nˇb \nˇd"),
            ("{ˇ}{ˇ}", "{\n    ˇ\n}{\n    ˇ\n}"),
        ],
    );
    edits(
        &tabs(),
        Editor::newline,
        &[("\tif {ˇ}", "\tif {\n\t\tˇ\n\t}")],
    );
    let plain = EditConfig {
        auto_indent: false,
        ..cfg()
    };
    edits(&plain, Editor::newline, &[("  {ˇ}", "  {\n  ˇ}")]);
}

#[test]
fn deleting_by_character_word_and_line() {
    edits(
        &cfg(),
        Editor::backspace,
        &[
            ("ˇabc", "ˇabc"),
            // Whole characters as a person sees them. Carets that meet become one.
            ("a👨\u{200d}👩\u{200d}👧ˇb", "aˇb"),
            ("e\u{301}ˇ👨\u{200d}👩\u{200d}👧ˇ中ˇ", "ˇ"),
            // In the indentation, back to a tab stop.
            ("      ˇx", "    ˇx"),
            ("    ˇx", "ˇx"),
            ("  ˇ  ˇx", "ˇx"),
            ("ab  ˇ", "ab ˇ"),
        ],
    );
    let no_stops = EditConfig {
        use_tab_stops: false,
        ..cfg()
    };
    edits(&no_stops, Editor::backspace, &[("        ˇx", "       ˇx")]);
    edits(
        &cfg(),
        Editor::delete,
        &[
            ("aˇ😀b\nˇ", "aˇb\nˇ"),
            ("abˇ\ncd", "abˇcd"),
            ("aˇ🇩🇪🇫🇷", "aˇ🇫🇷"),
        ],
    );
    edits(
        &cfg(),
        Editor::delete_word_left,
        &[
            ("foo.barˇ bazˇ", "foo.ˇ ˇ"),
            ("abˇcdˇ", "ˇ"),
            ("cafe\u{301} 中文ˇ", "cafe\u{301} ˇ"),
            ("cafe\u{301} ˇ", "ˇ"),
        ],
    );
    edits(&cfg(), Editor::delete_word_right, &[("ˇfoo bar", "ˇ bar")]);
    edits(
        &cfg(),
        Editor::delete_to_line_start,
        &[("abc ˇdef\nˇx", "ˇdefˇx")],
    );
    edits(
        &cfg(),
        Editor::delete_to_line_end,
        &[("abˇc\nde", "abˇ\nde"), ("abˇ\nde", "abˇde")],
    );
}

// ---------------------------------------------------------------------------
// Indentation, comments, lines

#[test]
fn tab_and_indent_commands() {
    edits(
        &cfg(),
        Editor::tab,
        &[
            ("abˇ\nˇ", "ab  ˇ\n    ˇ"),
            ("«a\n  b\n\nc»", "«    a\n    b\n\n    c»"),
        ],
    );
    edits(&tabs(), Editor::tab, &[("aˇ", "a\tˇ"), ("ˇx", "\tˇx")]);
    edits(
        &cfg(),
        Editor::shift_tab,
        &[
            ("«    a\n    b\n\n    c»", "«a\nb\n\nc»"),
            ("«a\nb\n\nc»", "«a\nb\n\nc»"),
        ],
    );
    edits(
        &cfg(),
        Editor::indent_lines,
        &[
            // To the next stop; a caret at the start of the line goes with the text.
            ("   ˇx", "    ˇx"),
            ("ˇx\ny", "    ˇx\ny"),
            ("aˇbˇc", "    aˇbˇc"),
            // A selection that ends at the start of a line does not have that line.
            ("«a\n»b\nc", "«    a\n»b\nc"),
        ],
    );
    edits(
        &cfg(),
        Editor::outdent_lines,
        &[
            ("     ˇx", "    ˇx"),
            ("\t ˇx", "    ˇx"),
            ("    aˇbˇc", "aˇbˇc"),
        ],
    );
    edits(&tabs(), Editor::outdent_lines, &[(" \tˇx", "ˇx")]);
    // A tab size of 0 counts as 1.
    let zero = EditConfig {
        tab_size: 0,
        ..cfg()
    };
    edits(&zero, Editor::tab, &[("aˇ", "a ˇ")]);
    edits(&zero, Editor::indent_lines, &[("aˇ", " aˇ")]);
    edits(&zero, Editor::outdent_lines, &[("  aˇ", " aˇ")]);
    edits(&zero, Editor::backspace, &[("  ˇa", " ˇa")]);
}

#[test]
fn line_comments_toggle_at_the_smallest_indent() {
    let toggle = |e: &mut Editor| e.toggle_line_comment("//");
    edits(
        &cfg(),
        toggle,
        &[
            (
                "    «foo\n  bar\n\n    baz»",
                "  //   «foo\n  // bar\n\n  //   baz»",
            ),
            (
                "  //   «foo\n  // bar\n\n  //   baz»",
                "    «foo\n  bar\n\n    baz»",
            ),
            ("  fooˇ\n    bar", "  // fooˇ\n    bar"),
            // One line with a comment, one without: both get one.
            ("«// a\nb»", "«// // a\n// b»"),
            ("ˇ", "// ˇ"),
        ],
    );
    edits(
        &cfg(),
        |e| e.add_line_comment("#"),
        &[("aˇbc", "# aˇbc"), ("# aˇbc", "# # aˇbc")],
    );
    edits(
        &cfg(),
        |e| e.remove_line_comment("#"),
        &[("# aˇbc", "aˇbc"), ("aˇbc", "aˇbc")],
    );
}

#[test]
fn line_commands_move_copy_insert_trim_and_delete() {
    edits(
        &cfg(),
        Editor::move_lines_up,
        &[
            ("a\nbˇ\nc", "bˇ\na\nc"),
            ("bˇ\na\nc", "bˇ\na\nc"),
            ("1\n4\n«2\n3»\n6\n5ˇ", "1\n«2\n3»\n4\n5ˇ\n6"),
        ],
    );
    edits(
        &cfg(),
        Editor::move_lines_down,
        &[
            ("a\nbˇ\nc", "a\nc\nbˇ"),
            ("a\nc\nbˇ", "a\nc\nbˇ"),
            ("1\n«2\n3»\n4\n5ˇ\n6", "1\n4\n«2\n3»\n6\n5ˇ"),
        ],
    );
    edits(
        &cfg(),
        Editor::duplicate_lines_down,
        &[
            ("aˇb\nc", "ab\naˇb\nc"),
            ("x\nlastˇ", "x\nlast\nlastˇ"),
            ("«a\n»b", "a\n«a\n»b"),
        ],
    );
    edits(
        &cfg(),
        Editor::duplicate_lines_up,
        &[("aˇb\nc", "aˇb\nab\nc")],
    );
    // Two carets of one line make one new line and meet on it.
    edits(
        &cfg(),
        Editor::insert_line_below,
        &[
            ("  aˇbc\nd", "  abc\n  ˇ\nd"),
            ("  aˇbˇc\nd", "  abc\n  ˇ\nd"),
        ],
    );
    edits(
        &cfg(),
        Editor::insert_line_above,
        &[
            ("  abcˇ\nd", "  ˇ\n  abc\nd"),
            ("  aˇbˇc\nd", "  ˇ\n  abc\nd"),
        ],
    );
    edits(
        &cfg(),
        Editor::delete_lines,
        &[
            // The caret keeps its column on the line that comes up, or on the last one.
            ("abc\ndeˇf\nghi", "abc\nghˇi"),
            ("abc\nghˇi", "abˇc"),
            ("abˇc", "ˇ"),
            ("ˇ", "ˇ"),
            ("1ˇ\n2\n3ˇ\n4ˇ\n5", "2ˇ\n5ˇ"),
            ("aˇ\nbˇ\ncˇ\nd", "dˇ"),
            ("a\nbˇ\nc\ndˇ", "a\ncˇ"),
        ],
    );
    // Also past a short line, when several are deleted one after the other.
    moves(
        |e| {
            e.delete_lines();
            e.delete_lines();
        },
        &[("abcˇd\nx\nabcd", "abcˇd")],
    );
    edits(
        &cfg(),
        Editor::trim_trailing_whitespace,
        &[("ˇa  \nb\t\nc\n", "ˇa\nb\nc\n"), ("ˇa\n", "ˇa\n")],
    );
}

// ---------------------------------------------------------------------------
// Motions and selections

#[test]
fn cursor_motions() {
    let by = |motion, extend| move |e: &mut Editor| e.move_cursors(motion, extend);
    moves(
        by(Motion::Right, false),
        &[("aˇ😀b", "a😀ˇb"), ("a«ˇ😀»b", "a😀ˇb")],
    );
    moves(
        by(Motion::Left, false),
        &[("a«bc»d", "aˇbcd"), ("e\u{301}ˇ", "ˇe\u{301}")],
    );
    moves(by(Motion::Left, true), &[("a😀ˇb", "a«ˇ😀»b")]);
    // Home goes to the text first, then to the start of the line.
    moves(
        by(Motion::LineStart, false),
        &[
            ("    foo ˇbar\nx", "    ˇfoo bar\nx"),
            ("    ˇfoo bar\nx", "ˇ    foo bar\nx"),
            ("ˇ    foo bar\nx", "    ˇfoo bar\nx"),
            ("   ˇ \nx", "ˇ    \nx"),
        ],
    );
    moves(
        by(Motion::LineEnd, true),
        &[("    ˇfoo bar\n", "    «foo bar»\n")],
    );
    moves(
        by(Motion::WordRight, false),
        &[
            ("ˇfoo.bar(baz)", "fooˇ.bar(baz)"),
            ("ˇnaïve wörld", "naïveˇ wörld"),
        ],
    );
    moves(
        by(Motion::WordRight, true),
        &[("fooˇ.bar(baz)", "foo«.bar»(baz)")],
    );
    moves(
        by(Motion::WordLeft, false),
        &[("foo«.bar»(baz)", "foo.ˇbar(baz)")],
    );
    moves(
        by(Motion::MatchingBracket, false),
        &[
            ("f(ˇa, [b])", "f(a, [b])ˇ"),
            ("f(a, [b])ˇ", "f(ˇa, [b])"),
            ("fˇ(a, [b])", "f(a, [b]ˇ)"),
            // Between brackets: to the closing one around the caret.
            ("f(aˇ, [b])", "f(a, [b]ˇ)"),
        ],
    );
    moves(
        by(Motion::DocumentStart, false),
        &[("a\nb\ncˇ", "ˇa\nb\nc")],
    );
    moves(by(Motion::DocumentEnd, true), &[("a\nˇb\nc", "a\n«b\nc»")]);
}

#[test]
fn selection_commands() {
    moves(
        Editor::select_line,
        &[
            ("aˇb\ncd\nef", "«ab\n»cd\nef"),
            ("«ab\n»cd\nef", "«ab\ncd\n»ef"),
            ("«ab\ncd\n»ef", "«ab\ncd\nef»"),
        ],
    );
    moves(Editor::select_all, &[("foo «bar»", "«foo bar»")]);
    // The second caret keeps the column past a short line; the third time there is no line.
    let thrice = |add: fn(&mut Editor)| {
        move |e: &mut Editor| {
            for _ in 0..3 {
                add(e);
            }
        }
    };
    moves(
        thrice(Editor::add_cursor_above),
        &[("abcd\nab\nabcdˇ", "abcdˇ\nabˇ\nabcdˇ")],
    );
    moves(
        thrice(Editor::add_cursor_below),
        &[
            ("abcdˇ\nx\nabcd", "abcdˇ\nxˇ\nabcdˇ"),
            ("aˇa\nbb\ncc", "aˇa\nbˇb\ncˇc"),
        ],
    );
    moves(
        Editor::collapse_selections,
        &[("«abcˇ»", "abcˇ"), ("aˇ\nbˇ\nc", "aˇ\nb\nc")],
    );

    // The caret added last is the one the view scrolls to.
    let mut e = editor("aˇa\nbb\ncc");
    e.add_cursor_below();
    e.add_cursor_below();
    assert_eq!(e.selections().newest().head, 7);

    // A column selection grows by lines and by columns.
    let mut e = editor("aˇbc\nabc\nabc");
    for (direction, want) in [
        (ColumnDirection::Down, "aˇbc\naˇbc\nabc"),
        (ColumnDirection::Right, "a«b»c\na«b»c\nabc"),
        (ColumnDirection::Down, "a«b»c\na«b»c\na«b»c"),
    ] {
        e.column_select(direction);
        assert_render(&e, want);
    }
}

#[test]
fn select_occurrences() {
    // From where, how many times, what is selected then, and whether the last time found one.
    let rows: &[(&str, usize, &str, bool)] = &[
        // From a caret: the word, then the same word in the same case.
        ("fooˇ food Foo foo", 1, "«foo» food Foo foo", true),
        ("fooˇ food Foo (foo)", 2, "«foo» food Foo («foo»)", true),
        ("fooˇ food Foo (foo)", 3, "«foo» food Foo («foo»)", false),
        // From a selection: that text anywhere, in any case.
        ("«foo» food Foo", 2, "«foo» «foo»d «Foo»", true),
        ("ab x «ab» ab", 2, "«ab» x «ab» «ab»", true),
        ("«a\nb»\na\nb", 1, "«a\nb»\n«a\nb»", true),
    ];
    for (start, times, want, found) in rows {
        let mut e = editor(start);
        let mut last = false;
        for _ in 0..*times {
            last = e.select_next_occurrence();
        }
        assert_eq!(render(&e), *want, "{times} times from {start:?}");
        assert_eq!(last, *found, "{times} times from {start:?}");
    }

    let mut e = editor("let x = ˇx + xx;");
    assert!(e.select_all_occurrences());
    assert_render(&e, "let «x» = «x» + xx;");

    let mut e = editor("«ab» ab ab");
    assert!(e.move_selection_to_next_occurrence());
    assert_render(&e, "ab «ab» ab");
}

#[test]
fn select_all_occurrences_is_capped() {
    let text = format!("ˇx {}", "x ".repeat(MAX_MATCH_SELECTIONS + 50));
    let mut e = editor(&text);
    assert!(e.select_all_occurrences());
    assert_eq!(e.selections().len(), MAX_MATCH_SELECTIONS);
    let n = e.select_all_matches(&SearchQuery::literal("x")).unwrap();
    assert_eq!(n, MAX_MATCH_SELECTIONS);
}

// ---------------------------------------------------------------------------
// Clipboard

#[test]
fn copy_cut_and_paste() {
    let selections_only = EditConfig {
        empty_selection_clipboard: false,
        ..cfg()
    };
    // What is copied from where, and what a cut leaves.
    let copies: &[(&EditConfig, &str, &str, &str)] = &[
        // Beside a selection a caret stands for its line, which a selection there has copied.
        (&cfg(), "«hello» world ˇ", "hello", "ˇ"),
        (&cfg(), "«ab» cd\nefˇ gh\nij", "ab\nef gh", "ˇ cd\nˇij"),
        (&selections_only, "«ab» cd\nefˇ gh", "ab", "ˇ cd\nefˇ gh"),
        // Without a selection, whole lines; the last one gets the line break it lacks.
        (&cfg(), "abc\ndeˇf\nghi", "def\n", "abc\nghˇi"),
        (&cfg(), "a\nbˇ", "b\n", "aˇ"),
        (&cfg(), "aˇ\nb\ncˇ\nd", "a\nc\n", "bˇ\ndˇ"),
        // A line with two carets is one line.
        (&cfg(), "aˇbˇ\nc", "ab\n", "cˇ"),
    ];
    for (config, start, text, left) in copies {
        let mut e = editor_with(start, (*config).clone());
        let item = e.copy().unwrap();
        assert_eq!(item.text, *text, "copied from {start:?}");
        assert_eq!(item.is_whole_line(), text.ends_with('\n'), "{start:?}");
        let (cut, _) = e.cut().unwrap();
        assert_eq!(cut, item, "a cut takes what a copy takes");
        assert_eq!(render(&e), *left, "cut from {start:?}");
        e.undo();
        assert_eq!(render(&e), *start, "undone");
    }

    // What is copied from one text and pasted into another.
    let pastes = [
        ("«hello» world", "xˇ", "xhelloˇ"),
        // Lines go above the line of the caret, which keeps its place in it.
        ("abc\ndeˇf\nghi", "abc\nghˇi", "abc\ndef\nghˇi"),
        ("aˇ\nb\ncˇ\nd", "bˇ\ndˇ", "a\nbˇ\nc\ndˇ"),
        ("Lˇ", "ˇa\nˇb", "L\nˇa\nL\nˇb"),
        ("aˇbˇ\nc", "aˇbˇ\nc", "ab\nab\naˇbˇ\nc"),
        // One piece for each caret, or everything at each when the numbers differ.
        ("«one» «two» «3»", "aˇ bˇ cˇ", "aoneˇ btwoˇ c3ˇ"),
        ("«one» «two» «3»", "aˇ bˇ", "aone\ntwo\n3ˇ bone\ntwo\n3ˇ"),
        ("«ab» x\nlineˇ", "ˇ ˇ", "abˇ lineˇ"),
    ];
    for (from, to, want) in pastes {
        let item = editor(from).copy().unwrap();
        edits(&cfg(), |e| e.paste(&item), &[(to, want)]);
    }

    // Text from another program: a line for each caret, unless that is turned off.
    edits(&cfg(), |e| e.paste_text("x\r\ny\n"), &[("ˇ\nˇ", "xˇ\nyˇ")]);
    let whole = EditConfig {
        multi_cursor_paste_spread: false,
        ..cfg()
    };
    edits(&whole, |e| e.paste_text("x\ny"), &[("ˇ ˇ", "x\nyˇ x\nyˇ")]);
}

// ---------------------------------------------------------------------------
// Undo

#[test]
fn edits_undo_in_vscodes_groups() {
    // No pause between two keys is longer than this.
    let config = EditConfig {
        undo_group_interval: std::time::Duration::from_secs(3600),
        ..cfg()
    };
    // The keys, and what each undo shows.
    let rows: &[(&str, &[&str])] = &[
        // A stop before the first space, none after it; several spaces are a group of their own.
        ("foo bar", &["fooˇ", "ˇ"]),
        ("a   b", &["a   ˇ", "aˇ", "ˇ"]),
        // The caret went away and came back.
        ("ab←→c", &["abˇ", "ˇ"]),
        // Each kind of deletion is a group, and none joins the typing.
        ("ab⌫⌫", &["abˇ", "ˇ"]),
        ("ab⌫c", &["aˇ", "abˇ", "ˇ"]),
        ("abc←←⌦⌦", &["aˇbc", "ˇ"]),
        ("abc←←⌫⌦", &["ˇbc", "aˇbc", "ˇ"]),
        // Enter is always a step.
        ("a⏎⏎b", &["a\n\nˇ", "a\nˇ", "aˇ", "ˇ"]),
        // A pair goes with what was typed inside it.
        ("f(a)b", &["f(a)ˇ", "ˇ"]),
    ];
    for (keys, undone) in rows {
        let mut e = editor_with("ˇ", config.clone());
        press(&mut e, keys);
        let typed = render(&e);
        for want in *undone {
            e.undo();
            assert_eq!(render(&e), *want, "{keys:?} undone");
        }
        assert!(e.undo().is_none(), "{keys:?}: more steps");
        while e.redo().is_some() {}
        assert_eq!(render(&e), typed, "{keys:?} redone");
    }
}

#[test]
fn a_transaction_is_one_undo_step() {
    let mut e = editor("aˇ bˇ");
    e.transaction(|e| {
        e.insert("x");
        e.move_cursors(Motion::Right, false);
        // One inside it belongs to it.
        e.transaction(|e| e.insert("y"));
        e.newline();
    });
    assert_render(&e, "ax y\nˇbxy\nˇ");
    e.undo();
    assert_render(&e, "aˇ bˇ");
    assert!(!e.buffer().is_dirty());
    e.redo();
    assert_render(&e, "ax y\nˇbxy\nˇ");

    // A caller that panics leaves it closed: what follows are steps of their own.
    let mut e = editor("ˇ");
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        e.transaction(|e| {
            e.insert("a");
            panic!("caller bug");
        })
    }));
    assert!(result.is_err());
    e.buffer_mut().seal_undo_group();
    e.newline();
    e.insert("b");
    for want in ["a\n", "a", ""] {
        e.undo();
        assert_eq!(e.text(), want);
    }
}

#[test]
fn undo_limits_drop_the_oldest_steps() {
    // The limits in steps and in bytes, the edits, how many stay, the text without them.
    let small = ["a", "\n", "b", "\n", "c"];
    let mut large = vec!["xxxx"];
    large.extend(["y"; 10]);
    let rows: [(usize, usize, &[&str], usize, &str); 3] = [
        (2, usize::MAX, &small, 2, "a\nb"),
        // The newest step stays, whatever the limit.
        (10, 0, &small, 1, "a\nb\n"),
        // The big step does not fit next to the small ones.
        (100, 10, &large, 10, "xxxx"),
    ];
    for (steps, bytes, texts, depth, oldest) in rows {
        let limits = format!("{steps} steps, {bytes} bytes");
        let mut e = editor("ˇ");
        e.buffer_mut().set_undo_limits(steps, bytes);
        for text in texts {
            e.insert(text);
            e.buffer_mut().seal_undo_group();
        }
        assert_eq!(e.buffer().undo_depth(), depth, "{limits}");
        while e.undo().is_some() {}
        // The text the file had is out of reach.
        assert_eq!(e.text(), oldest, "{limits}");
        assert!(e.buffer().is_dirty(), "{limits}");
        // Going back and forth counts nothing twice: one more step leaves as many.
        while e.redo().is_some() {}
        e.insert("z");
        assert_eq!(e.buffer().undo_depth(), depth, "{limits}");
        // A lower limit holds at once.
        e.buffer_mut().set_undo_limits(1, usize::MAX);
        assert_eq!(e.buffer().undo_depth(), 1);
    }
}

#[test]
fn a_composition_undoes_as_one_however_long_it_takes() {
    // Any pause between two edits is longer than this, as a person picking a candidate pauses
    // longer than the typing window.
    let config = EditConfig {
        undo_group_interval: std::time::Duration::ZERO,
        ..cfg()
    };
    let mut e = editor_with("aˇb\ncˇd", config);
    e.compose(&[1..1, 4..4], "n", Composition::Starts);
    e.compose(&[1..2, 5..6], "ni", Composition::Continues);
    e.compose(&[1..3, 6..8], "你", Composition::Continues);
    // The commit.
    e.compose(&[1..4, 7..10], "你", Composition::Continues);
    assert_render(&e, "a你ˇb\nc你ˇd");
    e.undo();
    assert_render(&e, "aˇb\ncˇd");
}

// ---------------------------------------------------------------------------
// Changes from outside, line breaks, find and replace

#[test]
fn changes_from_outside_move_the_selections() {
    fn insert(at: usize, text: &'static str) -> impl Fn(&mut Editor) -> Option<Applied> {
        move |e| {
            e.apply_changes(ChangeSet::insert(at, text), EditKind::Other)
                .ok()
        }
    }
    edits(&cfg(), insert(0, "123 "), &[("abc ˇdef", "123 abc ˇdef")]);
    edits(
        &cfg(),
        insert(2, "xx"),
        &[
            // At a caret, the text goes before it; at the edge of a selection, outside of it.
            ("abˇc", "abxxˇc"),
            ("«ab»c", "«ab»xxc"),
            ("ab«ˇcd»", "abxx«ˇcd»"),
        ],
    );
    edits(
        &cfg(),
        |e| e.set_text("one 2 three"),
        &[
            ("one two ˇthree", "one 2 ˇthree"),
            ("one 2 ˇthree", "one 2 ˇthree"),
        ],
    );
    edits(
        &cfg(),
        |e| e.replace_range(1..3, "日本"),
        &[("abcˇ", "a日本ˇ")],
    );

    // The selections come back with a redo too, counted in the text as it is kept.
    let mut e = editor("abˇ");
    insert(0, "x\r\ny\r\n")(&mut e);
    assert_render(&e, "x\ny\nabˇ");
    e.undo();
    e.redo();
    assert_render(&e, "x\ny\nabˇ");
}

#[test]
fn crlf_is_normalized_wherever_text_enters() {
    type Enter = fn(&mut Editor);
    let ways: [(&str, Enter); 4] = [
        ("typed", |e| drop(e.insert("a\r\nb\rc"))),
        ("pasted", |e| drop(e.paste_text("a\r\nb\rc"))),
        ("a replacement", |e| {
            e.insert(";");
            e.replace_all(&SearchQuery::literal(";"), "a\r\nb\rc")
                .unwrap();
        }),
        ("from outside", |e| {
            e.apply_changes(ChangeSet::insert(2, "a\r\nb\rc"), EditKind::Other)
                .unwrap();
        }),
    ];
    for (way, enter) in ways {
        let mut e = Editor::new(Buffer::from_str("x\r\n"), cfg());
        e.set_cursor(2);
        enter(&mut e);
        assert_eq!(e.text(), "x\na\nb\nc", "{way}");
        // The file keeps the line breaks it had.
        assert_eq!(
            e.buffer().snapshot().to_saved_string(),
            "x\r\na\r\nb\r\nc",
            "{way}"
        );
    }
}

#[test]
fn find_and_replace() {
    let mut e = editor("ˇa1 b2 a3");
    let q = SearchQuery::regex(r"a(\d)");
    assert_eq!(e.find_all(&q, 10).unwrap(), vec![0..2, 6..8]);
    e.find_next(&q).unwrap();
    assert_render(&e, "«a1» b2 a3");
    e.find_prev(&q).unwrap();
    assert_render(&e, "a1 b2 «a3»");
    e.find_prev(&q).unwrap();
    assert_render(&e, "«a1» b2 a3");
    let applied = e.replace_next(&q, "<$1>").unwrap().unwrap();
    assert_eq!(applied.edits.len(), 1);
    assert_render(&e, "<1> b2 «a3»");
    e.replace_all(&q, "x$1").unwrap();
    assert_eq!(e.text(), "<1> b2 x3");
    e.undo();
    assert_eq!(e.text(), "<1> b2 a3");
    assert_eq!(e.select_all_matches(&SearchQuery::literal("b")).unwrap(), 1);
    assert_render(&e, "<1> «b»2 a3");
    e.find_all(&SearchQuery::regex("("), 1).unwrap_err();

    let mut e = editor("aaˇ a");
    for want in [1..2, 0..1, 3..4] {
        assert_eq!(e.find_prev(&SearchQuery::literal("a")).unwrap(), Some(want));
    }

    // What ends a word is the editor's own setting.
    let spaces = EditConfig {
        word_separators: " ".into(),
        ..cfg()
    };
    let e = editor_with("ˇfoo-bar foo", spaces);
    let word = SearchQuery::literal("foo").whole_word(true);
    assert_eq!(e.find_all(&word, 10).unwrap(), vec![8..11]);
}

#[test]
fn find_steps_over_empty_matches() {
    let mut e = editor("ˇab\ncd");
    let starts = SearchQuery::regex("^");
    for want in [3..3, 0..0, 3..3] {
        assert_eq!(e.find_next(&starts).unwrap(), Some(want));
    }
    let mut e = editor("ab\ncdˇ");
    let ends = SearchQuery::regex("$");
    for want in [2..2, 5..5, 2..2] {
        assert_eq!(e.find_prev(&ends).unwrap(), Some(want));
    }
}
