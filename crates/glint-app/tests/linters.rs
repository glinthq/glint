//! Linters in the app's window: ESLint's quick fixes, alone and in one list with a language
//! server's, and a TypeScript problem with its reasons. What the linters say and how their fixes
//! are made is tested in glint-lint, the order of the one list in `workspace/quick_fix.rs`. The
//! stand-ins are shell scripts, so these tests are for Unix only.

#![cfg(unix)]

extern crate gpui_kit as gpui;

use std::time::Duration;

use glint_app::workspace::Workspace;
use glint_base::item::OpenMode;
use glint_editor::test_support::{put, shown};
use glint_editor::{DetailPart, Editor};
use glint_lsp::fake::FakeOptions;
use gpui_kit::{Entity, TestAppContext, VisualTestContext, point, px};

use crate::common::*;

/// A stand-in ESLint: `prefer-const` for every line that begins with `let`, whose name is one letter.
/// The fix has the name in it too, as ESLint gives one of several parts: with what is between them.
/// It notes each run in the project's folder, where it runs, and over `BROKEN` it fails as ESLint
/// does.
const ESLINT: &str = r#"#!/bin/sh
echo run >> runs.txt
input=$(cat)
case "$input" in *BROKEN*) echo 'Oops! Something went wrong!'; exit 2 ;; esac
case "$*" in
  *--fix-dry-run*)
    fixed=$(echo "$input" | sed 's/^let /const /; s/$/\\n/' | tr -d '\n')
    printf '{"results":[{"messages":[],"output":"%s"}],"metadata":{"rulesMeta":{}}}' "$fixed"
    exit ;;
esac
echo "$input" | awk '
  BEGIN { printf "{\"results\":[{\"messages\":[" }
  /^let / {
    if (found++) printf ","
    printf "{\"ruleId\":\"prefer-const\",\"severity\":2,\"message\":\"use const\","
    printf "\"line\":%d,\"column\":5,\"endLine\":%d,\"endColumn\":6,", NR, NR
    printf "\"fix\":{\"range\":[%d,%d],\"text\":\"const %s\"}}", at, at + 5, substr($0, 5, 1)
  }
  { at += length($0) + 1 }
  END {
    printf "]}],\"metadata\":{\"rulesMeta\":{\"prefer-const\":{\"docs\":{\"url\":"
    print "\"https://eslint.org/docs/latest/rules/prefer-const\"}}}}}"
  }'
"#;

/// A trusted window on a project whose `app.js`, which has a problem, ESLint has read.
fn linted<'a>(
    text: &str,
    cx: &'a mut TestAppContext,
) -> (
    Project,
    Entity<Workspace>,
    Entity<Editor>,
    &'a mut VisualTestContext,
) {
    cx.executor().allow_parking();
    let project = Project::new(&[
        ("eslint.config.js", ""),
        ("app.js", text),
        ("README.md", ""),
    ]);
    project.program("node_modules/.bin/eslint", ESLINT);
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.lint_unattended(cx)));
    trust(&workspace, cx);
    let app = project.path("app.js");
    open(&app, OpenMode::Permanent, &workspace, cx);
    until(cx, "ESLint's problems", |cx| {
        cx.update(|_, cx| {
            let ws = workspace.read(cx);
            !ws.lint_findings(&app).is_empty() && !ws.is_linting()
        })
    });
    let editor = active_text(&workspace, cx);
    (project, workspace, editor, cx)
}

