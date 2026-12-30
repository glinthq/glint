//! Glint's own keys in the app's window, as in VS Code: that a key reaches its command, in the text
//! and in the fields over it. What the commands do is tested in glint-text and glint-editor.

extern crate gpui_kit as gpui;

use glint_app::workspace::Workspace;
use glint_base::item::OpenMode;
use glint_editor::{Editor, test_support};
use glint_platform::timing::HANG_GUARD;
use glint_tabs::items::editor::EditorItem;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext, point, px};

use crate::common::*;

/// A window on a project of one file, opened.
fn window_on<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
    text: &str,
) -> (
    Project,
    Entity<Workspace>,
    Entity<EditorItem>,
    &'a mut VisualTestContext,
) {
    let project = Project::new(&[(name, text)]);
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let item = open(&project.path(name), OpenMode::Permanent, &workspace, cx);
    (project, workspace, item, cx)
}

fn open_editors(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
    cx.update(|_, cx| workspace.read(cx).items_of::<EditorItem>(cx).len())
}

fn editor(item: &Entity<EditorItem>, cx: &mut VisualTestContext) -> Entity<Editor> {
    cx.update(|_, cx| item.read(cx).editor().clone())
}

/// Puts marked text into the file: `ˇ` is a caret, `«…»` a selection.
fn put(item: &Entity<EditorItem>, text: &str, cx: &mut VisualTestContext) {
    test_support::put(&editor(item, cx), text, cx);
}

/// The file's text with its carets and selections marked.
fn shown(item: &Entity<EditorItem>, cx: &mut VisualTestContext) -> String {
    test_support::shown(&editor(item, cx), cx)
}

fn is_dirty(item: &Entity<EditorItem>, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, cx| item.read(cx).document(cx).read(cx).is_dirty())
}

/// The caret's line and column, as the status bar shows them.
fn position(item: &Entity<EditorItem>, cx: &mut VisualTestContext) -> (usize, usize) {
    cx.update(|_, cx| item.read(cx).editor().read(cx).cursor_position(cx))
}

fn title(item: &Entity<EditorItem>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| item.read(cx).editor().read(cx).title(cx).to_string())
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|clip| clip.text())
}

