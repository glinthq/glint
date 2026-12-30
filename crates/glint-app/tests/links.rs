//! Links in code in the app's window: what a path in the text does under ⌘-click, F12 and Open
//! Link, and when its links are found again. What is a link and where it leads is tested in
//! glint-syntax, glint-lsp and `project_host/links.rs`.

extern crate gpui_kit as gpui;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glint_app::workspace::Workspace;
use glint_app::workspace::split::Direction;
use glint_base::item::OpenMode;
use glint_base::project::ProjectUpdate;
use glint_base::tools::ToolId;
use glint_editor::Editor;
use glint_lsp::fake::{FakeLauncher, FakeOptions};
use glint_project::ProjectEvent;
use gpui_kit::{Entity, Modifiers, Pixels, Point, TestAppContext, VisualTestContext, point, px};

use crate::common::*;

/// `src/main.ts` imports a file beside it, one by an alias of `tsconfig.json` and one that is not
/// there.
fn project() -> Project {
    Project::new(&[
        (
            "src/main.ts",
            "import { a } from \"./foo\";\nimport { y } from \"@/alias/y\";\n\
             import { n } from \"./nope\";\n// https://tryglint.dev/x\nhelper(a);\n",
        ),
        ("src/foo.ts", "export const a = 1;\n\nexport {};\n"),
        ("src/alias/y.ts", ""),
        ("lib/alias/y.ts", ""),
        ("docs/guide.md", "See [foo](../src/foo.ts#L3).\n"),
        ("notes.txt", "import \"./src/foo\";\n"),
        (
            "tsconfig.json",
            r#"{ "compilerOptions": { "paths": { "@/*": ["./src/*"] } } }"#,
        ),
    ])
}