/// The rows of the open list of quick fixes.
fn rows(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Option<Vec<String>> {
    let list = cx.update(|_, cx| editor.read(cx).code_action_titles());
    list.map(|(titles, _)| titles)
}

/// Presses ⌘. with the caret in `words` and picks a row of the list, which it gives.
fn pick(
    row: &str,
    words: &str,
    editor: &Entity<Editor>,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    caret_in(words, editor, cx);
    keys("cmd-.", cx);
    until(cx, "the list", |cx| rows(editor, cx).is_some());
    let rows = rows(editor, cx).expect("open");
    let place = rows.iter().position(|title| title == row);
    for _ in 0..place.unwrap_or_else(|| panic!("{row:?} in {rows:?}")) {
        keys("down", cx);
    }
    keys("enter", cx);
    rows
}

/// In a file with no language server: a picked fix, or all of a rule's, is one undo step that
/// leaves the caret in its text, a rule's page opens, and Fix All takes ESLint's own text. A file
/// that nothing lints offers no quick fixes, and ⌘. says so.
#[gpui_kit::test]
fn eslint_quick_fixes_at_a_problem(cx: &mut TestAppContext) {
    let text = "let a = 1;\nlet b = 2;\n";
    let (project, workspace, editor, cx) = linted(text, cx);
    let offers = |cx: &mut VisualTestContext| {
        let item = active_editor(&workspace, cx).entity_id();
        let menu = cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                ws.open_editor_menu(item, point(px(20.), px(20.)), window, cx);
                ws.editor_menu_rows().expect("open")
            })
        });
        keys("escape", cx);
        let editor = active_text(&workspace, cx);
        let bulb = cx.update(|_, cx| editor.read(cx).code_actions_offered());
        (bulb, menu.contains(&Some("Quick Fix…")))
    };
    until(cx, "the lightbulb", |cx| offers(cx) == (true, true));
    pick("Fix this prefer-const problem", "a", &editor, cx);
    assert_eq!(shown(&editor, cx), "const ˇa = 1;\nlet b = 2;\n");
    assert_eq!(rows(&editor, cx), None, "the list closed");
    keys("cmd-z", cx);
    assert_eq!(shown(&editor, cx).replace("ˇ", ""), text);
    pick("Fix all prefer-const problems", "a", &editor, cx);
    assert_eq!(shown(&editor, cx), "const ˇa = 1;\nconst b = 2;\n");
    keys("cmd-z", cx);
    assert_eq!(shown(&editor, cx).replace("ˇ", ""), text);
    pick("Show documentation for prefer-const", "a", &editor, cx);
    let page = "https://eslint.org/docs/latest/rules/prefer-const";
    assert_eq!(cx.opened_url().as_deref(), Some(page));
    let comment = r#"{ "eslint.codeAction.disableRuleComment":
        { "location": "sameLine", "commentStyle": "block" } }"#;
    settings(comment, cx);
    pick("Disable prefer-const for this line", "a", &editor, cx);
    let disabled = "let ˇa = 1; /* eslint-disable-line prefer-const */\nlet b = 2;\n";
    assert_eq!(shown(&editor, cx), disabled);
    keys("cmd-z", cx);
    pick("Fix all auto-fixable problems", "a", &editor, cx);
    until(cx, "ESLint's text", |cx| {
        shown(&editor, cx).replace("ˇ", "") == "const a = 1;\nconst b = 2;\n"
    });

    let readme = project.path("README.md");
    open(&readme, OpenMode::Permanent, &workspace, cx);
    assert_eq!(offers(cx), (false, false));
    keys("cmd-.", cx);
    let none = notification("No quick fixes for this file", &workspace, cx);
    let whence = "They come from the file's language server and from ESLint.";
    assert_eq!(none.message.as_deref(), Some(whence));
}

#[gpui_kit::test]
fn eslint_and_a_server_share_the_list(cx: &mut TestAppContext) {
    let (_project, workspace, editor, cx) = linted("let a = 1; // FIXME later\n", cx);
    serve(FakeOptions::default(), &workspace, cx);
    until(cx, "both problems", |cx| {
        cx.update(|_, cx| editor.read(cx).document().read(cx).diagnostics().len() == 2)
    });
    let listed = pick("Uppercase `a`", "a", &editor, cx);
    let expected = [
        "Change FIXME to TODO",
        "Fix this prefer-const problem",
        "Disable prefer-const for this line",
        "Disable prefer-const for the entire file",
        "Show documentation for prefer-const",
        "Fix all auto-fixable problems",
        "Uppercase `a`",
        "Add a header comment",
    ];
    assert_eq!(listed, expected);
    until(cx, "the server's edit", |cx| {
        shown(&editor, cx).replace("ˇ", "") == "let A = 1; // FIXME later\n"
    });
    pick("Fix this prefer-const problem", "A", &editor, cx);
    assert_eq!(shown(&editor, cx), "const ˇA = 1; // FIXME later\n");
}