/// Rows of a file: marked text, the keys, and the marked text they leave. `>id` in place of keys
/// runs a command that has none.
type Rows<'a> = &'a [(&'a str, &'a str, &'a str)];

/// Presses each row's keys in its file and says every row that ends otherwise.
fn keys_run_their_commands<'a>(
    files: &[(&str, Rows)],
    cx: &'a mut TestAppContext,
) -> (Project, Entity<Workspace>, &'a mut VisualTestContext) {
    let empty: Vec<(&str, &str)> = files.iter().map(|(name, _)| (*name, "")).collect();
    let project = Project::new(&empty);
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let mut wrong = Vec::new();
    for (name, rows) in files {
        let item = open(&project.path(name), OpenMode::Permanent, &workspace, cx);
        for (start, pressed, want) in *rows {
            put(&item, start, cx);
            // The syntax tree of the new text, which some commands ask.
            settle(cx);
            match pressed.strip_prefix('>') {
                Some(id) => cx.update(|window, cx| {
                    workspace.update(cx, |ws, cx| ws.run_command(id, window, cx))
                }),
                None => keys(pressed, cx),
            }
            let got = shown(&item, cx);
            if got != *want {
                wrong.push(format!(
                    "{name}: {pressed} on {start:?}: {got:?}, not {want:?}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    (project, workspace, cx)
}

#[gpui_kit::test]
fn editing_keys_run_their_commands(cx: &mut TestAppContext) {
    keys_run_their_commands(
        &[
            (
                "a.txt",
                &[
                    ("e\u{301}x👍🏽ˇ", "backspace", "e\u{301}xˇ"),
                    ("abˇc", "ctrl-h", "aˇc"),
                    ("aˇbc", "ctrl-d", "aˇc"),
                    ("foo.barˇ", "alt-backspace", "foo.ˇ"),
                    ("    ˇabc", "cmd-backspace", "ˇabc"),
                    ("aˇbc\ndef", "ctrl-k", "aˇ\ndef"),
                    ("aˇ\ndef", "ctrl-k", "aˇdef"),
                    ("aˇb\ndef", "ctrl-j", "aˇb def"),
                    ("aˇbc", "ctrl-t", "baˇc"),
                    ("one\ntˇwo", "alt-up", "tˇwo\none"),
                    ("oˇne\ntwo", "alt-down", "two\noˇne"),
                    ("oˇne", "shift-alt-up", "oˇne\none"),
                    ("oˇne", "shift-alt-down", "one\noˇne"),
                    ("one\nthˇree\ntwo", "shift-cmd-k", "one\ntwˇo"),
                    ("  aˇb", "cmd-enter", "  ab\n  ˇ"),
                    ("  aˇb", "shift-cmd-enter", "  ˇ\n  ab"),
                    ("ˇa  \nb\t", "cmd-k cmd-x", "ˇa\nb"),
                    ("ˇ", "a cmd-z", "ˇ"),
                    ("ˇ", "a cmd-z shift-cmd-z", "aˇ"),
                    // A move of the caret between two letters makes them two steps.
                    ("ˇ", "a left b cmd-z", "ˇa"),
                    // Without a selection, the whole line.
                    ("oˇne\ntwo", "cmd-c down cmd-v", "one\none\ntˇwo"),
                    ("one\ntˇwo\nthree", "cmd-x", "one\ntˇhree"),
                    // A chord that names no command: its second key is nothing by itself.
                    ("aˇ", "b cmd-k cmd-z", "abˇ"),
                    ("«a»", "cmd-c cmd-k cmd-v", "«a»"),
                    ("aˇ", "cmd-k a", "aˇ"),
                ],
            ),
            (
                "a.rs",
                &[
                    ("fn a() {ˇ}", "enter", "fn a() {\n    ˇ\n}"),
                    ("aˇb", "tab", "a   ˇb"),
                    ("«a\nb»", "tab", "«    a\n    b»"),
                    ("«    a\n    b»", "shift-tab", "«a\nb»"),
                    ("aˇ\nb", "cmd-]", "    aˇ\nb"),
                    ("    aˇ\nb", "cmd-[", "aˇ\nb"),
                    (
                        "{\n«    x;\n\n    y;\n»}",
                        "cmd-/",
                        "{\n«    // x;\n\n    // y;\n»}",
                    ),
                    ("aˇ", "cmd-k cmd-c", "// aˇ"),
                    ("// aˇ", "cmd-k cmd-u", "aˇ"),
                    ("let x = «1»;", "shift-alt-a", "let x = /* «1» */;"),
                ],
            ),
            // The language's own rules for Enter and comments.
            (
                "a.py",
                &[
                    ("def f():ˇ", "enter", "def f():\n    ˇ"),
                    ("xˇ = 1", "cmd-/", "# xˇ = 1"),
                ],
            ),
            ("a.ts", &[("/**ˇ", "enter", "/**\n * ˇ")]),
        ],
        cx,
    );
}

#[gpui_kit::test]
fn caret_and_selection_keys_run_their_commands(cx: &mut TestAppContext) {
    let (project, workspace, cx) = keys_run_their_commands(
        &[
            (
                "a.txt",
                &[
                    ("ˇe\u{301}👨‍👩‍👧z", "right", "e\u{301}ˇ👨‍👩‍👧z"),
                    ("ˇe\u{301}👨‍👩‍👧z", "right right", "e\u{301}👨‍👩‍👧ˇz"),
                    ("abˇc", "left", "aˇbc"),
                    ("ˇabc", "ctrl-f", "aˇbc"),
                    ("abˇc", "ctrl-b", "aˇbc"),
                    ("aˇbc\nabc", "ctrl-n", "abc\naˇbc"),
                    ("abc\naˇbc", "ctrl-p", "aˇbc\nabc"),
                    ("abˇc\nd", "ctrl-a", "ˇabc\nd"),
                    ("abˇc\nd", "ctrl-e", "abcˇ\nd"),
                    ("    abˇc", "cmd-left", "    ˇabc"),
                    ("ˇfoo.bar  baz", "alt-right", "fooˇ.bar  baz"),
                    ("fooˇ.bar  baz", "alt-right", "foo.barˇ  baz"),
                    ("foo.bar  bazˇ", "alt-left", "foo.bar  ˇbaz"),
                    ("fooBarˇ", "ctrl-alt-left", "fooˇBar"),
                    ("a\nˇb\nc", "cmd-down", "a\nb\ncˇ"),
                    ("a\nˇb", "cmd-a", "«a\nb»"),
                    ("aˇbc\nabc\nabc", "alt-cmd-down x", "axˇbc\naxˇbc\nabc"),
                    // Above the first line there is no room for a caret.
                    ("aˇbc\nabc", "alt-cmd-down alt-cmd-up", "aˇbc\naˇbc"),
                    ("aˇbc\nabc", "shift-alt-cmd-down", "aˇbc\naˇbc"),
                    ("«ab\ncd\ne»f\ng", "shift-alt-i", "abˇ\ncdˇ\neˇf\ng"),
                    ("fˇoo Foo foobar foo", "cmd-d", "«foo» Foo foobar foo"),
                    (
                        "fˇoo Foo foobar foo",
                        "cmd-d cmd-d",
                        "«foo» Foo foobar «foo»",
                    ),
                    ("ˇab ab ab", "cmd-d cmd-d cmd-d cmd-u", "«ab» «ab» ab"),
                    ("ˇab x ab y ab", "shift-cmd-l", "«ab» x «ab» y «ab»"),
                    // ⌘L opens the agent's chat, as in Cursor.
                    ("oˇne\ntwo", ">expandLineSelection", "«one\n»two"),
                    // Escape leaves the first selection, a second one only its caret.
                    ("ab ˇab", "cmd-d cmd-d escape", "ab «ab»"),
                    ("ab ˇab", "cmd-d cmd-d escape escape", "ab abˇ"),
                ],
            ),
            (
                "a.rs",
                &[
                    ("fn a() ˇ{ b(); }", "shift-cmd-\\", "fn a() { b(); ˇ}"),
                    (
                        "fn a() { let xˇyz = 1; }",
                        "ctrl-shift-cmd-right",
                        "fn a() { let «xyz» = 1; }",
                    ),
                    (
                        "fn a() { let xˇyz = 1; }",
                        "ctrl-shift-cmd-right ctrl-shift-cmd-right",
                        "fn a() { «let xyz = 1;» }",
                    ),
                    (
                        "fn a() { let xˇyz = 1; }",
                        "ctrl-shift-cmd-right ctrl-shift-cmd-right ctrl-shift-cmd-left",
                        "fn a() { let «xyz» = 1; }",
                    ),
                ],
            ),
        ],
        cx,
    );

    // By what the window shows.
    let item = open(&project.path("a.txt"), OpenMode::Permanent, &workspace, cx);
    put(&item, &format!("ˇ{}", "line\n".repeat(200)), cx);
    keys("pagedown", cx);
    let (line, _) = position(&item, cx);
    assert!((10..190).contains(&line), "a page down went to line {line}");
}

/// ⌘S writes the file as its settings say, with the same text left in the window; undo and redo
/// leave the saved text and come back to it.
#[gpui_kit::test]
fn cmd_s_writes_by_the_files_settings_and_marks_it_saved(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "a  \nb\t\n\n\n")]);
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    cx.update(|_, cx| {
        glint_base::config::set_user_settings_text(
            r#"{ "files.trimTrailingWhitespace": true, "files.insertFinalNewline": true, "files.trimFinalNewlines": true }"#,
            cx,
        )
    });
    settle(cx);
    let item = open(&project.path("a.txt"), OpenMode::Permanent, &workspace, cx);

    // A file nobody changed is written by them too, as in VS Code.
    keys("cmd-s", cx);
    settle(cx);
    assert_eq!(project.read("a.txt"), "a\nb\n");
    assert_eq!(shown(&item, cx), "ˇa\nb\n");
    assert!(!is_dirty(&item, cx));

    keys("cmd-z", cx);
    assert_eq!(
        shown(&item, cx),
        "ˇa  \nb\t\n\n\n",
        "the trimming is one step"
    );
    assert!(is_dirty(&item, cx));
    keys("shift-cmd-z", cx);
    assert!(!is_dirty(&item, cx), "the saved text again");

    put(&item, "ˇabc", cx);
    keys("x cmd-s", cx);
    settle(cx);
    assert_eq!(project.read("a.txt"), "xabc\n");
    assert_eq!(shown(&item, cx), "xˇabc\n");
    assert!(!is_dirty(&item, cx));
}

/// Whether the find bar is open, its query and how many matches it counts.
fn find_bar(item: &Entity<EditorItem>, cx: &mut VisualTestContext) -> (bool, String, usize) {
    let editor = editor(item, cx);
    cx.update(|_, cx| {
        let editor = editor.read(cx);
        (
            editor.is_find_open(),
            editor.find_query().to_string(),
            editor.find_match_count(),
        )
    })
}

#[gpui_kit::test]
fn find_keys_seed_step_and_close(cx: &mut TestAppContext) {
    let (_project, _workspace, item, cx) = window_on(cx, "a.txt", "");

    // The word at the caret is the query, and Enter goes on from it.
    put(&item, "alˇpha beta alpha beta alpha", cx);
    keys("cmd-f", cx);
    assert_eq!(find_bar(&item, cx), (true, "alpha".into(), 3));
    for (pressed, want) in [
        ("enter", "alpha beta «alpha» beta alpha"),
        ("cmd-g", "alpha beta alpha beta «alpha»"),
        ("cmd-g", "«alpha» beta alpha beta alpha"),
        ("shift-cmd-g", "alpha beta alpha beta «alpha»"),
    ] {
        keys(pressed, cx);
        assert_eq!(shown(&item, cx), want, "{pressed}");
    }
    keys("escape z", cx);
    assert!(!find_bar(&item, cx).0);
    assert_eq!(
        shown(&item, cx),
        "alpha beta alpha beta zˇ",
        "the text has the focus again"
    );

    // Without the bar, the last query.
    put(&item, "ˇbeta alpha", cx);
    keys("cmd-g", cx);
    assert_eq!(shown(&item, cx), "beta «alpha»");

    put(&item, "foo «bar baz»\nqux", cx);
    keys("cmd-f", cx);
    assert_eq!(find_bar(&item, cx).1, "bar baz", "the selection");
    keys("escape", cx);

    // Typing a query selects the first match from the caret on; Escape leaves it selected.
    put(&item, "two oˇne two three two", cx);
    keys("cmd-f", cx);
    typed("two", cx);
    assert_eq!(find_bar(&item, cx), (true, "two".into(), 3));
    keys("escape", cx);
    assert_eq!(shown(&item, cx), "two one «two» three two");
    keys("cmd-f alt-enter", cx);
    assert_eq!(shown(&item, cx), "«two» one «two» three «two»");
}

#[gpui_kit::test]
fn replace_keys_replace_one_all_and_by_regex(cx: &mut TestAppContext) {
    let (_project, _workspace, item, cx) = window_on(cx, "a.txt", "");
    let text = |cx: &mut VisualTestContext| shown(&item, cx).replace(['ˇ', '«', '»'], "");

    put(&item, "ˇa1 a2 A3", cx);
    keys("alt-cmd-f", cx);
    typed("a", cx);
    assert_eq!(find_bar(&item, cx), (true, "a".into(), 3));
    keys("alt-cmd-c", cx);
    assert_eq!(find_bar(&item, cx).2, 2, "in the same case");
    keys("alt-cmd-c", cx);

    // Tab goes to the other field, where Enter replaces the match that is selected.
    keys("tab b enter", cx);
    assert_eq!(text(cx), "b1 a2 A3");
    keys("alt-cmd-enter", cx);
    assert_eq!(text(cx), "b1 b2 b3");
    focus(&item, cx);
    keys("cmd-z", cx);
    assert_eq!(text(cx), "b1 a2 A3", "one step for all");

    keys("alt-cmd-f alt-cmd-r cmd-a", cx);
    typed(r"a(\d)", cx);
    assert_eq!(find_bar(&item, cx).2, 2);
    keys("tab cmd-a", cx);
    typed("c$1", cx);
    keys("alt-cmd-enter", cx);
    assert_eq!(text(cx), "b1 c2 c3");
}

/// What is typed in the find bar's field, and its keys, stay there.
#[gpui_kit::test]
fn keys_in_the_find_input_edit_the_query(cx: &mut TestAppContext) {
    let (project, _workspace, item, cx) = window_on(cx, "a.txt", "");
    put(&item, "hello\nworldˇ\n", cx);
    keys("cmd-f", cx);
    typed("wor", cx);
    let text = "hello\n«wor»ld\n";
    assert_eq!(shown(&item, cx), text);
    // Keys of the editor's commands do nothing to the text.
    keys("left alt-up cmd-/ shift-cmd-k", cx);
    assert_eq!(shown(&item, cx), text);

    keys("cmd-a cmd-c", cx);
    assert_eq!(clipboard(cx).as_deref(), Some("wor"));
    typed("xy", cx);
    keys("backspace", cx);
    assert_eq!(find_bar(&item, cx).1, "x");
    keys("cmd-v", cx);
    assert_eq!(find_bar(&item, cx).1, "xwor");
    keys("cmd-a cmd-x", cx);
    assert_eq!(find_bar(&item, cx).1, "");
    // ⌘Enter is a line break in the query, in VS Code too, and ⌘Z undoes the field.
    keys("cmd-enter o cmd-z", cx);
    assert_eq!(
        shown(&item, cx).replace(['«', '»', 'ˇ'], ""),
        "hello\nworld\n"
    );

    keys("cmd-s", cx);
    settle(cx);
    assert_eq!(project.read("a.txt"), "hello\nworld\n");
}

#[gpui_kit::test]
fn go_to_line_clamps_and_counts_from_the_end(cx: &mut TestAppContext) {
    let (_project, _workspace, item, cx) = window_on(cx, "a.txt", "");
    for (query, want) in [
        ("2", "one\nˇtwo\nthree"),
        ("2:3", "one\ntwˇo\nthree"),
        ("2:99", "one\ntwoˇ\nthree"),
        ("999", "one\ntwo\nˇthree"),
        ("-1", "one\ntwo\nˇthree"),
    ] {
        put(&item, "ˇone\ntwo\nthree", cx);
        keys("ctrl-g", cx);
        typed(query, cx);
        keys("enter", cx);
        assert_eq!(shown(&item, cx), want, "{query}");
    }
    keys("z", cx);
    assert_eq!(
        shown(&item, cx),
        "one\ntwo\nzˇthree",
        "the text has the focus again"
    );
}

#[gpui_kit::test]
fn quick_open_opens_a_file_and_its_line(cx: &mut TestAppContext) {
    let project = Project::new(&[("main.rs", "a\nb\n"), ("other.rs", "x\ny\nz\n")]);
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let index = cx.update(|_, cx| {
        let project = workspace.read(cx).project().expect("a project");
        project.read(cx).index().clone()
    });
    assert!(index.wait_ready(HANG_GUARD));
    cx.run_until_parked();
    for (query, name, want) in [
        ("other.rs:3", "other.rs", "x\ny\nqˇz\n"),
        ("main.rs", "main.rs", "qˇa\nb\n"),
    ] {
        keys("cmd-p", cx);
        typed(query, cx);
        settle(cx);
        keys("enter", cx);
        settle(cx);
        let item = active_editor(&workspace, cx);
        assert_eq!(title(&item, cx), name);
        keys("q", cx);
        assert_eq!(shown(&item, cx), want, "{query}: its line, with the focus");
    }
}

#[gpui_kit::test]
fn the_palette_runs_a_command_on_the_editor(cx: &mut TestAppContext) {
    let (_project, workspace, item, cx) = window_on(cx, "a.rs", "");
    let is_open =
        |cx: &mut VisualTestContext| cx.update(|_, cx| workspace.read(cx).popup().is_some());
    put(&item, "ˇone\ntwo", cx);
    keys("shift-cmd-p", cx);
    // Its field keeps the keys that would edit the text.
    keys("a b cmd-a c backspace cmd-z alt-down cmd-a", cx);
    assert_eq!(shown(&item, cx), "ˇone\ntwo");
    assert!(is_open(cx));

    // Several commands match. The best one stays the chosen one when the rows come again.
    typed("delete line", cx);
    settle(cx);
    keys("enter", cx);
    settle(cx);
    assert!(!is_open(cx));
    keys("z", cx);
    assert_eq!(shown(&item, cx), "zˇtwo");
}

#[gpui_kit::test]
fn closing_a_dirty_tab_asks_and_does_what_is_answered(cx: &mut TestAppContext) {
    let (project, workspace, item, cx) = window_on(cx, "a.txt", "old\n");
    let path = project.path("a.txt");
    // The window alone keeps the document, or reopening would find it changed.
    drop(item);
    let close = |answer: &str, cx: &mut VisualTestContext| {
        keys("cmd-w", cx);
        assert!(cx.has_pending_prompt(), "{answer}: no question");
        cx.simulate_prompt_answer(answer);
        settle(cx);
    };
    keys("x", cx);
    close("Cancel", cx);
    assert_eq!(open_editors(&workspace, cx), 1);

    close("Don't Save", cx);
    assert_eq!(open_editors(&workspace, cx), 0);
    assert_eq!(project.read("a.txt"), "old\n");
    let item = open(&path, OpenMode::Permanent, &workspace, cx);
    assert_eq!(
        shown(&item, cx),
        "ˇold\n",
        "the file, not the text that was given up"
    );
    assert!(!is_dirty(&item, cx));
    drop(item);

    keys("x", cx);
    close("Save", cx);
    assert_eq!(open_editors(&workspace, cx), 0);
    assert_eq!(project.read("a.txt"), "xold\n");
}

/// Whether the window's keys work: ⌘P opens its popup.
fn hears_keys(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    keys("cmd-p", cx);
    cx.update(|_, cx| workspace.read(cx).popup().is_some())
}

/// The tab in front has the keyboard, however another one closed, and the window itself after a
/// popup. With the keyboard in a text that is gone, no key works, the window's own neither.
#[gpui_kit::test]
fn the_tab_in_front_has_the_keyboard_however_another_closes(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", ""), ("b.txt", "")]);
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let show = |name: &str, cx: &mut VisualTestContext| {
        open(&project.path(name), OpenMode::Permanent, &workspace, cx)
    };
    let next = show("a.txt", cx);
    let mut silent = Vec::new();
    for way in [
        "its key",
        "Don't Save",
        "Save",
        "its ×",
        "× behind",
        "its menu",
    ] {
        let closing = show("b.txt", cx);
        let slot = ("tab-slot", closing.entity_id().as_u64());
        drop(closing);
        if way == "× behind" {
            show("a.txt", cx);
        }
        frame(cx);
        match way {
            "its key" => keys("cmd-w", cx),
            "its ×" | "× behind" => {
                let tab = cx.update(|window, _| window.find(slot).bounds());
                let cross = point(tab.right() - px(15.), tab.center().y);
                cx.simulate_mouse_move(cross, None, Modifiers::default());
                cx.simulate_click(cross, Modifiers::default());
            }
            "its menu" => {
                cx.update(|window, cx| window.right_click(slot, cx));
                frame(cx);
                cx.update(|window, cx| window.within("popup-menu").click(0_usize, cx));
            }
            answer => {
                keys("x cmd-w", cx);
                cx.simulate_prompt_answer(answer);
            }
        }
        settle(cx);
        assert_eq!(open_editors(&workspace, cx), 1, "{way}");
        keys("z", cx);
        if shown(&next, cx) != "zˇ" {
            silent.push(way);
        }
        focus(&next, cx);
        keys("cmd-z", cx);
    }

    // By itself, under an open popup.
    let closing = show("b.txt", cx).entity_id();
    keys("cmd-p", cx);
    cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.close_item(closing, window, cx)));
    keys("escape", cx);
    if !hears_keys(&workspace, cx) {
        silent.push("under a popup");
    }
    keys("escape", cx);

    // By itself, under the menu of another tab: the menu goes too, for the keyboard is not its own.
    let closing = show("b.txt", cx).entity_id();
    frame(cx);
    let slot = ("tab-slot", next.entity_id().as_u64());
    cx.update(|window, cx| window.right_click(slot, cx));
    frame(cx);
    let menu = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            workspace
                .read(cx)
                .active_pane()
                .read(cx)
                .context_menu_open()
        })
    };
    assert!(menu(cx));
    cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.close_item(closing, window, cx)));
    settle(cx);
    assert!(!menu(cx));
    if !hears_keys(&workspace, cx) {
        silent.push("under a menu");
    }
    keys("escape", cx);

    show("b.txt", cx);
    keys("cmd-k cmd-w", cx);
    assert_eq!(open_editors(&workspace, cx), 0);
    if !hears_keys(&workspace, cx) {
        silent.push("all at once");
    }
    assert_eq!(silent, [""; 0]);
}

