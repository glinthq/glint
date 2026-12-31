//! The editor in a window: typing and input methods, the clipboard, the pointer, the find bar,
//! folds, two views of one document, what its host hears, and texts and windows of odd shapes.
//! Runs on GPUI's simulated platform.

// Reversed ranges are deliberate hostile inputs here.
#![allow(clippy::reversed_empty_ranges)]

extern crate gpui_kit as gpui;

use glint_editor::actions::*;
use glint_editor::{
    Diagnostic, Document, Editor, EditorEvent, GutterHunk, HunkKind, SaveOptions, Severity,
    command_actions,
};
use glint_syntax::LanguageId;
use glint_text::{ChangeSet, SelectionSet};
use gpui_kit::test::TestInput;
use gpui_kit::{
    Action, App, AppContext as _, Bounds, ElementInputHandler, Entity, EntityInputHandler as _,
    InputEvent as _, Modifiers, MouseButton, Point, ScrollDelta, ScrollEvent, TestAppContext,
    VisualTestContext, point, px, size,
};

use crate::common::*;

const RUST: &str = "fn main() {\n    let answer = 42;\n    println!(\"{answer}\");\n}\n\nfn helper(x: u32) -> u32 {\n    x + 1\n}\n";

fn folds(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<(usize, usize)> {
    editor.read_with(cx, |editor, _| editor.folded_rows())
}

#[gpui::test]
fn grammar_id_selects_its_own_snippets(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "let", None);
    let grammar = glint_syntax::textmate::Language::new(
        "gleam".into(),
        "Gleam".into(),
        Default::default(),
        "source.gleam".into(),
        std::sync::Arc::from([std::sync::Arc::from(
            r#"{"scopeName":"source.gleam","patterns":[{"match":"let","name":"keyword"}]}"#,
        )]),
    );
    let doc = editor.read_with(cx, |editor, _| editor.document().clone());
    doc.update(cx, |d, cx| d.set_language_mode(None, Some(grammar), cx));
    editor.read_with(cx, |editor, cx| {
        assert_eq!(editor.snippet_language(cx), "gleam")
    });
}

#[gpui::test]
fn grammar_id_reaches_the_editors_key_context(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "if", None);
    let grammar = glint_syntax::textmate::Language::new(
        "demo".into(),
        "Demo".into(),
        Default::default(),
        "source.demo".into(),
        std::sync::Arc::from([std::sync::Arc::from(
            r#"{"scopeName":"source.demo","patterns":[{"match":"if","name":"keyword"}]}"#,
        )]),
    );
    let doc = editor.read_with(cx, |editor, _| editor.document().clone());
    doc.update(cx, |d, cx| d.set_language_mode(None, Some(grammar), cx));
    editor.read_with(cx, |editor, cx| {
        assert_eq!(
            editor
                .key_context(cx)
                .get("editorLangId")
                .map(|s| s.as_ref()),
            Some("demo")
        )
    });
}

#[gpui::test]
fn a_packs_comment_tokens_serve_the_commands(cx: &mut TestAppContext) {
    use glint_syntax::textmate::{Comments, Language};
    let (editor, cx) = open(cx, "", None);
    let doc = editor.read_with(cx, |editor, _| editor.document().clone());
    let set =
        |known, line: Option<&str>, block: Option<(&str, &str)>, cx: &mut VisualTestContext| {
            let comments = Comments {
                line: line.map(Into::into),
                block: block.map(|(open, close)| (open.into(), close.into())),
            };
            let sources = std::sync::Arc::from([std::sync::Arc::from(
                r#"{"scopeName":"source.demo","patterns":[{"match":"if","name":"keyword"}]}"#,
            )]);
            let grammar = Language::new(
                "demo".into(),
                "Demo".into(),
                comments,
                "source.demo".into(),
                sources,
            );
            doc.update(cx, |d, cx| d.set_language_mode(known, Some(grammar), cx));
        };
    let toggled = |cx: &mut VisualTestContext| {
        put(&editor, "aˇ", cx);
        run(ToggleLineComment, cx);
        shown(&editor, cx)
    };

    set(None, Some(";"), Some(("(*", "*)")), cx);
    assert_eq!(toggled(cx), "; aˇ");
    run(ToggleLineComment, cx);
    assert_eq!(shown(&editor, cx), "aˇ");
    run(AddLineComment, cx);
    assert_eq!(shown(&editor, cx), "; aˇ");
    run(RemoveLineComment, cx);
    assert_eq!(shown(&editor, cx), "aˇ");
    run(ToggleBlockComment, cx);
    assert_eq!(shown(&editor, cx), "(* a *)ˇ");
    put(&editor, "ˇ", cx);
    let variables = "$LINE_COMMENT $BLOCK_COMMENT_START $BLOCK_COMMENT_END";
    editor.update(cx, |editor, cx| editor.insert_snippet(variables, cx));
    assert_eq!(shown(&editor, cx), "; (* *)ˇ");
    set(None, None, Some(("(*", "*)")), cx);
    assert_eq!(
        toggled(cx),
        "(* a *)ˇ",
        "a block where there is no line token"
    );
    set(Some(LanguageId::Rust), None, None, cx);
    assert_eq!(toggled(cx), "// aˇ", "the tokens Glint knows for the id");
    set(None, None, None, cx);
    assert_eq!(toggled(cx), "aˇ");
}

