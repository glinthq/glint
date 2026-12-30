//! Source control in Glint's window: the Git tool's count, the tabs of diffs and commits, the
//! branch picker, and the Changes tool. What the tools show by themselves is tested in
//! `glint-git-ui` and `glint-agent-ui`, what git does in `glint-git`.

use glint_agent_ui::changes::CopyPath;
use glint_app::workspace::Workspace;
use glint_base::actions::CreateBranch;
use glint_base::item::{OpenMode, TabItem as _};
use glint_base::tools::{Dock, ToolId};
use glint_git_ui::git::{GitTool, Section};
use glint_project::git::{CommitFileKind, LogScope};
use glint_tabs::items::tools::{AgentItem, ChangesItem, CommitItem, DiffItem, GitItem};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use crate::common::{self, Project};

const MAIN: &str = "src/main.rs";
const CODE: &str =
    "fn main() {\n    let answer = 42;\n    println!(\"{answer}\");\n}\n\nfn helper() {}\n";

/// A repository on `main` with one commit.
fn repository() -> Project {
    let project = Project::new(&[(MAIN, CODE), ("README.md", "# demo\n")]);
    project.commit();
    project
}

/// `CODE` with another answer.
fn answer(number: &str) -> String {
    CODE.replace("42", number)
}

fn git_tool(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<GitTool> {
    workspace.read_with(cx, |ws, cx| {
        let tools = ws.items_of::<GitItem>(cx);
        tools[0].read(cx).tool().clone()
    })
}

fn branch(project: &Project) -> String {
    let branch = project.git(&["branch", "--show-current"]);
    branch.trim().to_string()
}

/// The rows of the branch picker, while it is open.
fn picker(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<Vec<String>> {
    workspace.read_with(cx, |ws, cx| {
        let picker = ws.branch_picker()?;
        Some(picker.read(cx).delegate.row_labels())
    })
}

/// The Git tab counts what changed, a file that is both staged and changed again twice, and
/// nothing in a clean tree. A click on a changed file previews its diff. Staging its hunk leaves
/// the tab, empty now. A click on the staged file puts the other diff into the same tab, and a
/// double click keeps it.
#[gpui_kit::test]
fn source_control_counts_changes_and_its_diffs_stage_hunks(cx: &mut TestAppContext) {
    let project = repository();
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    let tool = git_tool(&workspace, cx);
    let count = |cx: &mut VisualTestContext| {
        common::run("git.refresh", &workspace, cx);
        workspace.read_with(cx, |ws, cx| {
            let badge = ws.items_of::<GitItem>(cx)[0].read(cx).tab_badge(cx);
            badge.map(|badge| badge.to_string())
        })
    };
    assert_eq!(count(cx), None);
    project.write(MAIN, answer("7"));
    project.write("README.md", "# changed\n");
    project.write("NEW.md", "new\n");
    assert_eq!(count(cx).as_deref(), Some("3"));

    // The row of a changed file: each section has its name above it.
    let row = |section: Section, cx: &mut VisualTestContext| {
        let rows = tool.read_with(cx, |tool, _| tool.change_rows());
        let of =
            |row: &(Section, std::path::PathBuf)| row.0 == section && row.1.ends_with("main.rs");
        let at = rows.iter().position(of).expect("the row");
        let staged = rows.iter().any(|row| row.0 == Section::Staged);
        let names = 1 + usize::from(staged && section == Section::Unstaged);
        ("git-change", at + names)
    };
    // The tabs of diffs: how many, which side the one in front shows and how many hunks, and
    // whether it is a preview.
    let shown = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |ws, cx| {
            let pane = ws.active_pane().read(cx);
            let tab = &pane.tabs()[pane.active_index()];
            let diff = tab.item.to_any_entity().downcast::<DiffItem>();
            let diff = diff.expect("a diff is in front").read(cx);
            let hunks = diff.view().read(cx).model().hunks().len();
            let tabs = ws.items_of::<DiffItem>(cx).len();
            (tabs, diff.staged(), hunks, tab.preview)
        })
    };
    let changed = row(Section::Unstaged, cx);
    common::click(changed, cx);
    assert_eq!(shown(cx), (1, false, 1, true));

    cx.update(|window, cx| {
        let diff = workspace.read(cx).items_of::<DiffItem>(cx).remove(0);
        let keyboard = diff.read(cx).focus_handle(cx);
        window.focus(&keyboard, cx);
    });
    common::keys("cmd-k alt-cmd-s", cx);
    common::settle(cx);
    let staged = project.git(&["diff", "--cached", "--name-only"]);
    assert_eq!(staged.trim(), MAIN);
    assert_eq!(shown(cx), (1, false, 0, true));

    project.write(MAIN, answer("8"));
    assert_eq!(count(cx).as_deref(), Some("4"));
    let staged = row(Section::Staged, cx);
    common::click(staged, cx);
    assert_eq!(shown(cx), (1, true, 1, true));
    common::frame(cx);
    cx.update(|window, cx| window.double_click(staged, cx));
    common::settle(cx);
    assert_eq!(shown(cx), (1, true, 1, false));
}