/// Opens a file of the project and gives its text view.
fn opened(
    path: &str,
    project: &Project,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Entity<Editor> {
    open(&project.path(path), OpenMode::Permanent, workspace, cx);
    active_text(workspace, cx)
}

/// The file in front and the caret's line in it, from 0.
fn place(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> (PathBuf, usize) {
    let editor = active_text(workspace, cx);
    cx.update(|_, cx| {
        let editor = editor.read(cx);
        let path = editor.document().read(cx).path().expect("a file");
        (path.to_path_buf(), editor.cursor_position(cx).0 - 1)
    })
}

/// What the cards of the text's links name.
fn links(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<String> {
    editor.read_with(cx, |editor, _| {
        let links = editor.links().iter();
        links.map(|link| link.label.to_string()).collect()
    })
}

/// ⌘ on a Mac, Ctrl elsewhere.
fn follow_key(cx: &mut VisualTestContext) -> Modifiers {
    match cx.update(|_, cx| glint_theme::platform(cx).is_mac()) {
        true => Modifiers::command(),
        false => Modifiers::control(),
    }
}

/// Moves the pointer over the middle of `words` with ⌘ held, and says where that is.
fn hold_over(words: &str, editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Point<Pixels> {
    frame(cx);
    let offset = offset_in(words, editor, cx);
    let place = editor.read_with(cx, |editor, cx| editor.position_for_offset(offset, cx));
    let place = place.expect("in sight") + point(px(2.), px(5.));
    let held = follow_key(cx);
    cx.simulate_mouse_move(place, None, held);
    cx.run_until_parked();
    place
}

fn cmd_click(words: &str, editor: &Entity<Editor>, cx: &mut VisualTestContext) {
    let place = hold_over(words, editor, cx);
    let held = follow_key(cx);
    cx.simulate_click(place, held);
    cx.run_until_parked();
}

/// How often the servers were asked for a definition.
fn asked(launcher: &FakeLauncher) -> usize {
    let servers = launcher.started();
    let received = servers.iter().flat_map(|server| server.received());
    received
        .filter(|method| method == "textDocument/definition")
        .count()
}

/// Nobody trusts the folder and no server runs.
#[gpui_kit::test]
fn cmd_click_on_an_import_opens_the_file_without_a_server(cx: &mut TestAppContext) {
    let project = project();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    for (from, words, how, to, line) in [
        ("src/main.ts", "./foo", "cmd-click", "src/foo.ts", 0),
        ("src/main.ts", "@/alias/y", "f12", "src/alias/y.ts", 0),
        ("docs/guide.md", "foo.ts", "cmd-click", "src/foo.ts", 2),
        ("src/main.ts", "./foo", "Open Link", "src/foo.ts", 0),
    ] {
        let editor = opened(from, &project, &workspace, cx);
        caret_in(words, &editor, cx);
        match how {
            "cmd-click" => cmd_click(words, &editor, cx),
            "f12" => keys("f12", cx),
            _ => run("editor.action.openLink", &workspace, cx),
        }
        let opened = place(&workspace, cx);
        assert_eq!(opened, (project.path(to), line), "{how} on {words}");
    }
    let editor = opened("src/main.ts", &project, &workspace, cx);
    cmd_click("tryglint.dev", &editor, cx);
    assert_eq!(cx.opened_url().as_deref(), Some("https://tryglint.dev/x"));
}

/// A path that names no file says so, and again after a server that names a file that is not there;
/// so does F12 where nothing is defined. A ⌘-click there is silent, as in VS Code.
#[gpui_kit::test]
fn a_missing_file_or_definition_opens_nothing_and_says_why(cx: &mut TestAppContext) {
    let project = project();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let editor = opened("src/main.ts", &project, &workspace, cx);
    let (no_file, no_definition) = ("Cannot find `./nope`", "No definition found");
    cmd_click("./nope", &editor, cx);
    assert_eq!(said(&workspace, cx), [no_file]);

    // What TypeScript's server guesses for an import, and a definition in a file that went.
    let fake = FakeOptions {
        definition_files: vec![
            ("nope".into(), project.path("src/nope")),
            ("helper".into(), project.path("src/gone.ts")),
        ],
        ..FakeOptions::default()
    };
    let server = serve(fake, &workspace, cx);
    // Between `)` and `;` there is no word. The answers come in the order of the questions, so by
    // the last one the click has had its own.
    cmd_click(");", &editor, cx);
    until(cx, "the click's question", |_| asked(&server) == 1);
    let count = |title: &str, cx: &mut VisualTestContext| {
        let said = said(&workspace, cx);
        said.iter().filter(|said| *said == title).count()
    };
    for (words, times) in [(");", 1), ("helper", 2)] {
        caret_in(words, &editor, cx);
        keys("f12", cx);
        until(cx, words, |cx| count(no_definition, cx) == times);
    }
    cmd_click("./nope", &editor, cx);
    until(cx, "the path's message", |cx| count(no_file, cx) == 2);
    assert_eq!(
        said(&workspace, cx),
        [no_file, no_definition, no_definition, no_file]
    );
    assert_eq!(tabs(&workspace, cx), ["main.ts"]);
}

/// Over a symbol the server is asked once, and what it says the link starts from is underlined. A
/// path Glint knows needs no server. The link goes with ⌘, wherever the focus is.
#[gpui_kit::test]
fn holding_cmd_underlines_the_servers_symbol_until_released(cx: &mut TestAppContext) {
    let project = project();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let editor = opened("src/main.ts", &project, &workspace, cx);
    // TypeScript's answer on an import it cannot resolve itself: a file, from the whole string.
    let fake = FakeOptions {
        definition_files: vec![("nope".into(), project.path("src/foo.ts"))],
        ..FakeOptions::default()
    };
    let server = serve(fake, &workspace, cx);
    let underlined = |cx: &mut VisualTestContext| {
        editor.read_with(cx, |editor, cx| {
            let text = editor.document().read(cx).text().to_string();
            editor.active_link().map(|link| text[link].to_string())
        })
    };
    for (words, link, questions) in [("helper", "helper", 1), ("nope", "\"./nope\"", 2)] {
        hold_over(words, &editor, cx);
        until(cx, link, |cx| underlined(cx).as_deref() == Some(link));
        assert_eq!(asked(&server), questions, "{words}");
    }

    cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.focus_tool(ToolId::Files, window, cx)));
    hold_over("./foo", &editor, cx);
    assert_eq!(underlined(cx).as_deref(), Some("./foo"));
    cx.simulate_modifiers_change(Modifiers::none());
    assert_eq!(underlined(cx), None);
    cmd_click("./foo", &editor, cx);
    assert_eq!(place(&workspace, cx).0, project.path("src/foo.ts"));
    assert_eq!(asked(&server), 2);
}

#[gpui_kit::test]
fn editor_links_off_and_on_for_all_or_one_language(cx: &mut TestAppContext) {
    let project = project();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let guide = opened("docs/guide.md", &project, &workspace, cx);
    let main = opened("src/main.ts", &project, &workspace, cx);
    for (text, in_main, in_guide) in [
        ("{}", 3, 1),
        (r#"{ "editor.links": false }"#, 0, 0),
        (r#"{ "[markdown]": { "editor.links": false } }"#, 3, 0),
        ("{}", 3, 1),
        (
            r#"{ "editor.links": false, "[markdown]": { "editor.links": true } }"#,
            0,
            1,
        ),
    ] {
        settings(text, cx);
        let found = (links(&main, cx).len(), links(&guide, cx).len());
        assert_eq!(found, (in_main, in_guide), "{text}");
    }
    // Off, a click is the server's business: nothing without one, its definition with one.
    cmd_click("./foo", &main, cx);
    assert_eq!(tabs(&workspace, cx), ["guide.md", "main.ts"]);
    assert_eq!(said(&workspace, cx), Vec::<String>::new());
    let fake = FakeOptions {
        definition_files: vec![("foo".into(), project.path("src/foo.ts"))],
        ..FakeOptions::default()
    };
    serve(fake, &workspace, cx);
    cmd_click("./foo", &main, cx);
    until(cx, "the server's definition", |cx| {
        place(&workspace, cx).0 == project.path("src/foo.ts")
    });
}

#[gpui_kit::test]
fn links_follow_typing_new_files_tsconfig_and_language(cx: &mut TestAppContext) {
    let project = project();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let happened = |event: ProjectEvent, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let state = workspace.read(cx).project().cloned().expect("a project");
            state.update(cx, |_, cx| {
                cx.emit(ProjectUpdate::Files(Arc::new(vec![event])))
            })
        });
        cx.run_until_parked();
    };

    // The language picked for a file that had none. This is first: nothing has used the grammar of
    // TypeScript yet, so the file's tree comes from the background, after its language.
    let notes = opened("notes.txt", &project, &workspace, cx);
    assert_eq!(links(&notes, cx), Vec::<String>::new());
    cx.update(|_, cx| {
        let document = notes.read(cx).document().clone();
        let typescript = Some(Some(glint_syntax::LanguageId::TypeScript));
        glint_project_host::language::choose(&project.path("notes.txt"), typescript, cx);
        glint_project_host::language::apply(&document, cx);
    });
    until(cx, "the import's link", |cx| {
        links(&notes, cx) == ["src/foo.ts"]
    });

    // Half a second after the last key.
    let typing = opened("lib/alias/y.ts", &project, &workspace, cx);
    let write = |text: &str, cx: &mut VisualTestContext| {
        typing.update(cx, |editor, cx| editor.handle_text_input(text, cx));
        cx.executor().advance_clock(Duration::from_millis(450));
        cx.run_until_parked();
    };
    write("import \"../../src/foo\";", cx);
    assert_eq!(links(&typing, cx), Vec::<String>::new());
    write("\nimport \"./later\";", cx);
    assert_eq!(links(&typing, cx), Vec::<String>::new(), "typed again");
    cx.executor().advance_clock(Duration::from_millis(60));
    cx.run_until_parked();
    assert_eq!(links(&typing, cx), ["src/foo.ts"]);
    // The file it names appears.
    project.write("lib/alias/later.ts", "");
    let path = project.path("lib/alias/later.ts");
    happened(
        ProjectEvent::Created {
            path,
            is_dir: false,
        },
        cx,
    );
    assert_eq!(links(&typing, cx), ["src/foo.ts", "lib/alias/later.ts"]);

    // An alias of tsconfig.json leads elsewhere once that is saved.
    let main = opened("src/main.ts", &project, &workspace, cx);
    assert_eq!(links(&main, cx)[1], "src/alias/y.ts");
    let moved = project.read("tsconfig.json").replace("./src/*", "./lib/*");
    project.write("tsconfig.json", moved);
    let path = project.path("tsconfig.json");
    happened(ProjectEvent::Modified { path }, cx);
    assert_eq!(links(&main, cx)[1], "lib/alias/y.ts");
}

#[gpui_kit::test]
fn a_split_has_the_links_and_closing_lets_them_go(cx: &mut TestAppContext) {
    let project = project();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let first = opened("src/main.ts", &project, &workspace, cx);
    cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.split(Direction::Right, window, cx)));
    cx.run_until_parked();
    let second = active_text(&workspace, cx);
    assert_ne!(first, second);
    assert_eq!(links(&second, cx).len(), 3);
    cmd_click("./foo", &second, cx);
    assert_eq!(place(&workspace, cx).0, project.path("src/foo.ts"));

    let kept = |cx: &mut VisualTestContext| cx.update(|_, cx| workspace.read(cx).links_kept());
    assert_eq!(kept(cx), 3);
    // The test's own handles would keep the document open.
    drop((first, second));
    run("workbench.action.closeAllEditors", &workspace, cx);
    // The next frame lets go of the closed editors, and so of their document.
    frame(cx);
    cx.run_until_parked();
    assert_eq!(kept(cx), 0);
}
