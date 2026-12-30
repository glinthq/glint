//! A file's history: the Git tool's History filtered to one file, from every place that offers it;
//! what its rows open; what the `git.timeline.*` keys change; and what it shows when git cannot
//! read it.

use glint_app::workspace::Workspace;
use glint_base::item::{OpenMode, TabItem as _};
use glint_git_ui::git::{FileHistoryRow, GitTool};
use glint_tabs::items::revision::{Revision, RevisionDiffItem, RevisionFileItem};
use glint_tabs::items::tools::{CommitItem, FilesItem, GitItem};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};

use crate::common::{
    Project, choose, click, frame, keys, open, options, right_click, run, settings, settle, window,
};

const FIRST: &str = "fn one() {}\n";
const SECOND: &str = "fn one() {}\nfn two() {}\n";
const THIRD: &str = "fn one() {}\nfn two() {}\nfn three() {}\n";

const ELEMENT: &str = "src/element.rs";
/// The file's history, as [`rows`] tells it.
const HISTORY: [&str; 3] = [
    "Grow element",
    "Rename to element, renamed from old.rs",
    "Add old",
];

/// A repository where `src/old.rs` was added, renamed to `src/element.rs` and grown, with a
/// commit of another file in between.
fn repository() -> Project {
    let project = Project::new(&[("src/old.rs", FIRST), (".gitignore", "*.log\n")]);
    project.git(&["init", "-q", "-b", "main"]);
    commit(&project, "Add old");
    project.git(&["mv", "src/old.rs", ELEMENT]);
    commit(&project, "Rename to element");
    project.write("notes.txt", "not the file\n");
    commit(&project, "Another file");
    project.write(ELEMENT, SECOND);
    commit(&project, "Grow element");
    project
}

/// Commits everything: written by Ada long ago, committed now.
fn commit(project: &Project, message: &str) {
    project.git(&["add", "-A"]);
    let author = "--author=Ada Lovelace <ada@example.invalid>";
    let date = "--date=1700000000 +0000";
    project.git(&["commit", "-q", author, date, "-m", message]);
}

fn rev(project: &Project, rev: &str) -> String {
    project.git(&["rev-parse", rev]).trim().to_owned()
}

fn git_tool(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<GitTool> {
    cx.update(|_, cx| {
        let tabs = workspace.read(cx).items_of::<GitItem>(cx);
        tabs[0].read(cx).tool().clone()
    })
}

/// The rows of the filtered History; none while it is the whole repository's.
fn rows(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    let tool = git_tool(workspace, cx);
    let rows = cx.update(|_, cx| tool.read(cx).file_history_rows());
    rows.into_iter()
        .map(|row| match row {
            FileHistoryRow::Commit {
                summary,
                renamed_from: Some(from),
                ..
            } => format!("{summary}, renamed from {from}"),
            FileHistoryRow::Commit { summary, .. } => summary,
            other => format!("{other:?}"),
        })
        .collect()
}

/// A window with the history of `src/element.rs`.
fn element_history<'a>(
    project: &Project,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    settle(cx);
    open(&project.path(ELEMENT), OpenMode::Permanent, &workspace, cx);
    run("git.viewFileHistory", &workspace, cx);
    (workspace, cx)
}

/// The element of the `at`th commit of the filtered History.
fn row(at: usize, cx: &mut VisualTestContext) -> (&'static str, usize) {
    frame(cx);
    cx.update(|window, _| {
        let mut drawn = (0..100).filter(|ix| window.try_find(("git-file-commit", *ix)).is_some());
        ("git-file-commit", drawn.nth(at).expect("the row"))
    })
}

/// Opens the menu of the tab in front.
fn tab_menu(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    let tab = cx.update(|_, cx| {
        let pane = workspace.read(cx).active_pane().read(cx);
        pane.active_item().expect("a tab").item_id()
    });
    right_click(("tab-slot", tab.as_u64()), cx);
}

