//! A chat in a git worktree of its own: the menu that picks where it works, the note on where it
//! starts, the branch chip, and the steps, links and changes that are the worktree's.
//!
//! The agents are stand-in programs of `glint_agent::fake`, shell scripts, so the tests that talk
//! to one run on macOS and Linux.

use crate::common;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use common::{frame, open, record, with_window};
use glint_agent::fake::{self, Step};
use glint_agent_ui::agent::{AgentEvent, AgentView, Place, WorktreeOptions};
use glint_platform::timing::HANG_GUARD;
use glint_theme::Platform;
use glint_tools::test_support::{TempDir, git, git_options, init_repo, write};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, ElementId, Entity, TestAppContext, Window};

/// A repository with one commit on main.
fn repository() -> TempDir {
    let dir = TempDir::new("worktree-chat").expect("temp dir");
    init_repo(dir.path()).expect("a repository");
    write(dir.path(), "src/lib.rs", "pub fn a() {}\n").expect("a file");
    commit(&dir);
    dir
}

fn commit(dir: &TempDir) {
    git(dir.path(), &["add", "-A"]).expect("staged");
    git(dir.path(), &["commit", "-q", "-m", "more"]).expect("a commit");
}

/// A chat with nothing in it yet.
struct Chat {
    window: AnyWindowHandle,
    view: Entity<AgentView>,
    events: Rc<RefCell<Vec<AgentEvent>>>,
}

impl Chat {
    /// In `root`; `kept` is where the last new chat worked (`glint.agent.worktree`).
    fn open(cx: &mut TestAppContext, root: &Path, kept: Place) -> Self {
        cx.executor().allow_parking();
        let root = root.to_path_buf();
        let options = WorktreeOptions {
            git: git_options(),
            ..Default::default()
        };
        let (window, view) = open(cx, move |window, cx| {
            let mut view = AgentView::new(Some(root), "/nonexistent/claude", window, cx);
            view.set_worktree_options(options, kept, cx);
            view
        });
        let events = record(cx, &view);
        let chat = Self {
            window,
            view,
            events,
        };
        chat.settle(cx);
        chat
    }

    /// Takes in what git and the agent have answered.
    fn settle(&self, cx: &mut TestAppContext) {
        for _ in 0..3 {
            cx.run_until_parked();
            self.view.update(cx, |view, cx| view.pump(cx));
            frame(cx, self.window);
        }
    }

    /// Waits until `done` holds: the agent answers in its own time. The minute is a guard
    /// against a hang, not a window.
    fn until(&self, cx: &mut TestAppContext, what: &str, done: impl Fn(&AgentView, &App) -> bool) {
        let deadline = Instant::now() + HANG_GUARD;
        loop {
            self.settle(cx);
            if self.read(cx, &done) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn read<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&AgentView, &App) -> R) -> R {
        cx.update(|cx| f(self.view.read(cx), cx))
    }

    fn act(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut Window, &mut App)) {
        cx.update_window(self.window, |_, window, cx| f(window, cx))
            .expect("window");
        self.settle(cx);
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) {
        self.act(cx, |window, cx| window.click(id, cx));
    }

    /// Picks a row of the menu that says where the chat works.
    fn pick(&self, cx: &mut TestAppContext, row: usize) {
        self.click(cx, "agent-where");
        self.act(cx, |window, cx| window.within("popup-menu").click(row, cx));
    }

    /// That menu: each row, ticked or not, with the reason when it cannot be picked; and what its
    /// button says.
    fn places(&self, cx: &mut TestAppContext) -> (Vec<String>, String) {
        self.read(cx, |view, _| {
            let rows = view.where_rows().into_iter().map(|row| {
                let tick = if row.ticked { "✓ " } else { "" };
                let why = row.dimmed.map(|why| format!(": {why}")).unwrap_or_default();
                format!("{tick}{}{why}", row.label)
            });
            (rows.collect(), view.where_label())
        })
    }

    /// What each row of that menu says under its name.
    fn where_says(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.read(cx, |view, _| {
            let rows = view.where_rows().into_iter();
            rows.map(|row| row.description).collect()
        })
    }

    /// Sends the chat's first message to a stand-in for Claude Code: it answers with `steps`, and
    /// ends its turn when `ends`.
    fn send(&self, cx: &mut TestAppContext, bin: &TempDir, steps: &[Step], ends: bool) {
        let started = [
            Step::Read,
            fake::initialized(),
            fake::session_started("wt-chat"),
            Step::Read,
        ];
        let result = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#;
        let end = ends.then(|| Step::Say(result.into()));
        let steps: Vec<Step> = started
            .into_iter()
            .chain(steps.iter().cloned())
            .chain(end)
            .collect();
        let program = fake::write(bin.path(), &steps).expect("the stand-in");
        with_window(cx, self.window, &self.view, |view, window, cx| {
            view.set_program(&program.display().to_string(), window, cx);
            view.insert_into_prompt("Fix the caret", window, cx);
            view.submit(window, cx);
        });
    }

    /// What the chat asked the app for since this was last asked.
    fn events(&self) -> Vec<AgentEvent> {
        self.events.take()
    }
}

