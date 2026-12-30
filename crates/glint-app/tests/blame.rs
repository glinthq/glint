//! Git blame in the editor: the note after the caret's line, when git is asked, the info bar's
//! item, the card, VS Code's toggles and templates. Error Lens' toggle is beside them.

extern crate gpui_kit as gpui;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use glint_app::workspace::Workspace;
use glint_base::item::OpenMode;
use glint_editor::test_support::put;
use glint_project_host::blame::{BlameCard, SHOW_DELAY};
use glint_tabs::items::editor::EditorItem;
use glint_tabs::items::tools::CommitItem;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, IntoElement as _, TestAppContext, VisualTestContext, point, px, size};

use crate::common::*;

const TEXT: &str = "fn main() {\n    let answer = 42;\n    println!(\"{answer}\");\n}\n";
const NOTE_ON: &str = r#"{ "git.blame.editorDecoration.enabled": true }"#;
const NOTE: &str = "Add the answer, Ada Lovelace (just now)";

/// `main.rs` as git has it: line 1 begins with a byte order mark, which the editor's text has not.
fn on_disk() -> String {
    format!("\u{feff}{TEXT}")
}

/// A window on a repository with `main.rs` in one commit, "Add the answer" with a body, and that
/// file open. Returns the commit's id too.
fn open_repository<'a>(
    user: &str,
    cx: &'a mut TestAppContext,
) -> (
    Project,
    String,
    Entity<Workspace>,
    Entity<EditorItem>,
    &'a mut VisualTestContext,
) {
    let project = Project::new(&[("main.rs", &on_disk()), (".gitignore", "*.log\n")]);
    project.git(&["init", "-q", "-b", "main"]);
    project.git(&["add", "-A"]);
    // Written an hour ahead, which reads "just now" however long the test takes.
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    project.git(&[
        "commit",
        "-q",
        "--author=Ada Lovelace <ada@example.invalid>",
        &format!("--date={} +0000", now.as_secs() + 60 * 60),
        "-m",
        "Add the answer\n\nForty-two, as the book says.",
    ]);
    let head = project.git(&["rev-parse", "HEAD"]).trim().to_string();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    settings(user, cx);
    let item = open(
        &project.path("main.rs"),
        OpenMode::Permanent,
        &workspace,
        cx,
    );
    (project, head, workspace, item, cx)
}

/// The notes drawn after lines: row and text.
fn notes(item: &Entity<EditorItem>, cx: &mut VisualTestContext) -> Vec<(usize, String)> {
    cx.update(|_, cx| {
        let notes = item.read(cx).editor().read(cx).line_annotations();
        notes.iter().map(|n| (n.row, n.text.to_string())).collect()
    })
}

/// Puts carets into the file by its marked text.
fn carets(item: &Entity<EditorItem>, text: &str, cx: &mut VisualTestContext) {
    let editor = cx.update(|_, cx| item.read(cx).editor().clone());
    put(&editor, text, cx);
}

/// What the info bar says of the caret's line.
fn status(item: &Entity<EditorItem>, cx: &mut VisualTestContext) -> Option<String> {
    let status = cx.update(|_, cx| item.read(cx).blame_status(cx));
    status.map(|(label, _)| label.to_string())
}

/// How many times git was asked about the file.
fn runs(item: &Entity<EditorItem>, cx: &mut VisualTestContext) -> usize {
    cx.update(|_, cx| {
        let gutter = item.read(cx).gutter().expect("a gutter").read(cx);
        gutter.blame().runs()
    })
}

/// The ids of the commits open in tabs.
fn commits(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| {
        let items = workspace.read(cx).items_of::<CommitItem>(cx);
        items
            .iter()
            .map(|c| c.read(cx).oid(cx).to_string())
            .collect()
    })
}

