//! Formatting in the app's window: what a format does to the text, the caret and the file, and what
//! a save waits for. Which formatter a file gets, what it runs and what it says when it cannot is
//! tested in `project_host/format.rs`, what Prettier, ESLint and Ruff answer in glint-lint.

extern crate gpui_kit as gpui;

use glint_app::workspace::Workspace;
use glint_base::item::OpenMode;
use glint_editor::test_support::{put, shown};
use glint_lsp::fake::FakeOptions;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};

use crate::common::*;

/// A stand-in Prettier: it puts one space on each side of every `=`, and notes in the project's
/// folder, where it runs, what its file held on the disk. `BROKEN` is a syntax error to it, and over
/// `SLOW` it never ends.
#[cfg(unix)]
const PRETTIER: &str = r#"#!/bin/sh
if [ "$1" = --version ]; then echo 3.7.4; exit; fi
echo "$(cat "$2" 2>/dev/null)" >> ran.txt
input=$(cat)
case "$input" in
  *BROKEN*) echo "[error] app.ts: SyntaxError: Unexpected token (1:1)" >&2; exit 2 ;;
  *SLOW*) sleep 30 ;;
esac
echo "$input" | sed 's/ *= */ = /g'
"#;

/// The save waits for the formatter as long as a guard against a hang does: with the default five
/// seconds a busy machine would save the file as typed.
#[cfg(unix)]
const ON_SAVE: &str = r#"{ "editor.formatOnSave": true, "glint.format.saveTimeout": 60000 }"#;

/// A window on a project with that Prettier and a configuration of it. Nobody has trusted it.
#[cfg(unix)]
fn prettier<'a>(
    files: &[(&str, &str)],
    cx: &'a mut TestAppContext,
) -> (Project, Entity<Workspace>, &'a mut VisualTestContext) {
    cx.executor().allow_parking();
    let project = Project::new(files);
    project.write(".prettierrc", "{}");
    project.program("node_modules/.bin/prettier", PRETTIER);
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.format_unattended(cx)));
    (project, workspace, cx)
}

/// Runs a command that formats, and waits for its end.
fn format(command: &str, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    run(command, workspace, cx);
    until(cx, "the formatter ends", |cx| {
        cx.update(|_, cx| !workspace.read(cx).is_formatting())
    });
}

#[cfg(unix)]
fn is_dirty(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    let item = active_editor(workspace, cx);
    let document = document(&item, cx);
    cx.update(|_, cx| document.read(cx).is_dirty())
}

/// Presses ⌘S and waits until the file holds `text`.
#[cfg(unix)]
fn save_as(text: &str, file: &str, project: &Project, cx: &mut VisualTestContext) {
    keys("cmd-s", cx);
    until(cx, text, |_| {
        std::fs::read_to_string(project.path(file)).is_ok_and(|held| held == text)
    });
}

/// The unsaved text is formatted in one undo step, and the caret stays where it was in it. What is
/// typed while the formatter runs stays, and a text that was in order is not touched. The settings
/// of VS Code's Prettier extension say which one runs and what it reads.
#[cfg(unix)]
#[gpui_kit::test]
fn format_document_with_the_projects_prettier(cx: &mut TestAppContext) {
    let files = [("app.ts", ""), ("site.css", "a { color: red }\n")];
    let (project, workspace, cx) = prettier(&files, cx);
    trust(&workspace, cx);
    open(&project.path("app.ts"), OpenMode::Permanent, &workspace, cx);
    let text = active_text(&workspace, cx);
    let typed = "let a=1\nlet b  =  2\nlet ˇc=3\n";
    put(&text, typed, cx);
    format("editor.action.formatDocument", &workspace, cx);
    assert_eq!(shown(&text, cx), "let a = 1\nlet b = 2\nlet ˇc = 3\n");
    keys("cmd-z", cx);
    assert_eq!(shown(&text, cx).replace("ˇ", ""), typed.replace("ˇ", ""));

    // The formatter runs when the test lets it: after the key.
    put(&text, typed, cx);
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| ws.format_document(window, cx));
        text.update(cx, |text, cx| text.handle_text_input("x", cx));
    });
    until(cx, "the formatter ends", |cx| {
        cx.update(|_, cx| !workspace.read(cx).is_formatting())
    });
    assert_eq!(shown(&text, cx), typed.replace("ˇ", "xˇ"));
    assert_eq!(project.read("ran.txt").lines().count(), 2);

    open(
        &project.path("site.css"),
        OpenMode::Permanent,
        &workspace,
        cx,
    );
    format("editor.action.formatDocument", &workspace, cx);
    assert_eq!(project.read("ran.txt").lines().count(), 3);
    assert!(!is_dirty(&workspace, cx));

    project.program("other/prettier", "#!/bin/sh\necho \"$*\" > args.txt\ncat\n");
    let paths = r#"{ "prettier.prettierPath": "other/prettier",
        "prettier.configPath": "style.json", "prettier.ignorePath": "etc/ignored" }"#;
    settings(paths, cx);
    format("editor.action.formatDocument", &workspace, cx);
    let [css, style, ignored] = ["site.css", "style.json", "etc/ignored"]
        .map(|path| project.path(path).display().to_string());
    assert_eq!(
        project.read("args.txt").trim_end(),
        format!("--stdin-filepath {css} --config {style} --ignore-path {ignored}")
    );
    std::fs::remove_file(project.path(".prettierrc")).expect("removed");
    settings(r#"{ "prettier.requireConfig": true }"#, cx);
    format("editor.action.formatDocument", &workspace, cx);
    assert_eq!(said(&workspace, cx), ["No formatter for CSS files"]);
}