/// Where a new chat works is picked in a menu, and the app keeps the pick. Once it has started, the
/// menu only says where it works.
#[cfg(unix)]
#[gpui_kit::test]
fn the_where_menu(cx: &mut TestAppContext) {
    let project = repository();
    let chat = Chat::open(cx, project.path(), Place::Local);
    let places = |rows: &[&str], label: &str| {
        let rows: Vec<_> = rows.iter().map(|row| (*row).to_owned()).collect();
        (rows, label.to_owned())
    };
    let local = places(&["✓ Local", "Worktree", "Several Agents"], "Local");
    assert_eq!(chat.places(cx), local);
    assert_eq!(
        chat.where_says(cx),
        [
            "Works in the project folder.",
            "Works on its own branch in a copy of the project. You review and merge it.",
            "Each agent works on its own branch. You compare and merge one.",
        ]
    );
    chat.pick(cx, 1);
    assert_eq!(chat.events(), [AgentEvent::PlacePicked { worktree: true }]);
    let worktree = places(&["Local", "✓ Worktree", "Several Agents"], "Worktree");
    assert_eq!(chat.places(cx), worktree);
    chat.pick(cx, 0);
    assert_eq!(chat.places(cx), local);

    let bin = TempDir::new("worktree-agent").expect("temp dir");
    chat.send(cx, &bin, &[], true);
    chat.until(cx, "the turn", |view, _| {
        !view.session().thread().is_running() && !view.is_blank()
    });
    assert_eq!(chat.places(cx), places(&["✓ Local"], "Local"));
    assert_eq!(chat.where_says(cx), ["Works in the project folder."]);
    chat.events();
    chat.pick(cx, 0);
    assert!(chat.events().is_empty());
}

/// Without a repository, or without a commit to start from, Worktree says why it cannot be
/// picked and the chat works locally, whatever the last one did.
#[gpui_kit::test]
fn no_repository_dims_worktree(cx: &mut TestAppContext) {
    let dir = TempDir::new("worktree-none").expect("temp dir");
    for (why, init) in [
        ("The project is not a git repository.", false),
        ("The repository has no commit yet.", true),
    ] {
        if init {
            init_repo(dir.path()).expect("a repository");
        }
        let chat = Chat::open(cx, dir.path(), Place::Worktree);
        let rows = [
            "✓ Local".to_owned(),
            format!("Worktree: {why}"),
            format!("Several Agents: {why}"),
        ];
        assert_eq!(chat.places(cx), (rows.into(), "Local".to_owned()));
        chat.pick(cx, 1);
        assert_eq!(chat.places(cx).1, "Local");
        assert!(chat.events().is_empty(), "the kept choice stays");
    }
}

/// Under a new Worktree chat's field, where it starts and what stays behind. It follows the
/// project's commits and changes.
#[gpui_kit::test]
fn the_start_note(cx: &mut TestAppContext) {
    let project = repository();
    let chat = Chat::open(cx, project.path(), Place::Worktree);
    let head = || {
        let id = git(project.path(), &["rev-parse", "--short=7", "HEAD"]).expect("a commit");
        format!("Starts from main at {}", id.trim())
    };
    let note = |cx: &mut TestAppContext| chat.read(cx, |view, _| view.start_note());
    assert_eq!(note(cx), Some(head()));
    let look = |cx: &mut TestAppContext| {
        chat.view.update(cx, |view, cx| view.git_changed(cx));
        chat.settle(cx);
    };
    for (file, changes) in [
        ("src/lib.rs", "1 uncommitted change stays in the project"),
        ("new.rs", "2 uncommitted changes stay in the project"),
    ] {
        write(project.path(), file, "changed\n").expect("a file");
        look(cx);
        assert_eq!(note(cx), Some(format!("{} · {changes}", head())));
    }
    commit(&project);
    look(cx);
    assert_eq!(note(cx), Some(head()));
    chat.pick(cx, 0);
    assert_eq!(note(cx), None, "a local chat starts nowhere else");
}