#[gpui::test]
fn typing_goes_through_the_input_handler(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "", Some(LanguageId::Rust));
    typed("fn f(", cx);
    assert_eq!(shown(&editor, cx), "fn f(ˇ)", "a bracket brings its pair");
    typed(")", cx);
    assert_eq!(shown(&editor, cx), "fn f()ˇ", "which is stepped over");

    put(&editor, "fn fˇ<T>()", cx);
    run(GoToBracket, cx);
    assert_eq!(shown(&editor, cx), "fn f<Tˇ>()", "a bracket of Rust");
}

/// Nor inside a string, nor where the language has another use for it, such as a lifetime.
#[gpui::test]
fn no_auto_close_quote_inside_a_comment(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "", None);
    let document = editor.read_with(cx, |editor, _| editor.document().clone());
    let python = [
        ("# ˇ", "# 'ˇ"),
        ("s = \"ˇ\"", "s = \"'ˇ\""),
        ("s = ˇ", "s = 'ˇ'"),
    ];
    for (language, rows) in [
        (LanguageId::Python, &python[..]),
        (LanguageId::Rust, &[("&ˇ", "&'ˇ")]),
    ] {
        document.update(cx, |document, cx| document.set_language(Some(language), cx));
        for (start, want) in rows {
            put(&editor, start, cx);
            typed("'", cx);
            assert_eq!(shown(&editor, cx), *want, "{language:?}");
        }
    }
}

#[gpui::test]
fn clipboard_keeps_per_caret_segments(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "", None);
    for (start, cut, left, copied, pasted) in [
        ("«a»1\n«b»2", false, "«a»1\n«b»2", "a\nb", "1aˇ\n2bˇ"),
        ("«c»1\n«d»2", true, "ˇ1\nˇ2", "c\nd", "1cˇ\n2dˇ"),
    ] {
        put(&editor, start, cx);
        if cut {
            run(Cut, cx);
        } else {
            run(Copy, cx);
        }
        assert_eq!(shown(&editor, cx), left);
        let clip = cx.read_from_clipboard().and_then(|clip| clip.text());
        assert_eq!(clip.as_deref(), Some(copied));
        put(&editor, "1ˇ\n2ˇ", cx);
        run(Paste, cx);
        assert_eq!(shown(&editor, cx), pasted);
    }
}

/// Lets an input method act on the editor, as the platform does.
fn input_method<R>(
    editor: &Entity<Editor>,
    act: impl FnOnce(&mut TestInput, &mut App) -> R,
    cx: &mut VisualTestContext,
) -> R {
    let result = cx.update(|window, cx| {
        let bounds = Bounds::new(Point::default(), size(px(800.), px(600.)));
        let handler = ElementInputHandler::new(bounds, editor.clone());
        act(&mut TestInput::new(handler, window), cx)
    });
    cx.run_until_parked();
    result
}