/// A window with no folder: a panel that closes with its only tab gives the keyboard to the file.
/// The welcome page takes the place of the last file and of the panels: the window itself has the
/// keyboard then, whichever of them had it.
#[gpui_kit::test]
fn the_welcome_page_leaves_the_keyboard_to_the_window(cx: &mut TestAppContext) {
    let (workspace, cx) = window(None, options(), cx);
    for closes_from in ["the file", "a panel"] {
        run("workbench.action.files.newUntitledFile", &workspace, cx);
        let file = active_editor(&workspace, cx);
        run("workbench.actions.view.problems", &workspace, cx);
        keys("cmd-w z", cx);
        assert_eq!(shown(&file, cx), "zˇ");
        drop(file);
        if closes_from == "a panel" {
            run("workbench.actions.view.problems", &workspace, cx);
        }
        keys("cmd-k cmd-w", cx);
        cx.simulate_prompt_answer("Don't Save");
        settle(cx);
        assert_eq!(open_editors(&workspace, cx), 0);
        assert!(hears_keys(&workspace, cx), "{closes_from}");
        keys("escape", cx);
    }
}

/// A split shows the same document with the caret where it was, and edits in one show in the other.
#[gpui_kit::test]
fn a_split_shows_the_same_document_and_closes_without_asking(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "one\ntwo\n"), ("b.txt", "b\n")]);
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let left = open(&project.path("a.txt"), OpenMode::Preview, &workspace, cx);
    put(&left, "one\ntˇwo\n", cx);
    keys("cmd-\\", cx);
    settle(cx);
    let right = active_editor(&workspace, cx);
    assert_ne!(right, left);
    assert_eq!(shown(&right, cx), "one\ntˇwo\n");

    // The new split has the focus; a caret behind the edit goes with its text.
    keys("cmd-up x", cx);
    assert_eq!(shown(&right, cx), "xˇone\ntwo\n");
    assert_eq!(shown(&left, cx), "xone\ntˇwo\n");
    focus(&left, cx);
    keys("cmd-z", cx);
    assert_eq!(shown(&right, cx), "ˇone\ntwo\n", "one history for both");

    // The edits made the preview tab stay: the next file opens beside it.
    open(&project.path("b.txt"), OpenMode::Preview, &workspace, cx);
    assert_eq!(open_editors(&workspace, cx), 3);
    keys("cmd-w", cx);

    // One of two views of a changed file closes without a question.
    keys("y cmd-w", cx);
    settle(cx);
    assert!(!cx.has_pending_prompt());
    assert_eq!(open_editors(&workspace, cx), 1);
    assert_eq!(shown(&right, cx), "yˇone\ntwo\n");
}

