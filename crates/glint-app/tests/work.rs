//! The Work tool, the task panel, the board and New Task in a project's window: what the window
//! opens and writes for a click, a drag or a key there, and what it follows on the disk. What they
//! draw is tested in glint-work-ui, and the queue, which most of these tests hold, in
//! `work_runner.rs`.
//!
//! The agents are stand-ins (`glint_agent::fake`), and a past chat is a conversation of Claude Code
//! in the test's own folder.
#![cfg(unix)]

extern crate gpui_kit as gpui;

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use glint_agent::fake::{self, Step};
use glint_agent::thread::EntryKind;
use glint_agent_ui::agent::AgentView;
use glint_agent_ui::agent::chats_list::Item;
use glint_app::workspace::{Workspace, WorkspaceOptions};
use glint_base::item::OpenMode;
use glint_base::persistence::{
    SerializedItem, SerializedPane, SerializedPanel, WorkspaceLayout, save_layout,
};
use glint_base::tools::ToolId;
use glint_tabs::items::tools::{AgentItem, ChangesItem};
use glint_tabs::items::work::{BoardItem, TaskItem, WorkItem};
use glint_tasks::activity::Kind;
use glint_tasks::{Links, Role, SectionKind, Stage, TaskFile};
use glint_work::host::work_asks::*;
use glint_work_ui::new_task::{NewTaskDialog, Step as Shown};
use glint_work_ui::{BoardFilter, BoardView, BoardViewMode, TaskPanel, WorkEvent, WorkList};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, AppContext as _, Bounds, ElementId, Entity, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, Pixels, TestAppContext, VisualTestContext, WindowOptions,
};
use serde_json::{Value, json};

use crate::app::past_chat;
use crate::common;

use super::work_runner::{
    ANSWER, Board, Fakes, RESULT, field, first_prompt, folder_settings, frame, git, json_task,
    options, project, replacement_task, rewrite, settings, setup, taken_task, task, window, work,
    worktree, world,
};

/// A plan that waits for the person's yes.
const READY: &str = "stage: plan\nready: true";

#[track_caller]
fn read(path: &Path) -> String {
    let text = std::fs::read_to_string(path);
    text.unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// Git leaves out the worktrees of `root`, and the tasks in `.glint`.
fn ignore(root: &Path) {
    std::fs::write(root.join(".gitignore"), ".glint/\n").expect(".gitignore");
    git(root, &["add", ".gitignore"]);
    git(root, &["commit", "-q", "-m", "Ignore"]);
}

fn key(session: &str) -> (String, String) {
    ("claude".to_owned(), session.to_owned())
}

/// The task this computer keeps the chat `session` under.
fn linked(root: &Path, session: &str) -> Option<u32> {
    Links::open(&world().join("data"), root).task_of("claude", session)
}

/// A window over the project at `root`. The queue is held: it would take a task into a worktree
/// under a test that looks at the task where it was.
fn opened<'a>(root: &Path, options: WorkspaceOptions, cx: &'a mut TestAppContext) -> Board<'a> {
    let root = root.to_path_buf();
    let (window, ws) =
        glint_ui::testing::open_window(cx, WindowOptions::default(), |window, cx| {
            let ws = cx.new(|cx| Workspace::new(Some(root), options, window, cx));
            ws.update(cx, |ws, _| ws.pause_runner());
            glint_app::app::track_workspace(&ws, window, cx);
            ws
        });
    let mut board = Board { window, ws, cx };
    board.draw();
    board
}

/// [`opened`] in an app of its own, with the Work tool and the task panel in front.
fn desk<'a>(root: &Path, cx: &'a mut TestAppContext) -> Board<'a> {
    setup(cx, "{}");
    let mut board = opened(root, options(), cx);
    board.shows_tools();
    board
}

/// [`desk`] with a window that follows its folder on the disk.
fn watching<'a>(root: &Path, cx: &'a mut TestAppContext) -> Board<'a> {
    setup(cx, "{}");
    let watch = true;
    let mut board = opened(root, WorkspaceOptions { watch, ..options() }, cx);
    board.shows_tools();
    board
}