/// Its offsets are UTF-16 code units: `😀` is two of them.
#[gpui::test]
fn ime_composes_and_survives_odd_ranges(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "a😀ˇb", None);
    let selected = |input: &mut TestInput, cx: &mut App| {
        input.selected_text_range(cx).expect("a selection").range
    };
    input_method(
        &editor,
        |input, cx| {
            assert_eq!(selected(input, cx), 3..3);
            input.compose_text(None, "か", Some(1..1), cx);
            input.compose_text(None, "かな", Some(2..2), cx);
            assert_eq!(input.marked_text_range(cx), Some(3..5));
            // The method selects the part of the word that it converts.
            input.compose_text(None, "🎉名", Some(0..2), cx);
            assert_eq!(selected(input, cx), 3..5);
            input.commit_text("仮名", cx);
            assert_eq!(input.marked_text_range(cx), None);
        },
        cx,
    );
    assert_eq!(shown(&editor, cx), "a😀仮名ˇb");
    keys("cmd-z", cx);
    assert_eq!(shown(&editor, cx), "a😀ˇb", "one step");

    // An empty text cancels: nothing is left, and nothing to undo.
    let cancel = |input: &mut TestInput, cx: &mut App| {
        input.compose_text(None, "ni", Some(2..2), cx);
        input.compose_text(None, "", None, cx);
    };
    input_method(&editor, cancel, cx);
    assert_eq!(shown(&editor, cx), "a😀ˇb");
    keys("cmd-z", cx);
    assert_eq!(shown(&editor, cx), "a😀ˇb");

    // At every caret, like typing, but as the method wrote it: no pair comes along.
    put(&editor, "ˇaˇ😀b", cx);
    let bracket = |input: &mut TestInput, cx: &mut App| {
        input.compose_text(None, "(", None, cx);
        input.commit_text("(", cx);
    };
    input_method(&editor, bracket, cx);
    assert_eq!(shown(&editor, cx), "(ˇa(ˇ😀b");

    // Ranges past the text.
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            let mut adjusted = None;
            let mut text = |range| editor.text_for_range(range, &mut adjusted, window, cx);
            assert_eq!(text(0..1000).as_deref(), Some("(a(😀b"));
            assert_eq!(text(500..1000).as_deref(), Some(""));
            let bounds = Bounds::new(Point::default(), size(px(800.), px(600.)));
            for range in [0..10_000, 10_000..2] {
                let caret = editor.bounds_for_range(range.clone(), bounds, window, cx);
                assert!(caret.is_some(), "{range:?}");
            }
        })
    });
}

#[gpui::test]
fn mouse_click_shift_click_and_drag(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "let answer = 42;\nlet b;\n", None);
    let at = |offset, cx: &mut VisualTestContext| over(&editor, offset, cx);
    for (offset, modifiers, count, want) in [
        (6, Modifiers::none(), 1, "let anˇswer = 42;\nlet b;\n"),
        (9, Modifiers::shift(), 1, "let an«swe»r = 42;\nlet b;\n"),
        (6, Modifiers::none(), 2, "let «answer» = 42;\nlet b;\n"),
        (18, Modifiers::alt(), 1, "let «answer» = 42;\nlˇet b;\n"),
        (6, Modifiers::none(), 3, "«let answer = 42;\n»let b;\n"),
    ] {
        let position = at(offset, cx);
        click_with(position, modifiers, count, cx);
        assert_eq!(shown(&editor, cx), want);
    }
    let (from, to) = (at(1, cx), at(18, cx));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    assert_eq!(shown(&editor, cx), "l«et answer = 42;\nl»et b;\n");
}

#[gpui::test]
fn a_right_click_asks_for_the_context_menu_and_keeps_a_selection_it_is_in(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "let answer;", None);
    let events = events(&editor, cx);
    let (outside, inside) = (over(&editor, 1, cx), over(&editor, 6, cx));
    for (start, button, position, want) in [
        ("let «answer»;", MouseButton::Right, outside, "lˇet answer;"),
        ("let «answer»;", MouseButton::Right, inside, "let «answer»;"),
        // A Control-click is a right click on macOS.
        ("let answer;ˇ", MouseButton::Left, outside, "lˇet answer;"),
    ] {
        put(&editor, start, cx);
        events.borrow_mut().clear();
        let modifiers = match button {
            MouseButton::Left => Modifiers::control(),
            _ => Modifiers::none(),
        };
        cx.simulate_mouse_down(position, button, modifiers);
        cx.simulate_mouse_up(position, button, modifiers);
        assert_eq!(shown(&editor, cx), want);
        let menu = EditorEvent::ContextMenu { position };
        assert!(events.borrow().contains(&menu), "{want}");
    }
}