/// Opens the menu of a file in the Explorer, `selector` being its row.
fn explorer_menu(
    selector: &'static str,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) {
    run("workbench.view.explorer", workspace, cx);
    frame(cx);
    let row = cx.debug_bounds(selector).expect("the file's row").center();
    cx.simulate_mouse_down(row, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(row, MouseButton::Right, Modifiers::default());
    settle(cx);
}

const MENU_ROW: &str = "Open File History";

/// The command, a tab's menu, the Explorer's and blame's card open it, and ✕ goes back to the whole
/// repository's. For a file git does not track none of them does.
#[gpui_kit::test]
fn every_entry_point_opens_it(cx: &mut TestAppContext) {
    let project = repository();
    project.write("scratch.txt", "untracked\n");
    project.write("debug.log", "ignored\n");
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    settle(cx);
    let element = project.path(ELEMENT);
    type Way = fn(&Entity<Workspace>, &mut VisualTestContext);
    let ways: [(&str, Way); 4] = [
        ("the command", |workspace, cx| {
            run("git.viewFileHistory", workspace, cx)
        }),
        // It crashed once: the menu asks for the file's state while its pane draws.
        ("the tab's menu", |workspace, cx| {
            tab_menu(workspace, cx);
            choose(MENU_ROW, cx);
        }),
        ("the Explorer's menu", |workspace, cx| {
            explorer_menu("files-row-element.rs", workspace, cx);
            choose(MENU_ROW, cx);
        }),
        ("blame's card", |_, cx| {
            let blame = cx.debug_bounds("info-blame").expect("the info bar's item");
            cx.simulate_mouse_move(blame.center(), None, Modifiers::default());
            settle(cx);
            click("blame-card-history", cx);
        }),
    ];
    for (way, open_it) in ways {
        open(&element, OpenMode::Permanent, &workspace, cx);
        open_it(&workspace, cx);
        assert_eq!(rows(&workspace, cx), HISTORY, "{way}");
        assert_eq!(cx.debug_bounds("git-commit-subject-0"), None, "{way}");
        click("git-file-history-close", cx);
        assert!(rows(&workspace, cx).is_empty(), "{way}: ✕");
        let commit = cx.debug_bounds("git-commit-subject-0");
        assert!(commit.is_some(), "{way}: every commit is listed again");
    }

    let files = cx.update(|_, cx| {
        let tabs = workspace.read(cx).items_of::<FilesItem>(cx);
        tabs[0].read(cx).tool().clone()
    });
    for (name, selector) in [
        ("scratch.txt", "files-row-scratch.txt"),
        ("debug.log", "files-row-debug.log"),
    ] {
        let path = project.path(name);
        open(&path, OpenMode::Permanent, &workspace, cx);
        run("git.viewFileHistory", &workspace, cx);
        tab_menu(&workspace, cx);
        choose(MENU_ROW, cx);
        keys("escape", cx);
        assert!(rows(&workspace, cx).is_empty(), "{name}");
        explorer_menu(selector, &workspace, cx);
        let target = cx.update(|_, cx| files.read(cx).file_history_target());
        assert_eq!(target, Some((path, false)), "dimmed there");
        keys("escape", cx);
    }
}

/// A click on a commit previews what it did to the file, a double click keeps the tab; its menu
/// opens the file as it was then, opens the commit and copies its id.
#[gpui_kit::test]
fn a_row_opens_its_diff_the_old_file_and_the_commit(cx: &mut TestAppContext) {
    let project = repository();
    let (workspace, cx) = element_history(&project, cx);
    // The diffs open in tabs: the title, the file's name before, both texts.
    let diffs = |cx: &mut VisualTestContext| -> Vec<(String, String, String, String)> {
        cx.update(|_, cx| {
            let items = workspace.read(cx).items_of::<RevisionDiffItem>(cx);
            let diffs = items.iter().map(|item| {
                let item = item.read(cx);
                let model = item.view().read(cx).model();
                (
                    item.tab_title(cx).to_string(),
                    item.previous_path().to_string(),
                    model.old_text().to_string(),
                    model.new_text().to_string(),
                )
            });
            diffs.collect()
        })
    };
    let title = |name: &str, commit: &str| format!("{name} ({})", &rev(&project, commit)[..7]);
    let diff = |commit: &str, before: &str, old: &str, new: &str| {
        let title = title("element.rs", commit);
        (title, before.to_owned(), old.to_owned(), new.to_owned())
    };
    let renamed = diff("HEAD~2", "src/old.rs", FIRST, FIRST);
    let grown = diff("HEAD", ELEMENT, FIRST, SECOND);
    // In the commit that added the file all of it is new.
    let last = row(2, cx);
    click(last, cx);
    let added = diffs(cx);
    let [(_, before, old, new)] = &added[..] else {
        panic!("{added:?}");
    };
    assert_eq!([before, old, new], ["src/old.rs", "", FIRST]);
    let second = row(1, cx);
    click(second, cx);
    assert_eq!(diffs(cx), std::slice::from_ref(&renamed));
    let first = row(0, cx);
    click(first, cx);
    let taken = std::slice::from_ref(&grown);
    assert_eq!(diffs(cx), taken, "the preview's tab is taken");
    cx.update(|window, cx| window.double_click(second, cx));
    settle(cx);
    click(first, cx);
    assert_eq!(diffs(cx), [renamed, grown], "the first is kept");

    right_click(last, cx);
    choose("Open File at This Commit", cx);
    let (tab, text, editable) = cx.update(|_, cx| {
        let items = workspace.read(cx).items_of::<RevisionFileItem>(cx);
        let item = items[0].read(cx);
        let document = item.editor().read(cx).document().read(cx);
        (
            item.tab_title(cx).to_string(),
            document.text().to_string(),
            document.is_editable(),
        )
    });
    assert_eq!(tab, title("old.rs", "HEAD~3"));
    assert_eq!((text.as_str(), editable), (FIRST, false));

    right_click(first, cx);
    choose("Open Commit", cx);
    let opened = cx.update(|_, cx| {
        let items = workspace.read(cx).items_of::<CommitItem>(cx);
        items[0].read(cx).oid(cx).to_string()
    });
    assert_eq!(opened, rev(&project, "HEAD"));
    right_click(last, cx);
    choose("Copy Commit Hash", cx);
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied, Some(rev(&project, "HEAD~3")));

    // Anywhere else there is no commit for a menu.
    right_click("git-file-history-close", cx);
    let tool = git_tool(&workspace, cx);
    assert_eq!(cx.update(|_, cx| tool.read(cx).menu_commit()), None);
}