/// Right after an edit ⌘. does not wait for the pause in the typing: ESLint reads the new text at
/// once, and the list is about it. If the text moves on meanwhile no list opens and nothing is
/// said, and an ESLint that fails is said once.
#[gpui_kit::test]
fn quick_fixes_wait_for_eslint_to_read_the_text(cx: &mut TestAppContext) {
    let (project, workspace, editor, cx) = linted("let a = 1;\n", cx);
    let runs = || project.read("runs.txt").lines().count();
    let before = runs();
    put(&editor, "// one\nlet ˇa = 1;\n", cx);
    pick("Fix this prefer-const problem", "let a", &editor, cx);
    assert_eq!(runs(), before + 1);
    let fixed = shown(&editor, cx).replace("ˇ", "");
    assert_eq!(fixed, "// one\nconst a = 1;\n");

    put(&editor, "let ˇa = 2;\n", cx);
    // Nothing runs until the test lets it, so the edit comes before the answer.
    cx.update(|window, cx| {
        window.dispatch_action(Box::new(glint_editor::actions::QuickFix), cx);
    });
    put(&editor, "let ˇa = 3;\n", cx);
    until(cx, "ESLint's run ends", |cx| {
        cx.update(|_, cx| !workspace.read(cx).is_linting())
    });
    assert_eq!(rows(&editor, cx), None);
    assert_eq!(said(&workspace, cx), Vec::<String>::new());

    put(&editor, "let ˇa = BROKEN;\n", cx);
    keys("cmd-.", cx);
    until(cx, "ESLint's failure", |cx| {
        !said(&workspace, cx).is_empty()
    });
    cx.run_until_parked();
    assert_eq!(said(&workspace, cx), ["ESLint could not run"]);
    assert_eq!(rows(&editor, cx), None);
}

/// The open file's problem carries the reasons with their depth and types, who says it and the
/// code's page. Its message stays whole for the status bar. The stand-in `tsc` prints the TS2345 of
/// `crates/glint-lint/tests/fixtures/typescript/tsc-6.0.3.txt`. It reads the files on the disk, so
/// typing does not run it again.
#[gpui_kit::test]
fn a_typescript_chain_reaches_the_editor(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let text = "takes((value: number) => value);\n";
    let project = Project::new(&[("tsconfig.json", "{}"), ("app.ts", text)]);
    let chain = "Argument of type '(value: number) => number' is not assignable to parameter of \
                 type '(value: string, index: number) => Promise<void>'.\n  \
                 Types of parameters 'value' and 'value' are incompatible.\n    \
                 Type 'string' is not assignable to type 'number'.";
    let tsc = format!(
        "#!/bin/sh\necho run >> runs.txt\n\
         cat <<'END'\napp.ts(1,7): error TS2345: {chain}\nEND\nexit 2\n"
    );
    project.program("node_modules/.bin/tsc", &tsc);
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.lint_unattended(cx)));
    trust(&workspace, cx);
    let item = open(&project.path("app.ts"), OpenMode::Permanent, &workspace, cx);
    let document = document(&item, cx);
    until(cx, "tsc's problem", |cx| {
        cx.update(|_, cx| document.read(cx).diagnostics().len() == 1)
    });
    let problem = cx.update(|_, cx| document.read(cx).diagnostics()[0].clone());
    let message = format!("{chain} typescript(TS2345)");
    assert_eq!(problem.message.as_ref(), message);
    let detail = problem.detail.expect("a detail");
    let depths: Vec<_> = detail.lines.iter().map(|line| line.depth).collect();
    assert_eq!(depths, [0, 1, 2]);
    let string = DetailPart::Type {
        text: "string".into(),
        elided: Vec::new(),
    };
    assert_eq!(detail.lines[2].parts[1], string);
    assert_eq!(detail.source.as_deref(), Some("typescript"));
    assert_eq!(detail.code.as_deref(), Some("TS2345"));
    let page = "https://typescript.tv/errors/ts2345";
    assert_eq!(detail.link.as_deref(), Some(page));

    put(&active_text(&workspace, cx), "ˇtakes(1);\n", cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(project.read("runs.txt"), "run\n");
}