#[gpui::test]
fn find_bar_counts_navigates_and_replaces(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "ˇfoo bar foo\nFOO foo", None);
    let matches = |cx: &mut VisualTestContext| {
        editor.read_with(cx, |editor, _| {
            (editor.is_find_open(), editor.find_match_count())
        })
    };
    keys("cmd-f", cx);
    typed("foo", cx);
    assert_eq!(matches(cx), (true, 4));
    run(ToggleCaseSensitive, cx);
    assert_eq!(matches(cx), (true, 3));
    run(FindNext, cx);
    assert_eq!(shown(&editor, cx), "foo bar «foo»\nFOO foo");
    run(FindNext, cx);
    assert_eq!(shown(&editor, cx), "foo bar foo\nFOO «foo»");
    // By nothing, as the field for it is empty.
    run(ReplaceAll, cx);
    assert_eq!(text(&editor, cx), " bar \nFOO ");
    focus(&editor, cx);
    run(Undo, cx);
    assert_eq!(text(&editor, cx), "foo bar foo\nFOO foo", "one step");
    run(CloseFind, cx);
    assert!(!matches(cx).0);
}

/// Results of a search in the background come for a text that has become shorter.
#[gpui::test]
fn stale_async_find_matches_never_index_past_the_text(cx: &mut TestAppContext) {
    // Above the limit of the search that runs at once.
    let (editor, cx) = open(cx, &"needle hay\n".repeat(300_000), None);
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| editor.set_find_query("needle", window, cx))
    });
    cx.run_until_parked();
    frame(cx);
    let count =
        |cx: &mut VisualTestContext| editor.read_with(cx, |editor, _| editor.find_match_count());
    assert!(count(cx) > 1000);
    let document = editor.read_with(cx, |editor, _| editor.document().clone());
    document.update(cx, |document, cx| document.set_text("needle\n", cx));
    editor.update(cx, |editor, cx| {
        editor.set_selections(SelectionSet::cursor(7), cx)
    });
    frame(cx);
    cx.run_until_parked();
    frame(cx);
    assert_eq!(count(cx), 1);
}

#[gpui::test]
fn folding_hides_rows_and_vertical_moves_skip_them(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, RUST, Some(LanguageId::Rust));
    run(Fold, cx);
    assert_eq!(folds(&editor, cx), [(0, 2)]);
    // The end of the header is still outside the fold.
    keys("end", cx);
    typed(" //", cx);
    keys("backspace backspace backspace", cx);
    assert_eq!(folds(&editor, cx), [(0, 2)]);
    keys("down", cx);
    let row = |cx: &mut VisualTestContext| {
        editor.read_with(cx, |editor, cx| editor.cursor_position(cx).0)
    };
    assert_eq!(row(cx), 4, "the row after the fold");
    run(UnfoldAll, cx);
    assert_eq!(folds(&editor, cx), []);
    run(FoldAll, cx);
    assert_eq!(folds(&editor, cx), [(0, 2), (5, 6)]);
    // A caret that comes into a fold opens it.
    let hidden = RUST.find("x + 1").expect("the text");
    editor.update(cx, |editor, cx| {
        editor.set_selections(SelectionSet::cursor(hidden), cx)
    });
    assert_eq!(folds(&editor, cx), [(0, 2)]);
}

/// The line that a command moves or takes away is the header of a fold: no line stays hidden
/// under another one.
#[gpui::test]
fn line_commands_on_a_folded_header_leave_no_hidden_text(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "", Some(LanguageId::Rust));
    let start = "ˇfn a() {\n    x;\n}\nlet z;";
    let commands: [(Box<dyn Action>, &str); 2] = [
        (Box::new(DeleteLines), "ˇ    x;\n}\nlet z;"),
        (Box::new(MoveLinesDown), "    x;\nˇfn a() {\n}\nlet z;"),
    ];
    for (command, want) in commands {
        put(&editor, start, cx);
        run(Fold, cx);
        assert_eq!(folds(&editor, cx), [(0, 1)]);
        cx.update(|window, cx| window.dispatch_action(command, cx));
        frame(cx);
        assert_eq!(shown(&editor, cx), want);
        assert_eq!(folds(&editor, cx), [], "{want}");
    }
}