impl Board<'_> {
    fn draw(&mut self) {
        frame(self.cx, self.window);
    }

    fn shows_tools(&mut self) {
        self.act(|ws, window, cx| {
            ws.focus_tool(ToolId::Work, window, cx);
            ws.focus_tool(ToolId::Task, window, cx);
        });
        self.until("the tasks read", |board| {
            board.read(|ws, _| ws.work_reads() > 0)
        });
        self.draw();
    }

    /// Reads the tasks again and waits for it.
    fn reads_again(&mut self) {
        let before = self.read(|ws, _| ws.work_reads());
        self.act(|ws, _, cx| ws.read_work(cx));
        self.until("the tasks read again", |board| {
            board.read(|ws, _| ws.work_reads() > before)
        });
        self.draw();
    }

    fn list(&mut self) -> Entity<WorkList> {
        self.read(|ws, cx| ws.items_of::<WorkItem>(cx)[0].read(cx).list().clone())
    }

    fn panel(&mut self) -> Entity<TaskPanel> {
        self.read(|ws, cx| ws.items_of::<TaskItem>(cx)[0].read(cx).panel().clone())
    }

    /// The boards of the window.
    fn boards(&mut self) -> Vec<Entity<BoardView>> {
        self.read(|ws, cx| {
            let items = ws.items_of::<BoardItem>(cx).into_iter();
            items.map(|item| item.read(cx).board().clone()).collect()
        })
    }

    /// The board, brought up by its command, with its cards.
    fn kanban(&mut self) -> Entity<BoardView> {
        self.run("glint.work.openBoard");
        let kanban = self.boards().remove(0);
        self.until("the cards", |board| {
            board.cx.update(|cx| !kanban.read(cx).cards().is_empty())
        });
        self.draw();
        kanban
    }

    /// The numbers of the cards of `stage` on the board.
    fn column(&mut self, stage: Stage) -> Vec<u32> {
        let kanban = self.boards().remove(0);
        let columns = self.cx.update(|cx| kanban.read(cx).columns());
        let column = columns.iter().find(|column| column.stage == stage);
        let cards = &column.expect("the column").cards;
        cards.iter().map(|card| card.number).collect()
    }

    /// The rows of the Work tool, without whose turn a task is.
    fn rows(&mut self) -> Vec<String> {
        let list = self.list();
        let rows = self.cx.update(|cx| list.read(cx).describe());
        let named = rows.into_iter().map(|row| match row.split_once(" [") {
            Some((task, _)) => task.to_owned(),
            None => row,
        });
        named
            .filter(|row| row != "board" && row != "calm")
            .collect()
    }

    /// The place in the Work tool of the row that begins with `start`.
    #[track_caller]
    fn row(&mut self, start: &str) -> usize {
        let list = self.list();
        let rows = self.cx.update(|cx| list.read(cx).describe());
        let row = rows.iter().position(|row| row.starts_with(start));
        row.unwrap_or_else(|| panic!("no row {start:?} in {rows:?}"))
    }

    #[track_caller]
    fn click_row(&mut self, start: &str) {
        let row = self.row(start);
        self.click_on(&format!("work-row-{row}"), 1);
    }

    /// Opens a task in the Work tool to its documents and chats.
    #[track_caller]
    fn unfold(&mut self, start: &str) {
        let row = self.row(start);
        self.click_button(("work-chevron", row));
    }

    fn click_button(&mut self, id: impl Into<ElementId>) {
        let click = |window: &mut gpui_kit::Window, cx: &mut App| window.click(id, cx);
        self.cx
            .update_window(self.window, |_, window, cx| click(window, cx))
            .expect("the window");
        self.draw();
    }

    /// Where the window drew `selector`.
    fn place(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        let mut cx = VisualTestContext::from_window(self.window, self.cx);
        cx.debug_bounds(selector.to_owned().leak())
    }

    /// Clicks the middle of `selector`, `times` in a row.
    #[track_caller]
    fn click_on(&mut self, selector: &str, times: usize) {
        let place = self.place(selector);
        let position = place.unwrap_or_else(|| panic!("no {selector}")).center();
        let (button, modifiers) = (MouseButton::Left, Modifiers::none());
        let mut cx = VisualTestContext::from_window(self.window, self.cx);
        for click_count in 1..=times {
            cx.simulate_event(MouseDownEvent {
                button,
                position,
                modifiers,
                click_count,
                first_mouse: false,
            });
            cx.simulate_event(MouseUpEvent {
                button,
                position,
                modifiers,
                click_count,
            });
        }
        self.draw();
    }

    /// Drags what is drawn as `from` onto `to`.
    #[track_caller]
    fn drags(&mut self, from: &str, to: &str) {
        let [from, to] = [from, to].map(|selector| {
            let place = self.place(selector);
            place.unwrap_or_else(|| panic!("no {selector}")).center()
        });
        self.cx
            .update_window(self.window, |_, window, cx| window.drag(from, to, cx))
            .expect("the window");
        self.draw();
    }

    fn presses(&mut self, key: &str) {
        self.cx
            .update_window(self.window, |_, window, cx| window.press(key, cx))
            .expect("the window");
        self.draw();
    }

    fn opens(&mut self, path: &Path) {
        self.act(|ws, window, cx| ws.open_path(path, OpenMode::Permanent, None, window, cx));
        self.draw();
    }

    /// The file of the tab in front.
    fn front_file(&mut self) -> Option<PathBuf> {
        self.read(|ws, cx| ws.active_item(cx)?.project_path(cx))
    }

    /// The task the panel shows.
    fn shown(&mut self) -> Option<u32> {
        let panel = self.panel();
        self.cx
            .update(|cx| panel.read(cx).task().map(|task| task.number()))
    }

    /// The chats that have a tab.
    fn chat_tabs(&mut self) -> Vec<Entity<AgentView>> {
        self.read(|ws, cx| {
            let items = ws.items_of::<AgentItem>(cx).into_iter();
            items.map(|item| item.read(cx).tool().clone()).collect()
        })
    }

    /// Links the chat `session` to `task`, as Link to Task… does.
    fn links(&mut self, session: &str, task: u32) {
        let chat = key(session);
        self.emit(WorkEvent::Link { chat, task });
        let root = self.root();
        self.until("the link", |_| linked(&root, session) == Some(task));
        self.draw();
    }

    fn root(&mut self) -> PathBuf {
        let root = self.read(|ws, cx| ws.host().read(cx).root().map(Path::to_path_buf));
        root.expect("the project")
    }

    /// A new chat, in front, in which the person said `text` and the agent answered "Done.".
    #[track_caller]
    fn talk(&mut self, session: &str, text: &str) -> Entity<AgentView> {
        let steps = [
            Step::Read,
            fake::initialized(),
            fake::session_started(session),
            Step::Read,
            Step::Say(ANSWER.into()),
            Step::Say(RESULT.into()),
            Step::Read,
        ];
        let root = self.root();
        let program = fake::write(&root.with_extension(session), &steps).expect("the stand-in");
        let program = program.display().to_string();
        self.act(|ws, window, cx| {
            window.activate_window();
            ws.new_chat_in(Some(root), window, cx);
        });
        let chat = self.chat_tabs().pop().expect("the chat");
        self.act(|_, window, cx| {
            chat.update(cx, |chat, cx| {
                chat.set_program(&program, window, cx);
                chat.send(text, cx);
            });
        });
        self.until("the answer", |board| {
            board.cx.update(|cx| {
                let chat = chat.read(cx);
                chat.known_session() == Some(session) && !chat.session().thread().is_running()
            })
        });
        self.draw();
        chat
    }

    /// A stand-in for the agent that fills New Task's form, which answers `answer`. Returns the
    /// file that gets what it was asked.
    fn assembles(&mut self, answer: &Value) -> PathBuf {
        let folder = self.root().with_extension("assemble");
        std::fs::create_dir_all(&folder).expect("the stand-in's folder");
        let [asked, said] = ["asked.txt", "said.json"].map(|name| folder.join(name));
        std::fs::write(&said, answer.to_string()).expect("the answer");
        let command = format!("cat > '{}'; cat '{}'", asked.display(), said.display());
        self.act(|ws, _, _| ws.set_assemble_command(Some(command)));
        asked
    }

    fn dialog(&mut self) -> Option<Entity<NewTaskDialog>> {
        self.read(|ws, _| ws.new_task_dialog().cloned())
    }

    /// New Task, once the agent filled its form.
    #[track_caller]
    fn form(&mut self) -> Entity<NewTaskDialog> {
        let dialog = self.dialog().expect("New Task");
        self.until("the form", |board| {
            board.cx.update(|cx| dialog.read(cx).step()) == Shown::Form
        });
        self.draw();
        dialog
    }

    /// The buttons that the notification called `title` has in the bell's list.
    fn in_the_bells_list(&mut self, title: &str) -> Vec<String> {
        let mut cx = VisualTestContext::from_window(self.window, self.cx);
        common::open_bell(&self.ws, &mut cx);
        common::row_buttons(title, &self.ws, &mut cx)
    }

    /// The commands that the notifications offer.
    fn offered(&mut self) -> Vec<String> {
        self.read(|ws, _| {
            let entries = ws.notifications().entries().iter();
            let buttons = entries
                .flat_map(|entry| [&entry.notification.action, &entry.notification.secondary]);
            let buttons = buttons.flatten();
            buttons.map(|button| button.command.to_string()).collect()
        })
    }
}

/// A click on a task shows it in the panel and opens nothing. A document under it opens in the
/// editor, and a chat under it as a tab that goes on with its session.
#[gpui_kit::test]
fn clicks_open_what_they_name(cx: &mut TestAppContext) {
    let root = project("clicks");
    let one = task(&root, "001-one", READY, "One");
    std::fs::write(one.join("research.md"), "# Research\n").expect("research.md");
    task(&root, "002-two", READY, "Two");
    past_chat("builds", "Builds two", &root);
    let mut board = desk(&root, cx);
    board.links("builds", 2);
    board.unfold("task 001");
    board.unfold("task 002");
    let rows = [
        "task 002 Two",
        "chat Builds two",
        "task 001 One",
        "doc research.md",
    ];
    board.until("the chat under its task", |board| board.rows() == rows);

    for (row, shown) in [("task 001", 1), ("task 002", 2)] {
        board.click_row(row);
        assert_eq!(board.shown(), Some(shown));
        assert_eq!((board.front_file(), board.chats()), (None, 0), "{row}");
    }
    board.click_row("doc research.md");
    assert_eq!(board.front_file(), Some(one.join("research.md")));
    board.click_row("chat Builds two");
    let [chat] = &board.chat_tabs()[..] else {
        panic!("{} chats", board.chats());
    };
    board.until("the chat resumed", |board| {
        board
            .cx
            .update(|cx| chat.read(cx).known_session() == Some("builds"))
    });
}