/// A click on a commit in History opens a tab with its message, its files against its first
/// parent and the first one's diff; ↓ shows the next file's. A parent opens a tab of its own, and
/// a commit that has a tab already gets no second one.
#[gpui_kit::test]
fn history_rows_open_commit_details(cx: &mut TestAppContext) {
    let project = repository();
    project.write(MAIN, answer("7"));
    project.write("NOTES.md", "new\n");
    project.git(&["add", "-A"]);
    let message = "Tune the answer\n\nSeven is better.";
    project.git(&["commit", "-q", "-m", message]);
    let commits = project.git(&["log", "--format=%H"]);
    let commits: Vec<&str> = commits.lines().collect();
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    common::run("workbench.view.scm", &workspace, cx);

    let tool = git_tool(&workspace, cx);
    let newest = tool.read_with(cx, |tool, _| tool.history_row().expect("History"));
    common::click(("git-commit-row", newest), cx);
    let (tab, view) = workspace.read_with(cx, |ws, cx| {
        let pane = ws.active_pane().read(cx);
        let tab = &pane.tabs()[pane.active_index()];
        let commit = ws.items_of::<CommitItem>(cx).remove(0);
        let view = commit.read(cx).view().clone();
        ((tab.item.title(cx).to_string(), tab.preview), view)
    });
    assert_eq!(tab, (format!("Commit {}", &commits[0][..7]), true));
    let (files, words) = view.read_with(cx, |view, _| {
        let details = view.details().expect("it is read");
        let file = |file: &glint_project::git::CommitFile| (file.path.clone(), file.kind);
        let files: Vec<_> = details.files.iter().map(file).collect();
        let words = [details.info.summary.clone(), details.body().to_string()];
        (files, words)
    });
    let changed = [
        ("NOTES.md".into(), CommitFileKind::Added),
        (MAIN.into(), CommitFileKind::Modified),
    ];
    assert_eq!(files, changed);
    assert_eq!(words, ["Tune the answer", "Seven is better."]);
    let sides = |cx: &mut VisualTestContext| {
        view.read_with(cx, |view, cx| {
            let model = view.diff().read(cx).model();
            (model.old_text().to_string(), model.new_text().to_string())
        })
    };
    assert_eq!(sides(cx), (String::new(), "new\n".to_string()));
    cx.update(|window, cx| {
        let keyboard = view.read(cx).focus_handle(cx);
        window.focus(&keyboard, cx);
    });
    common::keys("down", cx);
    common::settle(cx);
    assert_eq!(sides(cx), (CODE.to_string(), answer("7")));

    let open = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |ws, cx| {
            let tabs = ws.items_of::<CommitItem>(cx).into_iter();
            let mut open: Vec<_> = tabs.map(|tab| tab.read(cx).oid(cx).to_string()).collect();
            open.sort_by_key(|oid| commits.iter().position(|commit| commit == oid));
            open
        })
    };
    common::click(("commit-parent", 0_usize), cx);
    assert_eq!(open(cx), commits);
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.open_commit(commits[0], OpenMode::Preview, window, cx)
        })
    });
    common::settle(cx);
    assert_eq!(open(cx), commits);
}