/// Up and down keep the column that the caret had on the screen: tabs and wide characters count by
/// their width, a shorter line on the way does not matter.
#[gpui::test]
fn up_and_down_keep_the_column(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "", None);
    for (start, steps) in [
        (
            "abcdefˇ\nab\nabcdefgh",
            &[
                ("down", "abcdef\nabˇ\nabcdefgh"),
                ("down", "abcdef\nab\nabcdefˇgh"),
                ("down", "abcdef\nab\nabcdefghˇ"),
                ("up", "abcdef\nabˇ\nabcdefgh"),
                ("up up", "ˇabcdef\nab\nabcdefgh"),
            ][..],
        ),
        (
            "\tˇx\n中文中文\nabcdef",
            &[
                ("down", "\tx\n中文ˇ中文\nabcdef"),
                ("down", "\tx\n中文中文\nabcdˇef"),
            ],
        ),
        // Going left makes a new column.
        (
            "abcdefˇ\na\nabcdef",
            &[("down left down", "abcdef\na\nˇabcdef")],
        ),
    ] {
        put(&editor, start, cx);
        for (pressed, want) in steps {
            keys(pressed, cx);
            assert_eq!(shown(&editor, cx), *want, "{pressed}");
        }
    }
}

struct Pair {
    a: Entity<Editor>,
    b: Entity<Editor>,
}

impl gpui_kit::Render for Pair {
    fn render(
        &mut self,
        _: &mut gpui_kit::Window,
        _: &mut gpui_kit::Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        use gpui_kit::{ParentElement as _, Styled as _};
        gpui_kit::div()
            .size_full()
            .flex()
            .child(self.a.clone())
            .child(self.b.clone())
    }
}

/// Two views show one text, each with its own carets and folds, and an edit in one takes the
/// carets and the folds of the other along.
#[gpui::test]
fn two_views_of_one_document(cx: &mut TestAppContext) {
    setup(cx);
    let (pair, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|cx| Document::new("", Some(LanguageId::Rust), cx));
        let a = cx.new(|cx| Editor::new(document.clone(), window, cx));
        let b = cx.new(|cx| Editor::new(document, window, cx));
        Pair { a, b }
    });
    let (a, b) = pair.read_with(cx, |pair, _| (pair.a.clone(), pair.b.clone()));
    let type_into = |editor: &Entity<Editor>, text: &str, cx: &mut VisualTestContext| {
        editor.update(cx, |editor, cx| editor.handle_text_input(text, cx));
        cx.run_until_parked();
        frame(cx);
    };
    let fold = |cx: &mut VisualTestContext| {
        let folded = a.update(cx, |editor, cx| editor.fold_rows(0, 1, cx));
        assert!(folded);
        frame(cx);
    };
    put(&a, "fn f() {\n    xˇ;\n}", cx);
    put(&b, "ˇfn f() {\n    x;\n}", cx);
    fold(cx);
    assert_eq!(folds(&b, cx), [], "each view has its own");

    // Above the fold: it moves.
    type_into(&b, "// top\n", cx);
    assert_eq!(folds(&a, cx), [(1, 2)]);
    assert_eq!(shown(&b, cx), "// top\nˇfn f() {\n    x;\n}");
    assert_eq!(shown(&a, cx), "// top\nfn f() {ˇ\n    x;\n}");
    // In its text: it opens.
    let hidden = "// top\nfn f() {\n    ".len();
    b.update(cx, |editor, cx| {
        editor.set_selections(SelectionSet::cursor(hidden), cx)
    });
    type_into(&b, "y", cx);
    assert_eq!(folds(&a, cx), []);
}

#[gpui::test]
fn read_only_blocks_edits_but_not_navigation(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "ˇabc", None);
    set_options(&editor, |options| options.read_only = true, cx);
    typed("x", cx);
    run(DeleteRight, cx);
    run(Cut, cx);
    assert_eq!(shown(&editor, cx), "ˇabc");
    keys("right", cx);
    assert_eq!(shown(&editor, cx), "aˇbc");
}