/// With a chat of another project in front Work lists the window's own tasks.
#[gpui_kit::test]
fn work_stays_on_the_own_folder(cx: &mut TestAppContext) {
    let own = project("own");
    task(&own, "001-own", READY, "Own");
    let guest = project("guest");
    task(&guest, "001-guest", READY, "Guest");
    let mut board = desk(&own, cx);
    board.act(|ws, window, cx| {
        window.activate_window();
        ws.new_chat_in(Some(guest.clone()), window, cx);
    });
    let chat = board.chat_tabs().remove(0);
    let folder = board
        .cx
        .update(|cx| chat.read(cx).root().map(Path::to_path_buf));
    assert_eq!(folder, Some(guest));
    board.reads_again();
    assert_eq!(board.rows(), ["task 001 Own"]);
}

/// A new task in the main checkout, one changed in a worktree and a commit on its branch are seen
/// without asking.
#[gpui_kit::test]
fn the_list_follows_the_disk(cx: &mut TestAppContext) {
    let root = project("disk");
    ignore(&root);
    let file = taken_task(&root, "002-two", "stage: in-progress");
    let mut board = watching(&root, cx);
    let changes = |board: &mut Board| {
        let entry = board.read(|ws, _| ws.work_snapshot().task(2).cloned());
        let branch = entry.and_then(|entry| entry.branch);
        branch.map(|branch| branch.totals())
    };
    assert_eq!(board.rows(), ["task 002 X"]);
    assert_eq!(changes(&mut board), Some((6, 0)));

    task(&root, "003-three", READY, "Three");
    board.until("the new task", |board| {
        board.rows() == ["task 003 Three", "task 002 X"]
    });
    rewrite(&file, "# X", "# Two");
    board.until("the other title", |board| {
        board.rows() == ["task 003 Three", "task 002 Two"]
    });
    let tree = worktree(&root, "002-two");
    std::fs::write(tree.join("work.txt"), "a\nb\n").expect("work.txt");
    git(&tree, &["add", "-A"]);
    git(&tree, &["commit", "-q", "-m", "More"]);
    board.until("the commit", |board| changes(board) == Some((8, 0)));
}

/// The panel and the list show the task of the tab in front, known by its file, its worktree or its
/// chat. A tab of no task leaves the task that is shown (the owner, 2026-12-16), also one that was
/// picked in the list, and the commands act on that one.
#[gpui_kit::test]
fn the_panel_follows_the_tab(cx: &mut TestAppContext) {
    let root = project("tabs");
    ignore(&root);
    let one = task(&root, "001-one", READY, "One").join("task.md");
    taken_task(&root, "002-two", "stage: in-progress");
    task(&root, "003-three", READY, "Three");
    let code = worktree(&root, "002-two").join("002-two.txt");
    let readme = root.join("README.md");
    let mut board = desk(&root, cx);

    board.opens(&readme);
    assert_eq!(board.shown(), None);
    assert!(board.place("task-not-a-task").is_some());
    for (file, shown) in [(&one, 1), (&readme, 1), (&code, 2), (&readme, 2)] {
        board.opens(file);
        assert_eq!(board.shown(), Some(shown), "{}", file.display());
    }
    assert!(board.place("task-not-a-task").is_none());

    let _chat = board.talk("three", "Work on three");
    assert_eq!(board.shown(), Some(2));
    board.links("three", 3);
    assert_eq!(board.shown(), Some(3));
    let list = board.list();
    assert_eq!(board.cx.update(|cx| list.read(cx).current()), Some(3));

    board.click_row("task 001");
    board.opens(&readme);
    assert_eq!(board.shown(), Some(1));
    board.run("glint.work.approvePlan");
    board.until("the plan approved", |_| {
        field(&one, "stage").as_deref() == Some("in-progress")
    });
}

/// What the panel changes goes into the task where its branch is checked out, not into the main
/// checkout's copy.
#[gpui_kit::test]
fn edits_go_to_the_live_copy(cx: &mut TestAppContext) {
    use SectionKind::{Decisions, OpenQuestions, PainPoints};
    let root = project("live-copy");
    ignore(&root);
    let main = task(&root, "001-one", "stage: plan", "One").join("task.md");
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "The task"]);
    let live = taken_task(&root, "001-one", "stage: in-progress");
    let before = read(&main);
    let mut board = desk(&root, cx);
    let add = |kind, text: &str| WorkEvent::Add(1, kind, text.to_owned());
    for (edit, line) in [
        (WorkEvent::SetAutostart(1, false), "autostart: false"),
        (WorkEvent::Move(1, Stage::Review), "stage: review"),
        (add(Decisions, "Keep it small."), "- Keep it small."),
        (
            add(PainPoints, "The index was slow."),
            ": The index was slow.",
        ),
        (add(OpenQuestions, "Which keys?"), "- Which keys?"),
    ] {
        board.emit(edit);
        // Written and read back at once: nothing else reads the tasks before this look.
        board.cx.run_until_parked();
        let written = read(&live);
        assert!(written.contains(line), "{line}: {written}");
        assert!(written.contains("# X"), "{line}: {written}");
        let shown = board.read(|ws, _| ws.work_snapshot().task(1).map(|it| it.task.file.clone()));
        assert_eq!(shown, Some(TaskFile::parse(&written)), "{line}");
    }
    assert_eq!(read(&main), before);
}

/// A task on a branch that no worktree has checked out can only be read. The panel says why, a
/// change says that it could not be made, and its card is moved neither by the mouse nor by the
/// keys.
#[gpui_kit::test]
fn a_branch_only_task_is_read_only(cx: &mut TestAppContext) {
    let root = project("branch-only");
    taken_task(&root, "001-one", "stage: in-progress");
    let tree = worktree(&root, "001-one").display().to_string();
    git(&root, &["worktree", "remove", &tree]);
    let tip = git(&root, &["rev-parse", "glint/001-one"]);
    let mut board = desk(&root, cx);
    board.click_row("task 001");
    let panel = board.panel();
    let overview = board.cx.update(|cx| panel.read(cx).overview());
    let why = overview.expect("the task").read_only.expect("a reason");
    assert!(why.contains("no worktree"), "{why}");
    board.emit(WorkEvent::SetAutostart(1, false));
    board.until("that it was not written", |board| {
        let said = board.said();
        let failed = |(title, why): &(String, String)| {
            title == "Could not change task 001" && why.contains("no worktree")
        };
        said.iter().any(failed)
    });

    let kanban = board.kanban();
    board.drags("work-card-1", "work-column-review");
    assert_eq!(board.column(Stage::InProgress), [1]);
    board
        .cx
        .update(|cx| kanban.update(cx, |kanban, cx| kanban.select(1, cx)));
    board.run("glint.work.moveToNextStage");
    assert_eq!(board.said()[0].0, why);
    assert_eq!(board.column(Stage::InProgress), [1]);
    assert_eq!(git(&root, &["rev-parse", "glint/001-one"]), tip);
}