/// `git.timeline.*` choose the author, the date and the row of uncommitted changes, with VS Code's
/// defaults. The list is read again when HEAD moves.
#[gpui_kit::test]
fn the_rows_follow_the_timeline_keys_and_new_commits(cx: &mut TestAppContext) {
    let project = repository();
    project.write(ELEMENT, THIRD);
    let (workspace, cx) = element_history(&project, cx);
    let tool = git_tool(&workspace, cx);
    // Who wrote the newest commit, and which of its two times shows.
    let newest = |cx: &mut VisualTestContext| {
        let rows = cx.update(|_, cx| tool.read(cx).file_history_rows());
        let commits = rows.into_iter().filter_map(|row| match row {
            FileHistoryRow::Commit { author, time, .. } => Some((author, time)),
            _ => None,
        });
        commits.into_iter().next().expect("a commit")
    };
    let time = |format: &str| -> i64 {
        let time = project.git(&["log", "-1", &format!("--format={format}")]);
        time.trim().parse().expect("seconds")
    };
    assert_eq!(rows(&workspace, cx), HISTORY);
    assert_eq!(newest(cx), (Some("Ada Lovelace".into()), time("%ct")));

    settings(
        r#"{
            "git.timeline.showAuthor": false,
            "git.timeline.date": "authored",
            "git.timeline.showUncommitted": true
        }"#,
        cx,
    );
    let uncommitted = ["Uncommitted"];
    assert_eq!(rows(&workspace, cx), [&uncommitted[..], &HISTORY].concat());
    assert_eq!(newest(cx), (None, 1_700_000_000));

    let refresh = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| tool.update(cx, |tool, cx| tool.refresh(cx)));
        settle(cx);
    };
    commit(&project, "Three functions");
    refresh(cx);
    let more = ["Three functions"];
    assert_eq!(rows(&workspace, cx), [&more[..], &HISTORY].concat());
    project.git(&["reset", "-q", "--hard", "HEAD~1"]);
    refresh(cx);
    assert_eq!(rows(&workspace, cx), HISTORY);
}

/// git's error stands in the list with Retry, which reads again; a diff of a commit git does not
/// have says so instead of being empty.
#[gpui_kit::test]
fn what_git_cannot_read_says_why_and_retries(cx: &mut TestAppContext) {
    let project = repository();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    settle(cx);
    let element = project.path(ELEMENT);
    open(&element, OpenMode::Permanent, &workspace, cx);
    // The branch names a commit that is not there.
    let missing = "0123456789012345678901234567890123456789";
    let branch = project.read(".git/refs/heads/main");
    project.write(".git/refs/heads/main", format!("{missing}\n"));
    run("git.viewFileHistory", &workspace, cx);
    let shown = rows(&workspace, cx);
    assert!(
        matches!(&shown[..], [error] if error.starts_with("Error(\"fatal: ") && !error.contains("\\n")),
        "{shown:?}"
    );
    project.write(".git/refs/heads/main", branch);
    frame(cx);
    let retry = cx.update(|window, _| {
        let mut drawn = (0..100).map(|ix| ("git-file-history-retry", ix));
        drawn.find(|id: &(_, usize)| window.try_find(*id).is_some())
    });
    click(retry.expect("Retry"), cx);
    assert_eq!(rows(&workspace, cx), HISTORY);

    let revision = Revision {
        oid: missing.into(),
        short_oid: missing[..7].into(),
        path: ELEMENT.into(),
    };
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            let mode = OpenMode::Permanent;
            ws.open_commit_file_diff(revision, ELEMENT.into(), mode, window, cx)
        })
    });
    settle(cx);
    let error = cx.update(|_, cx| {
        let items = workspace.read(cx).items_of::<RevisionDiffItem>(cx);
        items[0].read(cx).error().map(str::to_owned)
    });
    assert!(error.is_some_and(|error| !error.is_empty()));
}