/// What the status bar, the breadcrumbs and the tab are drawn from, and when they hear of a
/// change.
#[gpui::test]
fn what_the_editor_tells_its_host(cx: &mut TestAppContext) {
    let source = "\u{feff}mod outer {\r\n\timpl S {\r\n\t\tfn go() {}\r\n\t}\r\n}";
    let (editor, cx) = open(cx, source, Some(LanguageId::Rust));
    editor.update(cx, |editor, cx| editor.go_to(3, 13, cx));
    editor.update(cx, |editor, cx| {
        assert_eq!(editor.cursor_position(cx), (3, 13));
        assert_eq!(editor.encoding_label(cx), "UTF-8 with BOM");
        assert_eq!(editor.line_ending_label(cx), "CRLF");
        assert_eq!(editor.language_name(cx), "Rust");
        assert_eq!(editor.indentation_label(cx), "Tabs: 4");
        let symbols = editor.symbol_path_at_cursor(cx);
        let names: Vec<_> = symbols.iter().map(|symbol| symbol.name.as_str()).collect();
        assert_eq!(names, ["outer", "impl S", "go"]);
    });

    let events = events(&editor, cx);
    let heard = |act: &dyn Fn(&mut VisualTestContext), cx: &mut VisualTestContext| {
        events.borrow_mut().clear();
        act(cx);
        cx.run_until_parked();
        frame(cx);
        let mut heard = events.borrow().clone();
        heard.retain(|event| !matches!(event, EditorEvent::Scrolled | EditorEvent::Typed { .. }));
        heard
    };
    assert_eq!(
        heard(&|cx| run(SelectRight, cx), cx),
        [EditorEvent::SelectionsChanged]
    );
    let selected = editor.read_with(cx, |editor, cx| editor.selection_length(cx));
    assert_eq!(selected, 1);
    let edited = heard(&|cx| typed("x", cx), cx);
    for event in [
        EditorEvent::Edited,
        EditorEvent::DirtyChanged(true),
        EditorEvent::SelectionsChanged,
    ] {
        assert!(edited.contains(&event), "{event:?} in {edited:?}");
    }
    run(MoveDocumentEnd, cx);
    // Nothing to join after the last line.
    assert_eq!(heard(&|cx| run(JoinLines, cx), cx), []);
    // The find bar takes the focus and Escape gives it back.
    assert_eq!(heard(&|cx| keys("cmd-f", cx), cx), [EditorEvent::Blurred]);
    assert_eq!(heard(&|cx| keys("escape", cx), cx), [EditorEvent::Focused]);

    let document = editor.read_with(cx, |editor, _| editor.document().clone());
    document.update(cx, |document, cx| document.set_language(None, cx));
    let name = editor.read_with(cx, |editor, cx| editor.language_name(cx));
    assert_eq!(name, "Plain Text");
}