/// The islands' tools at one side: their ids and the place of the one in front.
fn side(tools: &[&str], active: usize) -> SerializedPanel {
    let tab = |tool: &&str| SerializedItem::Tool {
        tool: (*tool).to_owned(),
        state: None,
    };
    let tabs = tools.iter().map(tab).collect();
    SerializedPanel {
        open: true,
        size: 300.,
        pane: SerializedPane { tabs, active },
    }
}

fn tools(side: &SerializedPanel) -> Vec<String> {
    let tabs = side.pane.tabs.iter();
    tabs.filter_map(|tab| match tab {
        SerializedItem::Tool { tool, .. } => Some(tool.clone()),
        _ => None,
    })
    .collect()
}

/// Make Task from Chat fills New Task from the chat in front, also in a window without the Work
/// tools. Create writes the task and links the chat, which makes no second one after that.
#[gpui_kit::test]
fn a_chat_becomes_a_task(cx: &mut TestAppContext) {
    let root = project("from-chat");
    let closed = WorkspaceLayout {
        version: 1,
        left: side(&["files"], 0),
        offered: ["work", "task"].map(str::to_owned).into(),
        ..WorkspaceLayout::default()
    };
    setup(cx, "{}");
    save_layout(&root, &closed).expect("the layout");
    let persist = true;
    let mut board = opened(
        &root,
        WorkspaceOptions {
            persist,
            ..options()
        },
        cx,
    );
    assert!(board.read(|ws, cx| ws.items_of::<WorkItem>(cx).is_empty()));
    let _chat = board.talk("makes", "Speed up the index\nIt reads every file twice.");
    let asked = board.assembles(&json!({
        "title": "Speed up the index",
        "description": "It reads every file twice.",
        "context": [],
        "stage": "inbox",
    }));

    board.run("glint.work.makeTaskFromChat");
    let form = board.form();
    let question = read(&asked);
    // Esc while the agent fills the form goes back to this text.
    let text = board.cx.update(|cx| form.read(cx).problem(cx));
    for part in ["It reads every file twice.", "Done."] {
        assert!(question.contains(part), "{part:?} in {question}");
        assert!(text.contains(part), "{part:?} in {text}");
    }
    let tasks = root.join(".glint/tasks");
    assert!(!tasks.exists(), "written before Create");
    assert_eq!(linked(&root, "makes"), None);

    board
        .cx
        .update(|cx| form.update(cx, |form, cx| form.create(cx)));
    board.until("the chat's task", |_| linked(&root, "makes") == Some(1));
    let made = glint_tasks::json::task(&tasks.join("001-speed-up-the-index"));
    assert_eq!(made.title.as_deref(), Some("Speed up the index"));
    assert_eq!(made.fields.stage, Stage::Inbox);
    assert!(made.description.contains("It reads every file twice."));
    assert!(tasks.join("README.md").is_file(), "with the first task");

    board.run("glint.work.makeTaskFromChat");
    assert!(board.dialog().is_none(), "the chat has a task");
    board.shows_tools();
    assert_eq!(board.shown(), Some(1));
}