#[gpui_kit::test]
fn fold_keys_hide_and_show_and_move_the_caret(cx: &mut TestAppContext) {
    let (_project, _workspace, item, cx) = window_on(cx, "a.rs", "");
    let editor = editor(&item, cx);
    let folds = |cx: &mut VisualTestContext| cx.update(|_, cx| editor.read(cx).folded_rows());
    let text = "fn a() {\n    leˇt x = 1;\n}\nfn b() {\n    y();\n}\n";
    put(&item, text, cx);
    settle(cx);

    // The caret leaves the hidden lines for the line that stays.
    keys("alt-cmd-[", cx);
    assert_eq!(folds(cx), [(0, 1)]);
    let folded = text.replace('ˇ', "").replace("a() {", "a() {ˇ");
    assert_eq!(shown(&item, cx), folded);
    // The arrows step over them.
    keys("down", cx);
    assert_eq!(position(&item, cx).0, 3);
    keys("up alt-cmd-]", cx);
    assert_eq!(folds(cx), []);

    for (pressed, want) in [
        ("cmd-k cmd-0", vec![(0, 1), (3, 4)]),
        ("cmd-k cmd-j", vec![]),
        ("cmd-k cmd-l", vec![(0, 1)]),
        ("cmd-k cmd-l", vec![]),
    ] {
        keys(pressed, cx);
        assert_eq!(folds(cx), want, "{pressed}");
    }
}