#[gpui::test]
fn diagnostics_follow_edits_and_problem_navigation(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "ˇone two three", None);
    let document = editor.read_with(cx, |editor, _| editor.document().clone());
    document.update(cx, |document, cx| {
        document.set_diagnostics(
            vec![
                Diagnostic::new(4..7, Severity::Error, "two"),
                Diagnostic::new(8..13, Severity::Warning, "three"),
            ],
            cx,
        )
    });
    typed("a ", cx);
    let ranges = document.read_with(cx, |document, _| {
        let problems = document.diagnostics().iter();
        problems
            .map(|problem| problem.range.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(ranges, [6..9, 10..15]);
    run(NextProblem, cx);
    assert_eq!(shown(&editor, cx), "a one ˇtwo three");
    // Around the end.
    run(PreviousProblem, cx);
    assert_eq!(shown(&editor, cx), "a one two ˇthree");
    run(NextProblem, cx);
    assert_eq!(shown(&editor, cx), "a one ˇtwo three");
}

#[gpui::test]
fn scrolling_and_reveal(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, &"line\n".repeat(500), None);
    let scroll = |cx: &mut VisualTestContext| {
        editor.read_with(cx, |editor, cx| {
            let caret = editor.selections().primary().head;
            let drawn = editor.position_for_offset(caret, cx).is_some();
            (editor.scroll_position().1 / editor.line_height(), drawn)
        })
    };
    editor.update(cx, |editor, cx| editor.go_to(400, 1, cx));
    frame(cx);
    let (rows, drawn) = scroll(cx);
    assert!(rows > 300. && drawn, "{rows}");
    run(MoveDocumentStart, cx);
    assert_eq!(scroll(cx), (0., true));
}

#[gpui::test]
fn wheel_scrolls_and_gutter_folds(cx: &mut TestAppContext) {
    let (editor, cx) = open(
        cx,
        &"fn f() {\n    let x;\n}\n".repeat(300),
        Some(LanguageId::Rust),
    );
    let first = over(&editor, 0, cx);
    let top =
        |cx: &mut VisualTestContext| editor.read_with(cx, |editor, _| editor.scroll_position().1);
    // The pixels of a trackpad, as many as it says.
    let turn = |pixels: f32| ScrollEvent {
        position: first,
        delta: ScrollDelta::Pixels(point(px(0.), px(-pixels))),
        ..Default::default()
    };
    cx.simulate_event(turn(220.));
    frame(cx);
    assert_eq!(top(cx), 220.);
    // Far past the end and back before a frame is drawn: back from the end, not from there.
    cx.simulate_event(turn(1e6));
    frame(cx);
    let end = top(cx);
    cx.update(|window, cx| {
        for event in [turn(1e6), turn(-44.)] {
            window.dispatch_event(event.to_platform_input(), cx);
        }
    });
    frame(cx);
    assert_eq!(top(cx), end - 44.);
    editor.update(cx, |editor, cx| editor.set_scroll_position(0., 0., cx));
    frame(cx);
    // The arrow shows under the pointer beside the line's number.
    let arrow = first - point(px(15.), px(0.));
    cx.simulate_mouse_move(arrow, None, Modifiers::none());
    frame(cx);
    for want in [&[(0, 1)][..], &[]] {
        cx.simulate_click(arrow, Modifiers::none());
        frame(cx);
        assert_eq!(folds(&editor, cx), want);
    }
}

/// No command panics on a text of any shape, and Undo brings it back.
#[gpui::test]
fn every_command_survives_odd_documents(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "", Some(LanguageId::Rust));
    for (i, source) in [
        "",
        "\n",
        "x",
        "a\r\nb\r\n",
        "\t\t\n\t\n",
        "👍🏽 e\u{301} 日本語\n🇩🇪\n",
        "{[(\"'`\n",
        "    \n    \n",
        RUST,
    ]
    .into_iter()
    .enumerate()
    {
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        document.update(cx, |document, cx| {
            document.set_language((i % 2 == 0).then_some(LanguageId::Rust), cx);
            document.set_text(source, cx);
        });
        cx.run_until_parked();
        let before = text(&editor, cx);
        let depth = document.read_with(cx, |document, _| document.buffer().undo_depth());
        for offset in [0, 1, 2, 3, 20, before.len()] {
            editor.update(cx, |editor, cx| {
                editor.set_selections(SelectionSet::cursor(offset), cx)
            });
            for (_, command) in command_actions() {
                cx.update(|window, cx| window.dispatch_action(command.boxed_clone(), cx));
            }
            run(Newline, cx);
            typed("é😀", cx);
        }
        while document.read_with(cx, |document, _| document.buffer().undo_depth()) > depth {
            cx.dispatch_action(Undo);
        }
        assert_eq!(text(&editor, cx), before);
    }
}

#[gpui::test]
fn tiny_and_zero_sized_windows_render_and_edit(cx: &mut TestAppContext) {
    let lines: String = (0..200)
        .map(|i| format!("\tline {i} {}\n", "x".repeat(i)))
        .collect();
    let (editor, cx) = open(cx, &lines, Some(LanguageId::Rust));
    for (width, height) in [(1., 1.), (0., 0.), (30., 10.), (5000., 3.), (3., 5000.)] {
        cx.simulate_resize(size(px(width), px(height)));
        run(PageDown, cx);
        run(MoveDocumentEnd, cx);
        typed("q", cx);
        run(PageUp, cx);
    }
    assert!(text(&editor, cx).ends_with("\nqqqqq"));
}