#[gpui_kit::test]
fn shows_after_the_caret_stops(cx: &mut TestAppContext) {
    let (project, _, workspace, item, cx) = open_repository(NOTE_ON, cx);
    let wait = |time, cx: &mut VisualTestContext| {
        cx.executor().advance_clock(time);
        cx.run_until_parked();
    };
    let short = Duration::from_millis(50);
    carets(
        &item,
        "fn main() {\n    ˇlet answer = 42;\n    println!(\"{answer}\");\n}\n",
        cx,
    );
    assert!(notes(&item, cx).is_empty(), "not while the caret moves");
    wait(SHOW_DELAY - short, cx);
    // Another line before the time is up: the wait starts again.
    carets(
        &item,
        "fn main() {\n    let answer = 42;\nˇ    println!(\"{answer}\");\n}\n",
        cx,
    );
    wait(SHOW_DELAY - short, cx);
    assert!(notes(&item, cx).is_empty(), "the wait starts again");
    wait(short, cx);
    assert_eq!(notes(&item, cx), [(2, NOTE.to_string())]);
    carets(
        &item,
        "ˇfn main() {\n    let answer = 42;\n    println!(\"{answer}\");\n}ˇ\n",
        cx,
    );
    wait(SHOW_DELAY, cx);
    let rows: Vec<usize> = notes(&item, cx).iter().map(|(row, _)| *row).collect();
    assert_eq!(rows, [0, 3], "each caret's line");
    carets(
        &item,
        "«fn» main() {\n    let answer = 42;\n    println!(\"{answer}\");\n}\n",
        cx,
    );
    settle(cx);
    assert!(notes(&item, cx).is_empty(), "none while text is selected");
    // A file git ignores has none.
    project.write("debug.log", "a\nb\n");
    let log = open(
        &project.path("debug.log"),
        OpenMode::Permanent,
        &workspace,
        cx,
    );
    settle(cx);
    assert!(notes(&log, cx).is_empty(), "an ignored file has no blame");
}

/// Once for a file, then after a save, a change on the disk and a commit that changed the file:
/// not at a letter typed, nor at a commit of other files.
#[gpui_kit::test]
fn runs_once_and_after_save(cx: &mut TestAppContext) {
    let (project, _, workspace, item, cx) = open_repository(NOTE_ON, cx);
    assert_eq!(runs(&item, cx), 1);
    typed("ab\nc", cx);
    settle(cx);
    assert_eq!(runs(&item, cx), 1, "never at a letter typed");
    run("workbench.action.files.save", &workspace, cx);
    assert_eq!(runs(&item, cx), 2, "after a save");
    project.write("main.rs", on_disk());
    let document = document(&item, cx);
    document.update(cx, |document, cx| document.check_disk(cx));
    settle(cx);
    assert_eq!(runs(&item, cx), 3, "after a change on the disk");
    let state = cx.update(|_, cx| workspace.read(cx).project().cloned().expect("a project"));
    let commit = |file: &str, text: &str, cx: &mut VisualTestContext| {
        project.write(file, text);
        project.git(&["add", "-A"]);
        project.git(&["commit", "-q", "-m", file]);
        state.update(cx, |state, cx| state.refresh_git(cx));
        settle(cx);
    };
    commit("notes.md", "notes\n", cx);
    assert_eq!(runs(&item, cx), 3, "not for another file");
    commit("main.rs", &(on_disk() + "// end\n"), cx);
    assert_eq!(runs(&item, cx), 4, "when its committed text moved");
}

/// A typed line is not committed: the lines under it move and keep their commit, and its item in
/// the info bar has no commit to open, so it is no button.
#[gpui_kit::test]
fn typed_lines_keep_their_blame(cx: &mut TestAppContext) {
    let (_project, _, _, item, cx) = open_repository(NOTE_ON, cx);
    carets(&item, &TEXT.replacen('{', "{ˇ", 1), cx);
    typed("\n// new", cx);
    settle(cx);
    let summaries: Vec<_> = cx.update(|_, cx| {
        let gutter = item.read(cx).gutter().expect("a gutter").read(cx);
        let line = |row| gutter.blame().line(row).expect("a line").commit();
        (0..3)
            .map(|row| line(row).map(|commit| commit.summary.clone()))
            .collect()
    });
    let committed = Some("Add the answer".to_string());
    assert_eq!(summaries, [committed.clone(), None, committed]);
    let new = "You, not committed yet";
    assert_eq!(notes(&item, cx), [(1, new.to_string())]);
    assert_eq!(status(&item, cx).as_deref(), Some(new));
    frame(cx);
    assert!(cx.debug_bounds("info-blame").is_none(), "no click target");
    assert_eq!(runs(&item, cx), 1);
}