/// The stand-in's edits are one undo step, and a selection's format changes its lines only: without
/// a selection, the caret's.
#[gpui_kit::test]
fn format_document_and_selection_with_a_server(cx: &mut TestAppContext) {
    let project = Project::new(&[("main.rs", "fn a() {\n\tb();\n}\n")]);
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    open(
        &project.path("main.rs"),
        OpenMode::Permanent,
        &workspace,
        cx,
    );
    let server = serve(FakeOptions::default(), &workspace, cx);
    let text = active_text(&workspace, cx);
    for (command, typed, formatted) in [
        (
            "editor.action.formatDocument",
            "fn a() {  \n\tb();  \n\tc();  ˇ\n}\n",
            "fn a() {\n\tb();\n\tc();ˇ\n}\n",
        ),
        (
            "editor.action.formatSelection",
            "fn a() {  \n\t«b();  \n\tc()»;  \n}  \n",
            "fn a() {  \n\t«b();\n\tc()»;\n}  \n",
        ),
        (
            "editor.action.formatSelection",
            "fn a() {  \n\tb();  \n\tˇc();  \n}\n",
            "fn a() {  \n\tb();  \n\tˇc();\n}\n",
        ),
    ] {
        put(&text, typed, cx);
        format(command, &workspace, cx);
        assert_eq!(shown(&text, cx), formatted, "{command}");
        keys("cmd-z", cx);
        let undone = shown(&text, cx).replace(['ˇ', '«', '»'], "");
        assert_eq!(undone, typed.replace(['ˇ', '«', '»'], ""), "one undo step");
    }
    // Tabs, as the file has them.
    let asked = server.started()[0].formatting_options().expect("asked");
    assert_eq!(asked["insertSpaces"], false);
    let named = cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.active_formatter(cx)));
    assert_eq!(named.as_deref(), Some("rust-analyzer"));
}