/// A file with CRLF: what is typed, pasted and copied has it too.
#[gpui_kit::test]
fn a_crlf_file_saves_and_copies_with_crlf(cx: &mut TestAppContext) {
    let (project, _workspace, _item, cx) = window_on(cx, "a.txt", "one\r\ntwo\r\n");
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("x\r\ny".into()));
    keys("ctrl-e enter cmd-v cmd-s", cx);
    settle(cx);
    assert_eq!(project.read("a.txt"), "one\r\nx\r\ny\r\ntwo\r\n");
    keys("cmd-c", cx);
    assert_eq!(clipboard(cx).as_deref(), Some("y\r\n"));
}

#[gpui_kit::test]
fn an_untitled_file_is_saved_through_a_path_dialog(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let new_file = |text: &str, cx: &mut VisualTestContext| {
        keys("cmd-n", cx);
        settle(cx);
        typed(text, cx);
    };
    let choose = |name: Option<&str>, cx: &mut VisualTestContext| {
        settle(cx);
        assert!(cx.did_prompt_for_new_path(), "no dialog for {name:?}");
        let path = name.map(|name| project.path(name));
        cx.simulate_new_path_selection(move |_| path);
        settle(cx);
    };

    // Closed and to be saved, but the dialog is cancelled: the tab stays.
    new_file("hello", cx);
    keys("cmd-w", cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Save");
    choose(None, cx);
    assert_eq!(open_editors(&workspace, cx), 1);

    keys("cmd-s", cx);
    choose(Some("new.txt"), cx);
    assert_eq!(project.read("new.txt"), "hello");
    let item = active_editor(&workspace, cx);
    assert_eq!(title(&item, cx), "new.txt");
    assert!(!is_dirty(&item, cx));

    // Closed and saved: the tab goes once the file is written.
    new_file("data", cx);
    keys("cmd-w", cx);
    cx.simulate_prompt_answer("Save");
    choose(Some("saved.txt"), cx);
    assert_eq!(project.read("saved.txt"), "data");
    assert_eq!(open_editors(&workspace, cx), 1);
}