/// A formatter, a rename and a language server change the text of no view in particular: undoing
/// that leaves the caret where the person has it, not where they typed last.
#[gpui::test]
fn undoing_an_edit_from_outside_keeps_the_caret(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "ˇone\ntwo\nthree\n", None);
    typed("x", cx);
    let document = editor.read_with(cx, |editor, _| editor.document().clone());
    put(&editor, "xone\ntwo\nthrˇee\n", cx);
    document.update(cx, |document, cx| {
        assert!(document.edit(ChangeSet::replace(5..8, "second"), cx));
    });
    assert_eq!(shown(&editor, cx), "xone\nsecond\nthrˇee\n");
    keys("cmd-z", cx);
    assert_eq!(shown(&editor, cx), "xone\ntwo\nthrˇee\n");
    run(Redo, cx);
    assert_eq!(shown(&editor, cx), "xone\nsecond\nthrˇee\n");
    keys("cmd-z", cx);
    document.update(cx, |document, cx| {
        assert!(document.set_text("one\ntwo\nthree\n", cx));
    });
    assert_eq!(shown(&editor, cx), "one\ntwo\nthrˇee\n");
    keys("cmd-z", cx);
    assert_eq!(shown(&editor, cx), "xone\ntwo\nthrˇee\n");
    // What was typed still brings its own caret back.
    keys("cmd-z", cx);
    assert_eq!(shown(&editor, cx), "ˇone\ntwo\nthree\n");
}

/// The final newline that a save adds goes in after the caret: the person goes on with the line.
#[gpui::test]
fn a_final_newline_from_a_save_leaves_the_caret(cx: &mut TestAppContext) {
    let dir = glint_platform::temp::run_dir("glint-editor-final-newline");
    std::fs::create_dir_all(&dir).expect("a folder");
    let (editor, cx) = open(cx, "one\ntwoˇ", None);
    let document = editor.read_with(cx, |editor, _| editor.document().clone());
    let options = SaveOptions {
        insert_final_newline: true,
        ..SaveOptions::default()
    };
    let path = dir.join("a.txt");
    let save = document.update(cx, |document, cx| document.save_as(path, options, cx));
    cx.run_until_parked();
    cx.foreground_executor().block_test(save).expect("saved");
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(shown(&editor, cx), "one\ntwoˇ\n");
}

/// Marks and places past the end of the text, or reversed.
#[gpui::test]
fn out_of_range_hunks_diagnostics_and_go_to(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "one\ntwo\n", None);
    let document = editor.read_with(cx, |editor, _| editor.document().clone());
    document.update(cx, |document, cx| {
        document.set_diff_hunks(
            vec![
                GutterHunk::new(HunkKind::Added, 1..500),
                GutterHunk::new(HunkKind::Deleted, 900..900),
                GutterHunk::new(HunkKind::Modified, 7..3),
            ],
            cx,
        );
        document.set_diagnostics(
            vec![
                Diagnostic::new(0..10_000, Severity::Hint, "the whole file"),
                Diagnostic::new(5000..2, Severity::Error, "backwards"),
                Diagnostic::new(1..2, Severity::Warning, "w"),
            ],
            cx,
        );
    });
    frame(cx);
    editor.update(cx, |editor, cx| editor.go_to(0, 0, cx));
    assert_eq!(shown(&editor, cx), "ˇone\ntwo\n");
    editor.update(cx, |editor, cx| editor.go_to(usize::MAX, usize::MAX, cx));
    assert_eq!(shown(&editor, cx), "one\ntwo\nˇ");
    editor.update(cx, |editor, cx| {
        editor.reveal_range(usize::MAX - 1..usize::MAX, cx);
        editor.select_range(9..2, cx);
    });
    frame(cx);
    run(NextProblem, cx);
    run(PreviousProblem, cx);
    typed("x", cx);
    assert!(text(&editor, cx).contains('x'));
}

/// A line of 5 MB draws and takes typing: laying it out character by character would take
/// minutes.
///
/// Budget (`cargo perf-test`): under 6 s (a laptop takes a fraction of a second, a two-core CI
/// runner about two). One iteration a process: a second would find the line laid out.
#[glint_perf_macros::perf(iterations = 1)]
#[gpui::test]
fn a_huge_line_draws_quickly_and_takes_typing(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, &"abc ".repeat(1_250_000), None);
    keys("end", cx);
    typed("Z", cx);
    let scrolled = editor.read_with(cx, |editor, _| editor.scroll_position().0);
    assert!(scrolled > 0., "to the caret");
    assert!(text(&editor, cx).ends_with(" Z"));
}