/// Side by side, the diff of the working tree edits the file itself: what is typed on the right
/// is in the file's document, the diff follows it, and a save writes the file.
#[gpui_kit::test]
fn the_working_tree_diff_edits_the_file(cx: &mut TestAppContext) {
    let project = repository();
    project.write(MAIN, answer("7"));
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    let path = project.path(MAIN);
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.open_diff(&path, false, OpenMode::Permanent, window, cx)
        })
    });
    common::settle(cx);
    let diff = workspace.read_with(cx, |ws, cx| ws.items_of::<DiffItem>(cx).remove(0));
    diff.update(cx, |diff, cx| diff.set_side_by_side(true, cx));
    common::frame(cx);
    common::settle(cx);
    // The hunks, whether the tab says that it is not saved, and the document's last line.
    let state = |cx: &mut VisualTestContext| {
        diff.read_with(cx, |diff, cx| {
            let hunks = diff.view().read(cx).model().hunks().len();
            let text = diff
                .document()
                .expect("the file's document")
                .read(cx)
                .text();
            let last = text.to_string().lines().last().map(str::to_string);
            (hunks, diff.is_dirty(cx), last)
        })
    };
    assert_eq!(state(cx), (1, false, Some("fn helper() {}".into())));
    let sides = diff.read_with(cx, |diff, cx| diff.view().read(cx).editors());
    let (_, right) = sides.expect("two editors");
    right.update(cx, |right, cx| {
        right.go_to(7, 0, cx);
        right.handle_text_input("// note\n", cx);
    });
    common::settle(cx);
    assert_eq!(state(cx), (2, true, Some("// note".into())));

    let saved = cx.update(|window, cx| diff.update(cx, |diff, cx| diff.save(window, cx)));
    common::settle(cx);
    drop(saved);
    assert_eq!(project.read(MAIN), answer("7") + "// note\n");
    assert_eq!(state(cx), (2, false, Some("// note".into())));
}

/// The branch picker makes the branch that is typed and switches to it, and switches to the one
/// that is picked; Create Branch starts at the name. What git refuses is said and changes
/// nothing. History's own list only picks what the graph shows, and checks nothing out.
#[gpui_kit::test]
fn the_branch_picker_switches_branches_and_scopes_the_history(cx: &mut TestAppContext) {
    let project = repository();
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    common::run("workbench.view.scm", &workspace, cx);
    let rows = |cx: &mut VisualTestContext| picker(&workspace, cx).expect("the picker");
    let pick = |typed: &str, cx: &mut VisualTestContext| {
        common::typed(typed, cx);
        let first = rows(cx);
        common::keys("enter", cx);
        common::settle(cx);
        assert_eq!(picker(&workspace, cx), None, "it closed");
        first
    };
    common::run("git.checkout", &workspace, cx);
    assert_eq!(rows(cx)[0], "Create new branch…");
    assert!(rows(cx).contains(&"main".to_string()));
    let made = pick("feat/picker", cx);
    assert_eq!(made[0], "Create branch 'feat/picker'");
    assert_eq!(branch(&project), "feat/picker");
    common::run("git.checkout", &workspace, cx);
    assert_eq!(pick("main", cx), ["# Branches", "main"]);
    assert_eq!(branch(&project), "main");
    cx.dispatch_action(CreateBranch);
    common::settle(cx);
    assert_eq!(rows(cx), ["! Type a name for the new branch"]);
    pick("side", cx);
    assert_eq!(branch(&project), "side");

    // Git does not switch over a change that it would overwrite.
    project.write("side.txt", "side\n");
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "side work"]);
    project.write(MAIN, answer("1"));
    project.git(&["commit", "-q", "-am", "the side's answer"]);
    project.write(MAIN, answer("2"));
    let refused = "Cannot switch to main".to_string();
    assert!(!common::said(&workspace, cx).contains(&refused));
    common::run("git.checkout", &workspace, cx);
    pick("main", cx);
    assert_eq!(branch(&project), "side");
    assert!(common::said(&workspace, cx).contains(&refused));

    project.git(&["checkout", "-q", MAIN]);
    project.git(&["switch", "-q", "main"]);
    common::run("git.refresh", &workspace, cx);
    let tool = git_tool(&workspace, cx);
    let graph = |cx: &mut VisualTestContext| {
        tool.read_with(cx, |tool, _| {
            let log = &tool.snapshot().expect("it is read").log;
            let commits: Vec<_> = log.iter().map(|commit| commit.summary.clone()).collect();
            (tool.history_scope().clone(), commits)
        })
    };
    assert_eq!(graph(cx), (LogScope::Auto, vec!["init".to_string()]));
    let of_the_side = ["the side's answer", "side work", "init"].map(str::to_string);
    let refs = "workbench.scm.action.graph.pickHistoryItemRefs";
    common::run(refs, &workspace, cx);
    assert_eq!(rows(cx)[..3], ["Auto", "All", "# Branches"]);
    common::keys("down enter", cx);
    common::settle(cx);
    assert_eq!(graph(cx), (LogScope::All, of_the_side.to_vec()));
    common::run(refs, &workspace, cx);
    assert_eq!(pick("side", cx), ["# Branches", "side"]);
    let side = LogScope::Ref("refs/heads/side".into());
    assert_eq!(graph(cx), (side, of_the_side.to_vec()));
    assert_eq!(branch(&project), "main");
}