/// A chat of no task is in a group of its own until it is linked, and again when it is unlinked. A
/// task that was given another number keeps its chats: its branch tells that it is the same. The
/// links are the computer's, not the task's. `glint.work.looseChats` hides the group at once.
#[gpui_kit::test]
fn linking_moves_the_chat(cx: &mut TestAppContext) {
    let root = project("linking");
    let front = format!("{READY}\nbranch: glint/001-one");
    let one = task(&root, "001-one", &front, "One");
    let before = read(&one.join("task.md"));
    past_chat("asks", "A question", &root);
    let mut board = desk(&root, cx);
    let group = "group Chats without a task 1";
    board.until("the chat", |board| board.rows() == ["task 001 One", group]);
    board.click_on("section-label-Chats without a task", 1);
    assert_eq!(board.rows(), ["task 001 One", group, "chat A question"]);

    board.links("asks", 1);
    assert_eq!(board.rows(), ["task 001 One"]);
    board.unfold("task 001");
    assert_eq!(board.rows(), ["task 001 One", "chat A question"]);
    let other = root.join("tasks/087-one");
    std::fs::rename(&one, &other).expect("another number");
    board.reads_again();
    board.unfold("task 087");
    assert_eq!(board.rows(), ["task 087 One", "chat A question"]);
    assert_eq!(read(&other.join("task.md")), before);

    board.emit(WorkEvent::Unlink(key("asks")));
    let loose = ["task 087 One", group, "chat A question"];
    board.until("the chat of no task", |board| board.rows() == loose);
    board.set_settings(r#"{ "glint.work.looseChats": false }"#);
    board.draw();
    assert_eq!(board.rows(), ["task 087 One"]);
}

/// A chat of a task that ran in the task's worktree stays under the task when its tab is closed:
/// Claude Code wrote it down there after the window had read the past chats (the planner's chat of
/// a task was lost so). In `task.json` it stays until it is unlinked.
#[gpui_kit::test]
fn a_closed_chat_stays_under_its_task(cx: &mut TestAppContext) {
    let root = project("closed-chat");
    let front = |name: &str| format!("{READY}\nbranch: glint/{name}");
    task(&root, "001-text", &front("001-text"), "X");
    let kept = json_task(&root, "002-json", 2, &front("002-json"));
    let trees = ["001-text", "002-json"].map(|name| work(&root, name));
    let mut board = desk(&root, cx);
    for (number, tree) in (1..).zip(&trees) {
        let session = format!("plans-{number}");
        let title = format!("Plan {number}");
        let chat = board.talk(&session, &title);
        board.links(&session, number);
        board.unfold(&format!("task 00{number}"));
        let row = format!("chat {title}");
        board.until(&row, |board| board.rows().contains(&row));
        past_chat(&session, &title, tree);
        let tab = board.read(|ws, cx| ws.items_of::<AgentItem>(cx)[0].entity_id());
        drop(chat);
        board.act(|ws, window, cx| ws.close_item(tab, window, cx));
        board.draw();
        board.until("the chat among the past ones", |board| {
            let chats = board.read(|ws, cx| ws.work_chats(cx));
            chats.iter().any(|chat| match &chat.item {
                Item::Past(past) => past.id == session && past.path.is_file(),
                _ => false,
            })
        });
    }
    let rows = ["task 002 X", "chat Plan 2", "task 001 X", "chat Plan 1"];
    assert_eq!(board.rows(), rows);

    let chats = || glint_tasks::json::read(&kept).expect("task.json")["chats"].clone();
    assert_eq!(chats()[0]["session"], "plans-2");
    board.emit(WorkEvent::Unlink(key("plans-2")));
    board.until("the chat gone from the task", |_| chats() == json!([]));
}

/// A window gets each tool that Glint gained once. In a new window Files and Task are in front. In
/// a saved one the tools come after its tabs, behind the one in front, and what the person does
/// with them then is kept.
#[gpui_kit::test]
fn a_layout_gets_each_tool_once(cx: &mut TestAppContext) {
    let root = project("layouts");
    setup(cx, "{}");
    // The layout of a window that opens on the saved one.
    let mut reopened = |saved: Option<&WorkspaceLayout>| {
        if let Some(saved) = saved {
            save_layout(&root, saved).expect("the layout");
        }
        let persist = true;
        let mut board = opened(
            &root,
            WorkspaceOptions {
                persist,
                ..options()
            },
            cx,
        );
        let layout = board.read(|ws, cx| ws.serialize_layout(cx));
        board.act(|_, window, _| window.remove_window());
        layout
    };
    let of = |layout: &WorkspaceLayout| {
        [&layout.left, &layout.right].map(|side| (tools(side), side.pane.active))
    };
    let tabs = |tools: &[&str], active: usize| {
        let tools = tools.iter().map(|tool| (*tool).to_owned());
        (tools.collect::<Vec<_>>(), active)
    };

    let new = reopened(None);
    let left = ["files", "git", "work", "chats"];
    let right = ["task", "structure"];
    assert_eq!(of(&new), [tabs(&left, 0), tabs(&right, 0)]);

    let old = WorkspaceLayout {
        version: 1,
        left: side(&["files", "git"], 1),
        right: side(&["structure"], 0),
        ..WorkspaceLayout::default()
    };
    let mut layout = reopened(Some(&old));
    let right = ["structure", "task"];
    assert_eq!(of(&layout), [tabs(&left, 1), tabs(&right, 0)]);

    layout.left = side(&["files", "git", "task"], 1);
    layout.right = side(&["structure"], 0);
    let kept = reopened(Some(&layout));
    assert_eq!(of(&kept), of(&layout));

    let right = ["structure", "work"];
    let had = WorkspaceLayout {
        right: side(&right, 0),
        ..old
    };
    let layout = reopened(Some(&had));
    let left = ["files", "git", "chats"];
    let right = ["structure", "work", "task"];
    assert_eq!(of(&layout), [tabs(&left, 1), tabs(&right, 0)]);
}

/// The panel's Research tab shows the task's `research.md`.
#[gpui_kit::test]
fn the_research_tab_shows_the_file(cx: &mut TestAppContext) {
    let root = project("research");
    let one = task(&root, "001-one", READY, "One");
    let text = "```\nFound it.\n```\n";
    std::fs::write(one.join("research.md"), text).expect("research.md");
    let mut board = desk(&root, cx);
    board.click_row("task 001");
    board
        .cx
        .update_window(board.window, |_, window, cx| {
            window.within("task-tabs").click(("segment", 1_usize), cx);
        })
        .expect("the window");
    board.draw();
    // The preview is drawn with the file's text: its code block can be copied.
    board.click_button("markdown-preview-copy-code");
    let copied = board.cx.read_from_clipboard();
    let copied = copied.and_then(|copied| copied.text());
    assert_eq!(copied.as_deref().map(str::trim), Some("Found it."));
}

/// A file in the panel's Changes tab opens the Changes of the task's worktree at that file.
#[gpui_kit::test]
fn a_changed_file_opens_its_diff(cx: &mut TestAppContext) {
    let root = project("changes");
    ignore(&root);
    taken_task(&root, "001-one", "stage: in-progress");
    let mut board = desk(&root, cx);
    // The second of the branch's files: the first would be shown without asking.
    let path = PathBuf::from("tasks/001-one/task.md");
    let open = WorkEvent::OpenDiff {
        task: 1,
        path: path.clone(),
    };
    board.emit(open);
    board.until("the diff of the task's file", |board| {
        board.read(|ws, cx| {
            let changes = ws.items_of::<ChangesItem>(cx).into_iter();
            let mut changes = changes.map(|item| item.read(cx));
            changes.any(|item| {
                let file = item.tool().read(cx).selected_file();
                item.worktree().is_some() && file.is_some_and(|file| file.path == path)
            })
        })
    });
}

/// The Work tool's button and the command bring up the one board of the window. Its filter, and
/// whether it is a list, come back when it is opened again and after a restart, until the filter is
/// cleared.
#[gpui_kit::test]
fn the_board_is_one_tab_and_comes_back(cx: &mut TestAppContext) {
    let root = project("one-board");
    let alpha = task(&root, "001-alpha", READY, "Alpha").join("task.md");
    task(&root, "002-beta", READY, "Beta");
    let mut board = desk(&root, cx);
    for button in [true, false, true] {
        board.opens(&alpha);
        if button {
            board.click_button("work-open-board");
        } else {
            board.run("glint.work.openBoard");
        }
        let front = board.read(|ws, cx| ws.active_item(cx).expect("a tab").to_any_entity());
        assert!(front.downcast::<BoardItem>().is_ok(), "button: {button}");
        assert_eq!(board.boards().len(), 1);
    }

    let kept = |board: &mut Board| {
        let kanban = board.boards().remove(0);
        let of = |kanban: &BoardView| (kanban.mode(), kanban.filter().text.clone());
        board.cx.update(|cx| of(kanban.read(cx)))
    };
    // Each change is kept by itself.
    for mode in [BoardViewMode::Board, BoardViewMode::List] {
        let kanban = board.kanban();
        board.act(|_, window, cx| {
            kanban.update(cx, |kanban, cx| {
                if mode == BoardViewMode::List {
                    kanban.set_mode(mode, cx);
                } else {
                    let text = "beta".into();
                    let beta = BoardFilter {
                        text,
                        ..BoardFilter::default()
                    };
                    kanban.set_filter(beta, window, cx);
                }
            });
        });
        drop(kanban);
        let tab = board.read(|ws, cx| ws.items_of::<BoardItem>(cx)[0].entity_id());
        board.act(|ws, window, cx| ws.close_item(tab, window, cx));
        assert_eq!(board.boards().len(), 0);
        board.kanban();
        assert_eq!(kept(&mut board), (mode, "beta".into()));
    }

    let layout = board.read(|ws, cx| ws.serialize_layout(cx));
    save_layout(&root, &layout).expect("the layout");
    let persist = true;
    let mut again = opened(
        &root,
        WorkspaceOptions {
            persist,
            ..options()
        },
        board.cx,
    );
    assert_eq!(again.boards().len(), 1);
    assert_eq!(kept(&mut again), (BoardViewMode::List, "beta".into()));
    again.kanban();
    assert_eq!(again.column(Stage::Plan), [2]);
    again.click_button("work-board-clear-filter");
    assert_eq!(again.column(Stage::Plan), [1, 2]);
    let layout = again.read(|ws, cx| ws.serialize_layout(cx));
    assert_eq!(layout.board.expect("the board").filter, "");
}

/// A card let go over another goes before it, and one let go in a column to its end. A new stage
/// goes into the card's own task, and a new place is kept by the computer, or in the `task.json` of
/// that card alone.
#[gpui_kit::test]
fn a_drop_writes_the_stage_and_the_place(cx: &mut TestAppContext) {
    // No card has the number after 3, the card that goes from column to column.
    let numbers = [1, 2, 3, 5];
    let stages = ["plan", "plan", "inbox", "review"];
    for (kind, file, place_written) in [("text", "task.md", None), ("json", "task.json", Some(2))] {
        let root = project(&format!("drop-{kind}"));
        for (number, stage) in numbers.into_iter().zip(stages) {
            let (name, front) = (format!("00{number}-x"), format!("stage: {stage}"));
            if kind == "json" {
                json_task(&root, &name, number, &front);
            } else {
                task(&root, &name, &front, "X");
            }
        }
        let texts = || numbers.map(|n| read(&root.join(format!("tasks/00{n}-x/{file}"))));
        let mut board = desk(&root, cx);
        board.kanban();
        for (card, to, column, order, written) in [
            (2, "work-card-1", Stage::Plan, vec![2, 1], place_written),
            (3, "work-card-1", Stage::Plan, vec![2, 3, 1], Some(3)),
            (3, "work-column-review", Stage::Review, vec![5, 3], Some(3)),
        ] {
            let before = texts();
            board.drags(&format!("work-card-{card}"), to);
            let moved = format!("{kind}: {card} to {to}");
            board.until(&moved, |board| board.column(column) == order);
            // The first of these reads can have begun before the card was written down.
            board.reads_again();
            board.reads_again();
            assert_eq!(board.column(column), order, "{moved}");
            let after = texts();
            let changed = numbers.into_iter().zip(before.iter().zip(&after));
            let changed = changed.filter(|(_, (old, new))| old != new);
            let changed: Vec<u32> = changed.map(|(number, _)| number).collect();
            assert_eq!(changed, Vec::from_iter(written), "{moved}");
        }
        assert_eq!(board.stage(3), Some(Stage::Review), "{kind}");
        if kind == "text" {
            let links = Links::open(&world().join("data"), &root);
            assert_eq!(links.places(), [2, 1, 5, 3]);
        }
    }
}

/// The board's keys. The arrows go from card to card, with ⌥ they move the card and write its
/// stage, and Enter gives the panel of the card the keyboard and opens no file.
#[gpui_kit::test]
fn the_board_works_from_the_keyboard(cx: &mut TestAppContext) {
    let root = project("board-keys");
    task(&root, "001-one", "stage: inbox", "One");
    task(&root, "002-two", "stage: plan", "Two");
    let three = task(&root, "003-three", "stage: plan", "Three").join("task.md");
    let mut board = desk(&root, cx);
    let kanban = board.kanban();
    for (key, selected, plan, stage) in [
        ("down", 1, vec![2, 3], "plan"),
        ("right", 2, vec![2, 3], "plan"),
        ("down", 3, vec![2, 3], "plan"),
        ("alt-up", 3, vec![3, 2], "plan"),
        ("alt-down", 3, vec![2, 3], "plan"),
        ("alt-right", 3, vec![2], "in-progress"),
        ("alt-left", 3, vec![2, 3], "plan"),
        ("left", 1, vec![2, 3], "plan"),
    ] {
        board.presses(key);
        let of = |kanban: &BoardView| kanban.selected();
        assert_eq!(
            board.cx.update(|cx| of(kanban.read(cx))),
            Some(selected),
            "{key}"
        );
        assert_eq!(board.shown(), Some(selected), "{key}: the panel follows");
        assert_eq!(board.column(Stage::Plan), plan, "{key}");
        board.until(key, |_| field(&three, "stage").as_deref() == Some(stage));
    }
    board.presses("enter");
    assert_eq!(board.shown(), Some(1));
    assert!(board.panel_has_the_keyboard());
    assert_eq!(board.front_file(), None);
}

/// A click on a card shows its task in the panel and leaves the keyboard on the board, and a double
/// click gives it to the panel. The chat the task was made from stays closed.
#[gpui_kit::test]
fn a_click_shows_the_panel(cx: &mut TestAppContext) {
    let root = project("click-card");
    task(&root, "001-one", READY, "One");
    task(&root, "002-two", "stage: inbox", "Two");
    past_chat("makes", "Made two", &root);
    let mut board = desk(&root, cx);
    board.links("makes", 2);
    let kanban = board.kanban();
    for (card, clicks) in [(2, 1), (1, 2)] {
        board.click_on(&format!("work-card-{card}"), clicks);
        assert_eq!(board.shown(), Some(card));
        assert_eq!(board.read(|ws, cx| ws.task_in_front(cx)), Some(card));
        assert_eq!(board.panel_has_the_keyboard(), clicks == 2);
        let on_the_board = board.has_the_keyboard(&kanban);
        assert_eq!(on_the_board, clicks == 1);
    }
    assert_eq!(board.chats(), 0);
}

impl Board<'_> {
    fn has_the_keyboard<T: gpui_kit::Focusable>(&mut self, view: &Entity<T>) -> bool {
        let has = |window: &gpui_kit::Window, cx: &App| {
            view.read(cx).focus_handle(cx).contains_focused(window, cx)
        };
        self.cx
            .update_window(self.window, |_, window, cx| has(window, cx))
            .expect("the window")
    }

    fn panel_has_the_keyboard(&mut self) -> bool {
        let panel = self.panel();
        self.has_the_keyboard(&panel)
    }

    /// The agent stage and the path that New Task shows.
    fn new_task(&mut self) -> (Entity<NewTaskDialog>, Stage) {
        let dialog = self.dialog().expect("New Task");
        let stage = self.cx.update(|cx| dialog.read(cx).stage());
        (dialog, stage)
    }
}

