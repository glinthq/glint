//! A language server in the app's window, end to end: its problems, completions, hover and
//! definitions, its references and renames, its quick fixes. The server is a stand-in; what the
//! client makes of real answers is tested in glint-lsp.

extern crate gpui_kit as gpui;

use std::time::Duration;

use glint_app::workspace::Workspace;
use glint_base::item::OpenMode;
use glint_base::tools::ToolId;
use glint_editor::Editor;
use glint_editor::test_support::{put, shown};
use glint_lsp::fake::{FakeLauncher, FakeOptions, FakeServer, Held};
use glint_tabs::items::tools::ProblemsItem;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};

use crate::common::*;

/// A window on a project whose `main.rs` is open, not trusted yet.
fn opened<'a>(
    files: &[(&str, &str)],
    cx: &'a mut TestAppContext,
) -> (
    Project,
    Entity<Workspace>,
    Entity<Editor>,
    &'a mut VisualTestContext,
) {
    let project = Project::new(files);
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    open(
        &project.path("main.rs"),
        OpenMode::Permanent,
        &workspace,
        cx,
    );
    let editor = active_text(&workspace, cx);
    (project, workspace, editor, cx)
}

fn text(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| editor.read(cx).document().read(cx).text().to_string())
}

/// What the text's problems say, and of which words.
fn problems(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<(String, String)> {
    let text = text(editor, cx);
    cx.update(|_, cx| {
        let document = editor.read(cx).document().read(cx);
        let problems = document.diagnostics().iter();
        problems
            .map(|problem| {
                (
                    text[problem.range.clone()].into(),
                    problem.message.to_string(),
                )
            })
            .collect()
    })
}

#[gpui_kit::test]
fn a_language_server_completes_hovers_and_goes_to_definitions(cx: &mut TestAppContext) {
    let source = "fn helper() {}\nfn main() {\n    // FIXME later\n    v\n    helper();\n}\n";
    let (_project, workspace, editor, cx) = opened(&[("main.rs", source)], cx);
    // Not trusted: no server.
    cx.update(|_, cx| {
        let launcher = std::sync::Arc::new(FakeLauncher::new(FakeOptions::default()));
        workspace.update(cx, |ws, cx| ws.lsp_unattended(Some(launcher), cx))
    });
    settle(cx);
    let line = cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.active_language_server(cx)));
    assert_eq!(line, None);

    serve(FakeOptions::default(), &workspace, cx);
    until(cx, "its problem", |cx| !problems(&editor, cx).is_empty());
    let problem = "FIXME: this is not finished fake-ls(W0001)";
    assert_eq!(problems(&editor, cx), [("FIXME".into(), problem.into())]);
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| ws.focus_tool(ToolId::Problems, window, cx))
    });
    cx.run_until_parked();
    let rows = cx.update(|_, cx| {
        let tools = workspace.read(cx).items_of::<ProblemsItem>(cx);
        tools[0].read(cx).tool().read(cx).visible_rows()
    });
    assert!(rows.iter().any(|row| row.contains("FIXME")), "{rows:?}");

    let labels = |cx: &mut VisualTestContext| {
        let list = cx.update(|_, cx| editor.read(cx).completion_labels());
        let (labels, _) = list.unwrap_or_default();
        labels
            .iter()
            .map(|label| label.to_string())
            .collect::<Vec<_>>()
    };
    put(&editor, &source.replace("    v\n", "    vˇ\n"), cx);
    focus(&active_editor(&workspace, cx), cx);
    typed(".", cx);
    until(cx, "completions", |cx| labels(cx).len() > 1);
    typed("pu", cx);
    assert_eq!(labels(cx)[0], "push");
    keys("enter", cx);
    assert!(shown(&editor, cx).contains("    v.pushˇ\n"));

    let call = text(&editor, cx).find("helper();").expect("the call") + 2;
    cx.update(|_, cx| editor.update(cx, |editor, cx| editor.hover_at(call, cx)));
    until(cx, "the hover", |cx| {
        let hover = cx
            .update(|_, cx| editor.read(cx).hover_markdown())
            .flatten();
        hover.is_some_and(|text| text.contains("**helper**"))
    });
    caret_in("helper();", &editor, cx);
    keys("f12", cx);
    until(cx, "the definition", |cx| {
        shown(&editor, cx).starts_with("fn «helper»() {}")
    });
}