/// The Changes tool compares the branch with the one it left: its commits, what is not committed
/// yet and new files. A click or a right click picks a file; the menu marks it as viewed, copies
/// its path and puts it into the chat's field. Other sides can be picked, and the file stays
/// picked while it is there.
#[gpui_kit::test]
fn changes_compare_the_branch_with_the_one_it_left(cx: &mut TestAppContext) {
    // The chat asks for its CLI on threads of its own.
    cx.executor().allow_parking();
    let project = repository();
    project.git(&["switch", "-q", "-c", "feature"]);
    project.write("README.md", "# trimmed\n");
    project.git(&["commit", "-q", "-am", "Trim"]);
    project.write(MAIN, answer("7"));
    project.write("NOTES.md", "new\n");
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.new_tool(ToolId::Changes, Some(Dock::Right), window, cx)
        })
    });
    common::settle(cx);
    let tool = workspace.read_with(cx, |ws, cx| {
        let tools = ws.items_of::<ChangesItem>(cx);
        tools[0].read(cx).tool().clone()
    });
    let files = |cx: &mut VisualTestContext| {
        tool.read_with(cx, |tool, _| {
            let files = tool.comparison().map(|it| it.files.clone());
            let files = files.unwrap_or_default().into_iter();
            files
                .map(|it| (it.path.display().to_string(), it.kind))
                .collect::<Vec<_>>()
        })
    };
    let picked = |cx: &mut VisualTestContext| {
        tool.read_with(cx, |tool, _| {
            let file = tool.selected_file();
            file.map(|file| file.path.display().to_string())
        })
    };
    let base = tool.read_with(cx, |tool, _| tool.base().map(str::to_string));
    assert_eq!(base.as_deref(), Some("main"));
    let named = |path: &str, kind| (path.to_string(), kind);
    let notes = named("NOTES.md", CommitFileKind::Added);
    let main = named(MAIN, CommitFileKind::Modified);
    let readme = named("README.md", CommitFileKind::Modified);
    assert_eq!(files(cx), [notes.clone(), readme, main.clone()]);
    assert_eq!(picked(cx).as_deref(), Some("NOTES.md"));

    let row = |selector: &'static str, cx: &mut VisualTestContext| {
        common::frame(cx);
        let bounds = cx.debug_bounds(selector);
        bounds.expect(selector).center()
    };
    let third = row("changes-file-2", cx);
    cx.simulate_click(third, gpui_kit::Modifiers::none());
    common::settle(cx);
    assert_eq!(picked(cx).as_deref(), Some(MAIN));
    let second = row("changes-file-1", cx);
    let right = gpui_kit::MouseButton::Right;
    cx.simulate_mouse_down(second, right, gpui_kit::Modifiers::none());
    cx.simulate_mouse_up(second, right, gpui_kit::Modifiers::none());
    common::settle(cx);
    assert_eq!(picked(cx).as_deref(), Some("README.md"));
    common::keys("escape", cx);
    let viewed = tool.update(cx, |tool, cx| {
        tool.toggle_viewed(cx);
        tool.copy_path(CopyPath::Relative, cx);
        tool.add_selected_to_chat(cx);
        tool.is_viewed(tool.selected_file().expect("a file"))
    });
    common::settle(cx);
    assert!(viewed);
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("README.md"));
    let drafts = workspace.read_with(cx, |ws, cx| {
        let chats = ws.items_of::<AgentItem>(cx).into_iter();
        let draft = |chat: Entity<AgentItem>| chat.read(cx).tool().read(cx).draft(cx);
        chats.map(draft).collect::<Vec<_>>()
    });
    assert_eq!(drafts, ["@README.md "]);

    // Against the branch itself there is only what is not committed.
    tool.update(cx, |tool, cx| {
        tool.select(2, cx);
        tool.pick_base(Some("feature".into()), cx);
    });
    common::settle(cx);
    assert_eq!(files(cx), [notes, main]);
    assert_eq!(picked(cx).as_deref(), Some(MAIN));
    tool.update(cx, |tool, cx| {
        tool.pick_base(Some("main".into()), cx);
        tool.pick_target(Some("main".into()), cx);
    });
    common::settle(cx);
    assert!(files(cx).is_empty());
}