/// Off by default. On, the file is written once, formatted, with ESLint's fixes on save too, and
/// under a new name as that name's language. What was typed meanwhile is saved as it is, and a file
/// with no formatter as before.
#[cfg(unix)]
#[gpui_kit::test]
fn format_on_save_writes_the_formatted_text(cx: &mut TestAppContext) {
    let files = [("app.ts", ""), ("notes.txt", ""), ("eslint.config.js", "")];
    let (project, workspace, cx) = prettier(&files, cx);
    // Its fix is capitals.
    project.program(
        "node_modules/.bin/eslint",
        "#!/bin/sh\nprintf '[{\"messages\":[],\"output\":\"%s\\\\n\"}]' \"$(tr a-z A-Z)\"\n",
    );
    trust(&workspace, cx);
    open(&project.path("app.ts"), OpenMode::Permanent, &workspace, cx);
    let text = active_text(&workspace, cx);
    put(&text, "let a=1\n", cx);
    save_as("let a=1\n", "app.ts", &project, cx);
    assert!(!project.path("ran.txt").exists(), "off by default");

    settings(ON_SAVE, cx);
    put(&text, "let b=2\n", cx);
    save_as("let b = 2\n", "app.ts", &project, cx);
    until(cx, "the save ends", |cx| !is_dirty(&workspace, cx));
    assert_eq!(shown(&text, cx).replace("ˇ", ""), "let b = 2\n");
    // While Prettier ran, the file held the last save's text: this save wrote it once.
    assert_eq!(project.read("ran.txt"), "let a=1\n");

    put(&text, "let cˇ=3\n", cx);
    cx.update(|window, cx| {
        let item = workspace.read(cx).active_item(cx).expect("app.ts");
        item.save(window, cx).detach();
        text.update(cx, |text, cx| text.handle_text_input("d", cx));
    });
    until(cx, "saved as typed", |_| {
        project.read("app.ts") == "let cd=3\n"
    });
    assert_eq!(project.read("ran.txt").lines().count(), 2, "it did run");

    let both = ON_SAVE.replace("{", "{ \"glint.lint.fixOnSave\": true,");
    settings(&both, cx);
    cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.lint_unattended(cx)));
    put(&text, "let e=5\n", cx);
    save_as("LET E = 5\n", "app.ts", &project, cx);

    open(
        &project.path("notes.txt"),
        OpenMode::Permanent,
        &workspace,
        cx,
    );
    typed("f=6", cx);
    save_as("f=6", "notes.txt", &project, cx);

    settings(ON_SAVE, cx);
    run("workbench.action.files.newUntitledFile", &workspace, cx);
    typed("let g=7", cx);
    keys("cmd-s", cx);
    let new = project.path("new.ts");
    let chosen = new.clone();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    until(cx, "saved under its name", |_| {
        std::fs::read_to_string(&new).is_ok_and(|held| held == "let g = 7\n")
    });
    assert_eq!(said(&workspace, cx), Vec::<String>::new());
}

/// The file is saved as typed, and what went wrong is said once.
#[cfg(unix)]
#[gpui_kit::test]
fn a_failing_formatter_never_stops_a_save(cx: &mut TestAppContext) {
    let (project, workspace, cx) = prettier(&[("app.ts", "")], cx);
    trust(&workspace, cx);
    open(&project.path("app.ts"), OpenMode::Permanent, &workspace, cx);
    let text = active_text(&workspace, cx);
    let failed = "Prettier could not format app.ts";
    let slow = "Prettier took too long to format app.ts";
    for (typed, wait, says) in [
        ("BROKEN=1", "60000", vec![failed]),
        ("BROKEN=2", "60000", vec![failed]),
        ("SLOW=3", "200", vec![slow, failed]),
    ] {
        settings(&ON_SAVE.replace("60000", wait), cx);
        put(&text, typed, cx);
        save_as(typed, "app.ts", &project, cx);
        assert_eq!(said(&workspace, cx), says, "{typed}");
    }
}

/// Until the folder is trusted its Prettier never runs. A save skips it, Format Document says so
/// and offers to trust the folder.
#[cfg(unix)]
#[gpui_kit::test]
fn prettier_waits_for_trust(cx: &mut TestAppContext) {
    let (project, workspace, cx) = prettier(&[("app.ts", "")], cx);
    settings(ON_SAVE, cx);
    open(&project.path("app.ts"), OpenMode::Permanent, &workspace, cx);
    typed("let a=1", cx);
    save_as("let a=1", "app.ts", &project, cx);
    assert_eq!(said(&workspace, cx), Vec::<String>::new());
    format("editor.action.formatDocument", &workspace, cx);
    let waits = "Prettier runs only in a trusted folder";
    assert_eq!(said(&workspace, cx), [waits]);
    assert!(!project.path("ran.txt").exists());

    press(waits, &workspace, cx);
    format("editor.action.formatDocument", &workspace, cx);
    let text = active_text(&workspace, cx);
    assert_eq!(shown(&text, cx).replace("ˇ", ""), "let a = 1\n");
}