/// The references are listed by file. A rename makes its edits in the open file, which stays
/// unsaved, and on the disk where no tab shows the file.
#[gpui_kit::test]
fn a_language_server_finds_references_and_renames(cx: &mut TestAppContext) {
    let source = "fn helper() {}\nfn main() {\n    helper();\n    helper();\n}\n";
    let closed = "pub fn uses() {\n    helper();\n}\n";
    let (project, workspace, editor, cx) = opened(&[("main.rs", source), ("lib.rs", closed)], cx);
    serve(FakeOptions::default(), &workspace, cx);
    caret_in("helper();", &editor, cx);
    keys("shift-f12", cx);
    until(cx, "the references", |cx| {
        cx.update(|_, cx| workspace.read(cx).locations_picker().is_some())
    });
    let rows = cx.update(|_, cx| {
        let picker = workspace.read(cx).locations_picker().expect("open");
        picker.read(cx).delegate.row_labels()
    });
    let expected = [
        "# lib.rs · 1",
        "2: helper();",
        "# main.rs · 3",
        "1: fn helper() {}",
        "3: helper();",
        "4: helper();",
    ];
    assert_eq!(rows, expected);
    keys("escape", cx);

    keys("f2", cx);
    until(cx, "the box", |cx| {
        cx.update(|_, cx| editor.read(cx).rename_open())
    });
    let name = cx.update(|_, cx| editor.read(cx).rename_text(cx));
    assert_eq!(name.as_deref(), Some("helper"));
    typed("assist", cx);
    keys("enter", cx);
    until(cx, "the rename", |cx| {
        text(&editor, cx) == source.replace("helper", "assist")
            && project.read("lib.rs") == closed.replace("helper", "assist")
    });
    assert!(!cx.update(|_, cx| editor.read(cx).rename_open()));
    assert_eq!(project.read("main.rs"), source, "left unsaved");
}

/// The list of ⌘. has the preferred fix first. An edit that comes with its action is made, one that
/// does not is asked for, and a command runs on the server, which asks for its edit.
#[gpui_kit::test]
fn a_language_server_offers_quick_fixes(cx: &mut TestAppContext) {
    let source = "fn helper() {}\n// FIXME later\nfn main() {}\n";
    let (_project, workspace, editor, cx) = opened(&[("main.rs", source)], cx);
    serve(FakeOptions::default(), &workspace, cx);
    until(cx, "its problem", |cx| !problems(&editor, cx).is_empty());
    until(cx, "the lightbulb", |cx| {
        cx.update(|_, cx| editor.read(cx).code_actions_offered())
    });
    let header = "Add a header comment";
    for (words, listed, pick, made) in [
        // The problem is of a line below, or above.
        (
            "helper",
            vec!["Uppercase `helper`", header],
            "escape",
            source,
        ),
        ("main", vec!["Uppercase `main`", header], "escape", source),
        (
            "FIXME",
            vec!["Change FIXME to TODO", "Uppercase `FIXME`", header],
            "enter",
            "fn helper() {}\n// TODO later\nfn main() {}\n",
        ),
        (
            "helper",
            vec!["Uppercase `helper`", header],
            "enter",
            "fn HELPER() {}\n// TODO later\nfn main() {}\n",
        ),
        (
            "main",
            vec!["Uppercase `main`", header],
            "down enter",
            "// Header\nfn HELPER() {}\n// TODO later\nfn main() {}\n",
        ),
    ] {
        caret_in(words, &editor, cx);
        keys("cmd-.", cx);
        let titles =
            |cx: &mut VisualTestContext| cx.update(|_, cx| editor.read(cx).code_action_titles());
        until(cx, words, |cx| titles(cx).is_some());
        let listed: Vec<String> = listed.iter().map(|title| title.to_string()).collect();
        assert_eq!(titles(cx), Some((listed, 0)));
        keys(pick, cx);
        until(cx, words, |cx| text(&editor, cx) == made);
        assert_eq!(titles(cx), None, "the list closed");
    }
}