/// New Task opens on Inbox, with Autostart as `glint.work.autostart` says. Create writes the task,
/// the README with the first one, and selects its card, or keeps the dialog with the error. The
/// next New Task opens on the stage picked last, and a column's "+" on that column.
#[gpui_kit::test]
fn create_makes_the_task(cx: &mut TestAppContext) {
    let root = project("create");
    let tasks = root.join(".glint/tasks");
    std::fs::create_dir_all(root.join(".glint")).expect(".glint");
    std::fs::write(&tasks, "").expect("a file in the way");
    let mut board = desk(&root, cx);
    board.set_settings(r#"{ "glint.work.autostart": false }"#);
    board.run("glint.work.openBoard");
    let kanban = board.boards().remove(0);

    board.run("glint.work.newTask");
    let (dialog, stage) = board.new_task();
    assert_eq!(stage, Stage::Inbox);
    assert!(!board.cx.update(|cx| dialog.read(cx).autostart()));
    board.act(|_, window, cx| {
        dialog.update(cx, |dialog, cx| {
            dialog.set_text("Show the board", "Five columns.", window, cx);
            dialog.set_stage(Stage::Plan, cx);
        });
    });
    let platform = board.cx.update(|cx| glint_theme::platform(cx));
    let create = glint_work_ui::new_task::create_key(platform);
    board.presses(create);
    board.until("the error", |board| {
        board.cx.update(|cx| dialog.read(cx).error().is_some())
    });
    assert!(board.dialog().is_some());

    std::fs::remove_file(&tasks).expect("the way free");
    board.presses(create);
    board.until("the card", |board| {
        board.cx.update(|cx| kanban.read(cx).selected()) == Some(1)
    });
    assert!(board.dialog().is_none());
    assert_eq!(board.column(Stage::Plan), [1]);
    let made = glint_tasks::json::task(&tasks.join("001-show-the-board"));
    assert_eq!(made.title.as_deref(), Some("Show the board"));
    assert_eq!((made.fields.stage, made.fields.agent), (Stage::Plan, None));
    assert!(made.description.contains("Five columns."));
    assert!(tasks.join("README.md").is_file());
    let layout = board.read(|ws, cx| ws.serialize_layout(cx));
    let stage = layout.board.and_then(|board| board.new_task_stage);
    assert_eq!(stage.as_deref(), Some("plan"));

    // The columns are Inbox, Plan and In Progress.
    board.click_button(("work-column-plus", 2_usize));
    let (dialog, stage) = board.new_task();
    assert_eq!(stage, Stage::InProgress);
    board.until("the next number", |board| {
        let path = board.cx.update(|cx| dialog.read(cx).path(cx));
        path.starts_with(".glint/tasks/002-")
    });
    board.presses("escape");
    assert!(board.dialog().is_none());
    board.run("glint.work.newTask");
    assert_eq!(board.new_task().1, Stage::Plan);
}

/// The folder of the tasks was changed, and the window still shows the old ones (the lesson of
/// 2026-12-01): what is done to the old task 070 is not done to the new folder's 070, neither a
/// move, nor an approval on the board, nor the words for its planner.
#[gpui_kit::test]
fn a_card_of_the_old_folder_acts_on_nothing_in_the_new_one(cx: &mut TestAppContext) {
    let root = project("old-folder");
    task(&root, "070-old", READY, "Old");
    let fakes = Fakes::new(&root);
    fakes.chat("070-new", 1, false, None);
    let mut board = Board::open(&root, &settings(&fakes, ""), cx);
    let kanban = board.kanban();
    // The app's settings are those of the folder that opened last: the change is seen at the next
    // action here.
    window(board.cx, &project("other-folder"));
    replacement_task(&root, "stage: plan");
    folder_settings(
        &root,
        r#"{"glint.work.folder": "backlog", "glint.work.planPrompt": "Plan {number}."}"#,
    );
    board.emit(WorkEvent::Move(70, Stage::Review));
    board.cx.update(|cx| {
        kanban.update(cx, |kanban, cx| {
            kanban.select(70, cx);
            kanban.move_selected_stage(false, cx);
        });
        let words = "For the old plan";
        board
            .ws
            .update(cx, |ws, cx| ws.back_to_research(70, words, cx));
    });
    let prompt = first_prompt(board.cx, &fakes, "070-new", 1);
    assert_eq!(prompt, "Plan 070.");
    assert_eq!(board.stage(70), Some(Stage::Plan));
    assert_eq!(board.column(Stage::Plan), [70]);
}

/// New Task opens at the text, with the keyboard there. The text goes once to the planner's agent
/// with the question that fills the form, and the task is written at Create, with the links the
/// agent found.
#[gpui_kit::test]
fn new_task_from_text(cx: &mut TestAppContext) {
    let root = project("from-text");
    let mut board = desk(&root, cx);
    let asked = board.assembles(&json!({
        "title": "Card opens its chat",
        "description": "A click should show the task.",
        "context": ["https://youtrack.example/issue/ADM-12"],
        "stage": "plan",
    }));
    board.run("glint.work.newTask");
    board.draw();
    board
        .cx
        .simulate_input(board.window, "The card opens the chat");
    board.click_button("new-task-send");
    let form = board.form();
    let question = read(&asked);
    let prompt = glint_work_ui::assemble::PROMPT;
    assert!(question.starts_with(prompt), "{question}");
    assert!(question.contains("The card opens the chat"), "{question}");
    let tasks = root.join(".glint/tasks");
    assert!(!tasks.exists(), "written before Create");

    board
        .cx
        .update(|cx| form.update(cx, |form, cx| form.create(cx)));
    board.until("the task", |board| board.stage(1) == Some(Stage::Plan));
    let made = glint_tasks::json::task(&tasks.join("001-card-opens-its-chat"));
    let text = "A click should show the task.\n\nContext:\n- https://youtrack.example/issue/ADM-12";
    assert_eq!(made.description.trim(), text);
}

/// The row of a role opens that role's chat, and its picker writes the role's agent into the task.
/// "Project's choice" for the planner of a task whose `agent:` names both leaves that agent to the
/// builder.
#[gpui_kit::test]
fn a_role_row_opens_its_chat(cx: &mut TestAppContext) {
    let root = project("roles");
    let one = task(&root, "001-one", READY, "One").join("task.md");
    let two = task(&root, "002-two", "stage: plan\nagent: claude", "Two").join("task.md");
    past_chat("plans", "Plans one", &root);
    let mut board = desk(&root, cx);
    board.links("plans", 1);
    board.click_row("task 001");
    let panel = board.panel();
    let chats = board.cx.update(|cx| panel.read(cx).roles());
    let chats: Vec<bool> = chats.iter().map(|role| role.chat.is_some()).collect();
    assert_eq!(chats, [true, false, false]);
    board
        .cx
        .update(|cx| panel.update(cx, |panel, cx| panel.open_role_chat(Role::Plan, cx)));
    board.draw();
    let chat = board.chat_tabs().pop().expect("the planner's chat");
    board.until("the chat resumed", |board| {
        board
            .cx
            .update(|cx| chat.read(cx).known_session() == Some("plans"))
    });

    for (row, role, agent, file, keys) in [
        (
            "task 001",
            Role::Review,
            Some("codex"),
            &one,
            [None, None, Some("codex")],
        ),
        (
            "task 002",
            Role::Plan,
            None,
            &two,
            [None, Some("claude"), None],
        ),
    ] {
        board.click_row(row);
        let (picked, agent) = (agent.is_some(), agent.map(str::to_owned));
        board
            .cx
            .update(|cx| panel.update(cx, |panel, cx| panel.pick_role(role, agent, cx)));
        // Written and shown at once: nothing else reads the tasks before this look.
        board.cx.run_until_parked();
        let shown = board.cx.update(|cx| panel.read(cx).roles());
        let named = shown.iter().find(|shown| shown.role == role);
        assert_eq!(named.map(|shown| shown.named), Some(picked), "{row}");
        let written = ["planner", "builder", "reviewer"].map(|key| field(file, key));
        assert_eq!(written.each_ref().map(Option::as_deref), keys, "{row}");
        assert_eq!(field(file, "agent"), None, "{row}");
    }
}

/// An agent picked in the header of a column is written where it counts: into the project's
/// settings when they have the key, which wins, and else into the person's.
#[gpui_kit::test]
fn a_column_agent_is_written_where_it_counts(cx: &mut TestAppContext) {
    let root = project("column-agent");
    folder_settings(&root, r#"{"glint.work.buildAgent": "claude"}"#);
    let mut board = desk(&root, cx);
    for key in ["glint.work.buildAgent", "glint.work.planAgent"] {
        board.emit(WorkEvent::SetRoleSetting(key, "codex".into()));
    }
    let project = read(&root.join(".glint/settings.json"));
    let person = board
        .cx
        .update(|cx| glint_base::config::user_settings_text(cx));
    let person = person.expect("the person's settings");
    let parsed = |text: &str| serde_json::from_str::<Value>(text).expect("settings");
    assert_eq!(parsed(&project), json!({"glint.work.buildAgent": "codex"}));
    assert_eq!(parsed(&person), json!({"glint.work.planAgent": "codex"}));
}

/// What happens to a task is written down once, when Glint sees it on the disk, and the panel that
/// shows the task gets it. What was so before Glint first saw the task is not.
#[gpui_kit::test]
fn the_activity_follows_the_task(cx: &mut TestAppContext) {
    let root = project("activity");
    ignore(&root);
    // Autostart is off, and no agent has taken the task: that is no stop.
    let front = "stage: inbox\nautostart: false";
    let file = task(&root, "001-one", front, "One").join("task.md");
    let mut links = Links::open(&world().join("data"), &root);
    let mut chat = |session: &str, role| {
        let linked = links.link_as("claude", session, 1, Some(role));
        linked.expect("a link");
    };
    chat("plans", Role::Plan);
    let mut board = watching(&root, cx);
    board.click_row("task 001");
    let panel = board.panel();
    let written = |board: &mut Board| {
        let of = |panel: &TaskPanel| {
            let events = panel.activity().iter();
            events.map(|event| event.kind.clone()).collect::<Vec<_>>()
        };
        board.cx.update(|cx| of(panel.read(cx)))
    };
    assert!(written(&mut board).is_empty());

    let stage = "plan".to_owned();
    let mut events = vec![Kind::Stage { stage }, Kind::PlanReady];
    rewrite(&file, "stage: inbox", READY);
    board.until("the plan", |board| written(board).len() >= events.len());
    assert_eq!(written(&mut board), events);

    chat("reviews", Role::Review);
    for title in ["Two", "Three"] {
        let text = read(&file);
        let (front, _) = text.rsplit_once("# ").expect("a title");
        std::fs::write(&file, format!("{front}# {title}\n")).expect("the title");
        let row = format!("task 001 {title}");
        board.until("the title", |board| board.rows().contains(&row));
    }
    events.push(Kind::Started {
        role: "reviewer".into(),
        agent: "claude".into(),
    });
    board.until("the reviewer", |board| written(board).len() >= events.len());
    assert_eq!(written(&mut board), events);
}

/// An ended chat of a task is listed from what `task.json` keeps of it, also when it is older than
/// the past chats Glint lists, and it opens its conversation.
#[gpui_kit::test]
fn ended_chats_come_from_the_task(cx: &mut TestAppContext) {
    let root = project("ended");
    past_chat("old", "Original plan", &root);
    let dir = json_task(&root, "001-x", 1, READY);
    let chat = json!({
        "agent": "claude",
        "profile": "work",
        "session": "old",
        "title": "Original plan",
        "folder": root,
    });
    let id = glint_tasks::json::start_chat(&dir, chat).expect("the chat");
    glint_tasks::json::end_chat(&dir, &id).expect("its end");
    for n in 0..500 {
        past_chat(&format!("recent-{n}"), "Other", &root);
    }
    let mut board = desk(&root, cx);
    let chats = board.read(|ws, cx| ws.work_chats(cx));
    let mut chats = chats.into_iter();
    let old = chats.find(|chat| chat.session.as_deref() == Some("old"));
    let old = old.expect("the ended chat");
    let Item::Past(past) = &old.item else {
        panic!("an ended chat that is open");
    };
    assert!(past.modified > SystemTime::UNIX_EPOCH);

    board.unfold("task 001");
    board.click_row("chat Original plan");
    let chat = board.chat_tabs().pop().expect("the chat");
    board.until("its conversation", |board| {
        board.cx.update(|cx| {
            let session = chat.read(cx).session();
            let mut entries = session.thread().entries().iter();
            entries.any(|entry| {
                matches!(&entry.kind, EntryKind::User { text, .. } if text == "Original plan")
            })
        })
    });
}

/// Tasks that are only in the old `tasks/` are listed, and Glint offers to move them into
/// `.glint/tasks` or to keep the folder. The new format is offered once they are moved.
#[gpui_kit::test]
fn old_tasks_are_offered_the_move(cx: &mut TestAppContext) {
    let root = project("old-tasks");
    task(&root, "001-one", READY, "One");
    let mut board = desk(&root, cx);
    let [offer, keep, convert] = ["moveTasksIntoGlint", "keepTasksFolder", "convertTasks"]
        .map(|id| format!("glint.work.{id}"));
    assert_eq!(board.rows(), ["task 001 One"]);
    let offered = board.offered();
    assert!(
        offered.contains(&offer) && offered.contains(&keep),
        "{offered:?}"
    );
    assert!(!offered.contains(&convert), "{offered:?}");

    board.run(&offer);
    board.until("the other folder read", |board| {
        board.read(|ws, _| {
            let snapshot = ws.work_snapshot();
            snapshot.folder == Path::new(".glint/tasks") && snapshot.task(1).is_some()
        })
    });
    assert!(root.join(".glint/tasks/001-one/task.md").is_file());
    assert!(!root.join("tasks").exists());
    board.until("the new format", |board| board.offered().contains(&convert));

    // Moved from the palette, they leave nothing for the notice's button in the bell's list.
    let notice = "This project has tasks in the old format.";
    let label = "Move Tasks to the New Format";
    assert_eq!(board.in_the_bells_list(notice), [label]);
    board.run(&convert);
    board.until("the tasks moved", |board| {
        let said = board.said();
        said.iter()
            .any(|(said, _)| said == "Moved 1 task to the new format.")
    });
    assert!(board.in_the_bells_list(notice).is_empty());
}

/// Keep writes the old folder, and the lessons in it, into the project's settings.
#[gpui_kit::test]
fn keep_remembers_the_old_folder(cx: &mut TestAppContext) {
    let root = project("kept-folder");
    task(&root, "001-one", READY, "One");
    let mut board = desk(&root, cx);
    board.run("glint.work.keepTasksFolder");
    let kept: Value =
        serde_json::from_str(&read(&root.join(".glint/settings.json"))).expect("settings");
    let folder = json!({
        "glint.work.folder": "tasks",
        "glint.work.lessons": "tasks/LESSONS.md",
    });
    assert_eq!(kept, folder);
    board.reads_again();
    assert_eq!(board.rows(), ["task 001 One"]);
}

/// Move Tasks to the New Format and Restore Tasks say what came of them, also when it is nothing.
/// What comes back is the task as it was read last, also when an agent had written it, which cannot
/// write into Glint's own folder.
#[gpui_kit::test]
fn moving_and_restoring_say_what_came_of_it(cx: &mut TestAppContext) {
    glint_tasks::json::set_data_dir(world().join("data"));
    let root = project("restore");
    let mut board = desk(&root, cx);
    let says = |id: &str, title: &str, board: &mut Board| {
        board.run(&format!("glint.work.{id}"));
        board.until(title, |board| {
            board.said().iter().any(|(said, _)| said == title)
        });
    };
    let nothing = "There is no backup of this project's tasks.";
    says("restoreTasks", nothing, &mut board);
    let nothing = "There are no tasks in the old format.";
    says("convertTasks", nothing, &mut board);
    let folders = ["001-one", "002-two"].map(|name| root.join(".glint/tasks").join(name));
    for folder in &folders {
        std::fs::create_dir_all(folder).expect("the task's folder");
        std::fs::write(folder.join("task.md"), format!("---\n{READY}\n---\n# X\n"))
            .expect("task.md");
    }
    let moved = "Moved 2 tasks to the new format.";
    says("convertTasks", moved, &mut board);
    let nothing = "Every task is in place: nothing to restore.";
    says("restoreTasks", nothing, &mut board);

    let file = folders[0].join("task.json");
    rewrite(&file, "\"X\"", "\"By the agent\"");
    let written = read(&file);
    board.reads_again();
    std::fs::remove_dir_all(&folders[0]).expect("the task gone");
    says("restoreTasks", "Restored 1 task.", &mut board);
    assert_eq!(read(&file), written);
}