/// The one picked formats the file, whichever Glint would choose. Configure makes one the
/// language's default in the settings, and Format Document takes it from there. A file of no
/// language Glint knows can be formatted, but has no default to set.
#[cfg(unix)]
#[gpui_kit::test]
fn format_document_with_runs_and_configures(cx: &mut TestAppContext) {
    let (project, workspace, cx) = prettier(&[("app.ts", ""), ("data.json5", "{a=1}")], cx);
    open(&project.path("app.ts"), OpenMode::Permanent, &workspace, cx);
    // It only drops the spaces at a line's end.
    serve(FakeOptions::default(), &workspace, cx);
    let text = active_text(&workspace, cx);
    let rows = |cx: &mut VisualTestContext| {
        until(cx, "the picker", |cx| {
            cx.update(|_, cx| workspace.read(cx).formatter_picker().is_some())
        });
        cx.update(|_, cx| {
            let picker = workspace.read(cx).formatter_picker().expect("open");
            picker.read(cx).delegate.row_labels()
        })
    };
    let configure = "Configure Default Formatter…";
    put(&text, "let a=1  ˇ\n", cx);
    run("editor.action.formatDocument.multiple", &workspace, cx);
    assert_eq!(rows(cx), ["Prettier", "TypeScript", configure]);
    keys("down enter", cx);
    until(cx, "the server's format", |cx| {
        shown(&text, cx) == "let a=1ˇ\n"
    });

    run("editor.action.formatDocument.multiple", &workspace, cx);
    rows(cx);
    keys("down down enter", cx);
    assert_eq!(rows(cx), ["Prettier", "TypeScript"]);
    keys("down enter", cx);
    let written = cx.update(|_, cx| glint_base::config::user_settings_text(cx));
    let written = glint_settings::jsonc::parse_jsonc(&written.expect("settings.json"));
    assert_eq!(
        written.expect("JSON"),
        serde_json::json!({ "[typescript]": { "editor.defaultFormatter": "typescript" } })
    );
    put(&text, "let b=2  ˇ\n", cx);
    format("editor.action.formatDocument", &workspace, cx);
    assert_eq!(shown(&text, cx), "let b=2ˇ\n");
    assert!(!project.path("ran.txt").exists(), "Prettier");

    open(
        &project.path("data.json5"),
        OpenMode::Permanent,
        &workspace,
        cx,
    );
    run("editor.action.formatDocument.multiple", &workspace, cx);
    assert_eq!(rows(cx), ["Prettier"]);
    keys("enter", cx);
    let data = active_text(&workspace, cx);
    until(cx, "Prettier's format", |cx| {
        shown(&data, cx) == "ˇ{a = 1}\n"
    });
}

/// A file with a formatter gets the rows, Format Selection only with a selection and where a part
/// can be formatted. A formatter Glint cannot run gives none, also while the file is still looked
/// up.
#[cfg(unix)]
#[gpui_kit::test]
fn the_context_menu_offers_what_the_file_has(cx: &mut TestAppContext) {
    let files = [("app.ts", ""), ("site.css", ""), ("notes.txt", "")];
    let (project, workspace, cx) = prettier(&files, cx);
    trust(&workspace, cx);
    let offered = |cx: &mut VisualTestContext| {
        let item = active_editor(&workspace, cx).entity_id();
        cx.update(|window, cx| {
            let place = gpui_kit::point(gpui_kit::px(20.), gpui_kit::px(20.));
            workspace.update(cx, |ws, cx| ws.open_editor_menu(item, place, window, cx))
        });
        let rows = cx.update(|_, cx| workspace.read(cx).editor_menu_rows().expect("open"));
        keys("escape", cx);
        let rows = rows.into_iter().flatten();
        rows.filter(|row| row.starts_with("Format"))
            .collect::<Vec<_>>()
    };
    let look_up = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.active_formatter(cx)));
        cx.run_until_parked();
    };
    let whole = ["Format Document", "Format Document With…"];
    let all = [
        "Format Document",
        "Format Document With…",
        "Format Selection",
    ];
    for (file, text, rows) in [
        ("site.css", "«a»{}", &whole[..]),
        ("notes.txt", "«a»", &[]),
        ("app.ts", "«let» a=1", &all),
        ("app.ts", "ˇlet a=1", &whole),
    ] {
        open(&project.path(file), OpenMode::Permanent, &workspace, cx);
        put(&active_text(&workspace, cx), text, cx);
        look_up(cx);
        assert_eq!(offered(cx), rows, "{file}: {text}");
    }
    // Changed settings forget what was found for the file: the menu is opened before it is looked up
    // again.
    let dprint = r#"{ "[typescript]": { "editor.defaultFormatter": "dprint" } }"#;
    cx.update(|_, cx| glint_base::config::set_user_settings_text(dprint, cx));
    assert_eq!(offered(cx), Vec::<&str>::new());
    look_up(cx);
    assert_eq!(offered(cx), Vec::<&str>::new());
}