/// Turned off and on again while the old server is still on its way out: what the new one reports
/// stays when the old one is gone.
#[gpui_kit::test]
fn a_server_that_ends_late_takes_nothing_of_the_next_ones(cx: &mut TestAppContext) {
    let source = "// FIXME later\nfn main() {}\n";
    let (_project, workspace, editor, cx) = opened(&[("main.rs", source)], cx);
    let reported = |cx: &mut VisualTestContext| problems(&editor, cx).len();
    // The first server's answer to `shutdown` waits for the test.
    let held = Held::new(&["shutdown"]);
    let slow = FakeOptions {
        held: Some(held.clone()),
        ..FakeOptions::default()
    };
    let first = serve(slow, &workspace, cx);
    until(cx, "the first server's problem", |cx| reported(cx) == 1);

    settings(r#"{ "glint.lsp.enabled": false }"#, cx);
    assert_eq!(reported(cx), 0);
    until(cx, "the first server is asked to stop", |_| {
        !held.waiting().is_empty()
    });
    // The next one answers at once.
    cx.update(|_, cx| {
        let next = std::sync::Arc::new(FakeLauncher::new(FakeOptions::default()));
        workspace.update(cx, |ws, cx| ws.lsp_unattended(Some(next), cx))
    });
    settings("{}", cx);
    until(cx, "the next server's problem", |cx| reported(cx) == 1);

    held.release(0).expect("the answer to shutdown");
    until(cx, "the first server is told to exit", |_| {
        let heard = first.started()[0].received();
        heard.iter().any(|method| method == "exit")
    });
    // Not a hang guard: the time in which its end would be heard, which a busy machine only makes
    // easier to pass.
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(20));
        cx.run_until_parked();
    }
    assert_eq!(reported(cx), 1);
}

/// The title bar says what a server does while it loads the project, in parts with pauses between
/// them. What it does after that, as rust-analyzer indexes again when `Cargo.lock` changes, is in
/// the ⚡ tooltip alone. A server started again loads again.
#[gpui_kit::test]
fn the_title_bar_names_a_servers_work_only_while_it_loads(cx: &mut TestAppContext) {
    let (_project, workspace, _editor, cx) = opened(&[("main.rs", "fn main() {}\n")], cx);
    let launcher = serve(FakeOptions::default(), &workspace, cx);
    let title = |cx: &mut VisualTestContext| cx.update(|_, cx| workspace.read(cx).lsp_activity());
    let tooltip = |cx: &mut VisualTestContext| {
        let line = cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.language_server_line(cx)));
        line.expect("the server's line")
    };
    // Begins a piece of work, or ends it, and waits until the window knows.
    let works = |server: &FakeServer, work: Option<&str>, cx: &mut VisualTestContext| {
        server.works(work);
        let state = work.map_or("Running".into(), |work| format!("Running · {work} 0%"));
        until(cx, &state, |cx| tooltip(cx).ends_with(&state));
    };
    let pause = |seconds, cx: &mut VisualTestContext| {
        cx.executor().advance_clock(Duration::from_secs(seconds));
        cx.run_until_parked();
    };

    let first = launcher.started()[0].clone();
    for part in ["Fetching", "Indexing"] {
        works(&first, Some(part), cx);
        let said = format!("rust-analyzer · {part} 0%");
        assert_eq!(title(cx), Some(said));
        // However long it takes.
        pause(60, cx);
        assert!(title(cx).is_some(), "{part}");
        works(&first, None, cx);
        assert_eq!(title(cx), None);
        pause(2, cx);
    }
    pause(5, cx);
    works(&first, Some("Indexing"), cx);
    assert_eq!(title(cx), None, "it has loaded the project");
    works(&first, None, cx);

    run("glint.lsp.restart", &workspace, cx);
    until(cx, "the next server", |cx| {
        launcher.started().len() == 2 && tooltip(cx).ends_with("Running")
    });
    works(&launcher.started()[1], Some("Indexing"), cx);
    assert_eq!(title(cx).as_deref(), Some("rust-analyzer · Indexing 0%"));
}