#[gpui_kit::test]
fn the_card_and_the_info_bar_open_the_commit(cx: &mut TestAppContext) {
    let (_project, head, workspace, item, cx) = open_repository(NOTE_ON, cx);
    assert_eq!(
        status(&item, cx).as_deref(),
        Some("Ada Lovelace (just now)")
    );
    frame(cx);
    assert!(
        cx.debug_bounds("info-blame-card").is_some(),
        "the item shows the card under the pointer"
    );
    let info_bar = cx.debug_bounds("info-blame").expect("the item");
    cx.simulate_click(info_bar.center(), gpui_kit::Modifiers::default());
    settle(cx);
    assert_eq!(commits(&workspace, cx), std::slice::from_ref(&head));
    keys("cmd-w", cx);
    assert!(commits(&workspace, cx).is_empty());

    // The note's card, as the pointer on the note shows it.
    let build = cx.update(|_, cx| {
        let notes = item.read(cx).editor().read(cx).line_annotations();
        notes[0].card.clone().expect("a card")
    });
    let card = cx.update(|window, cx| build(window, cx));
    settle(cx);
    let card: Entity<BlameCard> = card.downcast().expect("the blame card");
    cx.update(|_, cx| {
        let card = card.read(cx);
        assert_eq!(card.commit().author_name, "Ada Lovelace");
        assert_eq!(card.commit().author_email, "ada@example.invalid");
        assert_eq!(card.commit().short_oid(), &head[..7]);
        assert_eq!(
            card.message(),
            "Add the answer\n\nForty-two, as the book says."
        );
        let date = card.date(glint_l10n::Locale::En).expect("a date");
        assert!(date.contains(" at "), "{date}");
    });
    // It draws the message's body, not its subject alone.
    cx.draw(point(px(0.), px(0.)), size(px(600.), px(400.)), |_, _| {
        card.clone().into_any_element()
    });
    let body = cx.debug_bounds("commit-card-body").expect("the body");
    assert!(body.size.height > px(0.) && body.size.width > px(0.));
    card.update(cx, |card, cx| card.copy_id(cx));
    let copied = cx.read_from_clipboard().and_then(|clip| clip.text());
    assert_eq!(copied.as_ref(), Some(&head));
    cx.update(|window, cx| card.update(cx, |card, cx| card.open_commit(window, cx)));
    settle(cx);
    assert_eq!(commits(&workspace, cx), [head]);
}

/// The card lies over the text, and a press on it is the card's alone: the caret stays on the line
/// the card is about, and so does the card until its button has the click.
#[gpui_kit::test]
fn a_press_on_the_card_does_not_reach_the_text(cx: &mut TestAppContext) {
    let (_project, head, workspace, item, cx) = open_repository(NOTE_ON, cx);
    frame(cx);
    let note = cx.update(|_, cx| {
        let editor = item.read(cx).editor().read(cx);
        editor.annotation_bounds()[0].1.center()
    });
    let info_bar = cx.debug_bounds("info-blame").expect("the item").center();
    for (place, at) in [("the note", note), ("the info bar", info_bar)] {
        cx.simulate_mouse_move(at, None, gpui_kit::Modifiers::default());
        settle(cx);
        frame(cx);
        cx.update(|window, cx| window.click("blame-card-open", cx));
        settle(cx);
        assert_eq!(commits(&workspace, cx), [head.as_str()], "{place}");
        keys("cmd-w", cx);
        assert_eq!(notes(&item, cx), [(0, NOTE.to_string())], "{place}");
    }
}

/// VS Code's two toggles and Error Lens' write the person's settings, which the open editor
/// follows, and the templates take the commit's fields.
#[gpui_kit::test]
fn toggles_and_templates(cx: &mut TestAppContext) {
    let (_project, head, workspace, item, cx) = open_repository("{}", cx);
    assert!(notes(&item, cx).is_empty(), "off, as in VS Code");
    run("git.blame.toggleEditorDecoration", &workspace, cx);
    assert_eq!(notes(&item, cx), [(0, NOTE.to_string())]);
    run("git.blame.toggleStatusBarItem", &workspace, cx);
    assert_eq!(status(&item, cx), None);
    run("git.blame.toggleStatusBarItem", &workspace, cx);
    assert!(status(&item, cx).is_some());
    let error_lens = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let editor = item.read(cx).editor().read(cx);
            let written = glint_base::config::settings(cx).error_lens.enabled;
            (written, editor.options().inline_diagnostics.enabled)
        })
    };
    assert_eq!(error_lens(cx), (false, false), "off in Glint");
    run("errorLens.toggle", &workspace, cx);
    assert_eq!(error_lens(cx), (true, true));
    run("errorLens.toggle", &workspace, cx);
    assert_eq!(error_lens(cx), (false, false));

    settings(
        r#"{
            "git.blame.editorDecoration.enabled": true,
            "git.blame.editorDecoration.template":
                "${authorName} | ${subject} | ${hash} | ${authorDateAgo}",
            "git.blame.statusBarItem.template": "${subject} by ${authorName}"
        }"#,
        cx,
    );
    let note = format!("Ada Lovelace | Add the answer | {head} | just now");
    assert_eq!(notes(&item, cx), [(0, note)]);
    let label = status(&item, cx);
    assert_eq!(label.as_deref(), Some("Add the answer by Ada Lovelace"));
    run("git.blame.toggleEditorDecoration", &workspace, cx);
    assert!(notes(&item, cx).is_empty(), "off again");
}