/// Where a chat in a worktree works: the branch, and the rows that its menu in Chats has for the
/// worktree. While the agent works, what cannot be done yet is dimmed and says why.
#[cfg(unix)]
#[gpui_kit::test]
fn a_worktrees_branch_and_its_rows(cx: &mut TestAppContext) {
    let project = repository();
    let bin = TempDir::new("worktree-agent").expect("temp dir");
    let chat = Chat::open(cx, project.path(), Place::Worktree);
    chat.send(cx, &bin, &[], false);
    chat.until(cx, "the agent at work", |view, _| {
        view.chat_worktree().is_some() && view.session().thread().is_running()
    });
    let branch = chat.read(cx, |view, _| {
        view.chat_worktree().map(|worktree| worktree.branch.clone())
    });
    assert_eq!(branch.as_deref(), Some("glint/fix-the-caret"));
    // The menu of where the chat works names the branch now, its button the short name.
    let there = (
        vec!["✓ glint/fix-the-caret".to_owned()],
        "fix-the-caret".to_owned(),
    );
    assert_eq!(chat.places(cx), there);
    let worktree = project.path().join(".glint/worktrees/fix-the-caret");
    let says = format!("Works on its own branch in {}.", worktree.display());
    assert_eq!(chat.where_says(cx), [says]);
    let rows = |cx: &mut TestAppContext, platform| {
        let rows = chat.read(cx, |view, _| view.worktree_rows(platform));
        let rows = rows.expect("its rows").into_iter().map(|row| {
            let red = if row.destructive { " (red)" } else { "" };
            let why = row.dimmed.map(|why| format!(": {why}")).unwrap_or_default();
            format!("{}{red}{why}", row.label)
        });
        rows.collect::<Vec<_>>()
    };
    assert_eq!(
        rows(cx, Platform::Mac),
        [
            "Open in New Window",
            "Reveal in Finder",
            "Copy Path",
            "Remove Worktree… (red): Remove when Claude Code is done.",
        ]
    );
    assert_eq!(rows(cx, Platform::Windows)[1], "Reveal in File Explorer");
    chat.view.update(cx, |view, cx| view.stop(cx));
}

/// The agent works in the worktree. Its steps and links lead to the worktree's files and the
/// project's stay as they were; the bar counts what it changed, and Review opens that against the
/// branch it started from.
#[cfg(unix)]
#[gpui_kit::test]
fn a_worktree_chats_steps_bar_and_review_are_its_own(cx: &mut TestAppContext) {
    let project = repository();
    let bin = TempDir::new("worktree-agent").expect("temp dir");
    let worktree = project.path().join(".glint/worktrees/fix-the-caret");
    let file = worktree.join("src/lib.rs");
    let edits = format!(
        r#"{{"type":"assistant","message":{{"id":"m1","content":[{{"type":"tool_use","id":"t1","name":"Write","input":{{"file_path":"{}","content":"pub fn b() {{}}\n"}}}}]}}}}"#,
        file.display()
    );
    let edited = r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}"#;
    let steps = [
        Step::Say(edits),
        Step::Write {
            path: "src/lib.rs".into(),
            text: "pub fn b() {}".into(),
        },
        Step::Say(edited.into()),
    ];
    let chat = Chat::open(cx, project.path(), Place::Worktree);
    let bar = |cx: &mut TestAppContext| chat.read(cx, |view, _| view.changes_bar());
    assert_eq!(bar(cx), None);
    chat.send(cx, &bin, &steps, true);
    chat.until(cx, "the bar after the turn", |view, _| {
        !view.session().thread().is_running() && view.changes_bar().is_some()
    });
    assert_eq!(bar(cx).as_deref(), Some("1 file changed +1 −1"));
    let text = |path: &Path| std::fs::read_to_string(path).expect("a file");
    assert_eq!(text(&file), "pub fn b() {}\n");
    assert_eq!(text(&project.path().join("src/lib.rs")), "pub fn a() {}\n");

    let steps = chat.read(cx, |view, _| view.step_views());
    let title = &steps[0].title;
    assert!(
        title.contains("src/lib.rs") && !title.contains(".glint"),
        "{title}"
    );
    assert_eq!(steps[0].path.as_deref(), file.to_str());
    chat.events();
    chat.view
        .update(cx, |view, cx| view.open_link("src/lib.rs", cx));
    let opened = chat.events();
    assert!(
        matches!(&opened[..], [AgentEvent::OpenFile { path, .. }] if *path == file),
        "{opened:?}"
    );

    chat.click(cx, "agent-worktree-review");
    let asked = chat.events();
    let [AgentEvent::ReviewWorktree { worktree: reviewed }] = &asked[..] else {
        panic!("{asked:?}");
    };
    assert_eq!(reviewed.path, worktree);
    assert_eq!(reviewed.branch, "glint/fix-the-caret");
    assert_eq!(reviewed.base_label(), "main");
}
