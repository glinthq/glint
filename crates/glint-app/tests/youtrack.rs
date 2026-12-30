//! YouTrack in Work: taking issues, a pasted link in New Task, what changed in YouTrack, connecting
//! and disconnecting. The server is `glint_youtrack::fake`, the keychain one in memory.
#![cfg(unix)]

extern crate gpui_kit as gpui;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glint_agent::mcp::oauth::{MemoryStore, Store as _};
use glint_app::workspace::Workspace;
use glint_app::workspace::work_asks::*;
use glint_app::youtrack::{token_item, use_store};
use glint_base::tools::ToolId;
use glint_tabs::items::work::{TaskItem, WorkItem};
use glint_work_ui::new_task::{NewTaskDialog, Step};
use glint_youtrack::fake::{FakeIssue, Reply, Server, TOKEN};
use glint_youtrack::{Address, Client, MAX_FILE, Token};
use gpui_kit::base::input::SelectAll;
use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext};

use crate::common::{Project, click, frame, keys, options, run, settings, typed, until, window};

const TAKE: &str = "glint.work.takeFromYouTrack";
const DISCONNECT: &str = "glint.work.disconnectYouTrack";
const NEW_TASK: &str = "glint.work.newTask";
const BOARD: &str = "glint.work.openBoard";

/// When an issue last changed, in Unix milliseconds.
const CHANGED: i64 = 1_797_928_000_000;

/// The server, a keychain that has its token, and the project the tasks are made in.
struct Stand {
    server: Server,
    keychain: MemoryStore,
    project: Project,
}

impl Stand {
    fn new(issues: impl IntoIterator<Item = FakeIssue>) -> Self {
        let stand = Self {
            server: Server::start(),
            keychain: MemoryStore::default(),
            project: Project::new(&[]),
        };
        for issue in issues {
            stand.server.put(issue);
        }
        stand.keep(TOKEN);
        stand
    }

    fn address(&self) -> Address {
        Address::parse(&self.server.url()).expect("the stand-in's address")
    }

    fn keep(&self, token: &str) {
        let item = token_item(&self.address());
        self.keychain
            .write(&item, token.as_bytes())
            .expect("a keychain in memory");
    }

    /// The token the keychain has for the server.
    fn kept(&self) -> Option<String> {
        let kept = self.keychain.read(&token_item(&self.address()));
        let token = kept.expect("a keychain in memory")?;
        Some(String::from_utf8(token).expect("a token"))
    }

    /// The settings of somebody who is connected, and `more` in them.
    fn settings(&self, more: &str) -> String {
        let url = self.server.url();
        format!(r#"{{ "glint.youtrack.url": "{url}"{more} }}"#)
    }

    /// A window on the project, connected, with the Work tool shown and the tasks read.
    fn window<'a>(
        &self,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        cx.executor().allow_parking();
        let (workspace, cx) = window(Some(self.project.root()), options(), cx);
        cx.update(|_, cx| use_store(Arc::new(self.keychain.clone()), cx));
        cx.update(|_, cx| workspace.update(cx, |ws, _| ws.pause_runner()));
        settings(&self.settings(""), cx);
        show(ToolId::Work, &workspace, cx);
        wait(cx, "the tasks are read", |cx| {
            cx.update(|_, cx| workspace.read(cx).work_reads() > 0)
        });
        (workspace, cx)
    }

    /// The paths the server was asked for so far that have `part` in them.
    fn asked(&self, part: &str) -> usize {
        let requests = self.server.requests();
        requests.iter().filter(|r| r.path.contains(part)).count()
    }

    /// Asks the server a question of the test's own, which is answered after those asked before it.
    fn ask(&self) {
        let token = Token::new(TOKEN).expect("the stand-in's token");
        let me = Client::new(self.address(), token).me();
        me.expect("whose token it is");
    }

    /// Lets the ten minutes between two questions about the tasks' issues pass, and waits for the question.
    fn next_question(&self, cx: &mut VisualTestContext) {
        self.server.clear_requests();
        for _ in 0..12 {
            cx.executor().advance_clock(Duration::from_secs(60));
            cx.run_until_parked();
        }
        wait(cx, "the server is asked", |_| self.asked("") > 0);
    }

    /// A command in the place of the agent that assembles New Task. Gives the file its question is kept in.
    fn assembler(&self, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> PathBuf {
        let form =
            r#"{"title":"Assembled","description":"By the agent.","context":[],"stage":"inbox"}"#;
        self.project.write("agent/form.json", form);
        let folder = self.project.path("agent");
        let command = format!(
            "cd '{}' && cat > question.txt && cat form.json",
            folder.display()
        );
        cx.update(|_, cx| workspace.update(cx, |ws, _| ws.set_assemble_command(Some(command))));
        folder.join("question.txt")
    }
}

/// Waits until `done` with the clock going on: the picker lets a person finish typing before it asks, and the
/// server answers on its own threads.
fn wait(
    cx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    until(cx, what, |cx| {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        frame(cx);
        cx.run_until_parked();
        done(cx)
    });
}

fn show(tool: ToolId, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.focus_tool(tool, window, cx)));
    frame(cx);
    cx.run_until_parked();
}

/// Types into the field that has the keyboard, in the place of what is there.
fn instead(text: &str, cx: &mut VisualTestContext) {
    cx.dispatch_action(SelectAll);
    if text.is_empty() {
        keys("backspace", cx);
    } else {
        typed(text, cx);
    }
}

fn picker_is_open(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, cx| workspace.read(cx).youtrack_picker().is_some())
}

/// The picker's rows, once the answer to what is typed has come: the id and the title, then what is at the right.
fn listed(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    let mut rows = Vec::new();
    wait(cx, "the issues are listed", |cx| {
        cx.update(|_, cx| {
            let picker = workspace.read(cx).youtrack_picker().expect("the picker");
            let picker = &picker.read(cx).delegate;
            rows = picker.row_labels();
            !picker.is_reading()
        })
    });
    rows
}

/// Runs Take from YouTrack… and gives its rows.
fn take(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    run(TAKE, workspace, cx);
    listed(workspace, cx)
}

/// What the picker's line says went wrong.
fn failure(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| {
        let picker = workspace.read(cx).youtrack_picker().expect("the picker");
        picker.read(cx).delegate.failure_text().unwrap_or_default()
    })
}

/// The tasks in Work: the number, the issue it was made of, the title and the stage.
fn tasks(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| {
        let tasks = workspace.read(cx).work_snapshot().tasks.iter();
        let words = tasks.map(|entry| {
            let issue = entry.issue().map_or("-".to_owned(), |issue| issue.id);
            let (title, stage) = (&entry.task.title, entry.stage());
            format!("{:03} {issue} {title}: {stage:?}", entry.number())
        });
        words.collect()
    })
}

fn wait_for_tasks(count: usize, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    wait(cx, "the tasks are made", |cx| {
        tasks(workspace, cx).len() == count
    });
}

/// The file in front.
fn file_in_front(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<PathBuf> {
    cx.update(|_, cx| workspace.read(cx).active_item(cx)?.project_path(cx))
}

fn settings_text(cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| glint_base::config::user_settings_text(cx).unwrap_or_default())
}

/// Enter makes a task of the issue, with its words and the files that come, and the picker stays.
/// The same issue under another id makes no second task: Enter opens the one it is, and a New Task
/// that waits under the picker keeps its words and the keyboard.
#[gpui_kit::test]
fn an_issue_is_taken_once(cx: &mut TestAppContext) {
    let stand = Stand::new([FakeIssue::new("2-1", "ADM-1", "Slow lists")
        .description("The list takes nine seconds.")
        .file("fine.txt", b"fine", false)
        .file_of_size("video.mp4", b"x", MAX_FILE + 1, false)
        .file("broken.log", b"never comes", false)]);
    stand
        .server
        .route("/api/files/2-1-2", Reply::json(500, "{}"));
    let (workspace, cx) = stand.window(cx);
    let workspace = &workspace;
    run(NEW_TASK, workspace, cx);
    typed("Half a", cx);
    click("new-task-from-youtrack", cx);
    let rows = listed(workspace, cx);
    assert_eq!(rows, ["ADM-1 Slow lists | In Progress · Major"]);

    keys("enter", cx);
    wait_for_tasks(1, workspace, cx);
    let rows = listed(workspace, cx);
    assert_eq!(rows, ["ADM-1 Slow lists | in Work · 001"]);
    assert_eq!(tasks(workspace, cx), ["001 ADM-1 Slow lists: Inbox"]);
    let folder = stand.project.path(".glint/tasks/001-slow-lists");
    let read = |name: &str| std::fs::read_to_string(folder.join(name)).expect(name);
    assert!(read("description.md").contains("The list takes nine seconds."));
    let copy = read("youtrack.md");
    assert!(copy.contains("ADM-1"), "{copy}");
    // One is over 25 MB and is not asked for, the other's download fails: both are named.
    assert!(copy.contains("video.mp4"), "{copy}");
    assert!(copy.contains("broken.log"), "{copy}");
    assert_eq!(read("youtrack/fine.txt"), "fine");
    assert!(!folder.join("youtrack/video.mp4").exists());
    assert!(!folder.join("youtrack/broken.log").exists());
    assert_eq!(stand.asked("/api/files/2-1-1"), 0);

    // It moves to another project of YouTrack's.
    stand
        .server
        .put(FakeIssue::new("2-1", "OPS-7", "Slow lists"));
    keys("escape", cx);
    assert!(!picker_is_open(workspace, cx));
    let rows = take(workspace, cx);
    assert_eq!(rows, ["OPS-7 Slow lists | in Work · 001"]);
    keys("enter", cx);
    assert!(!picker_is_open(workspace, cx));
    let front = file_in_front(workspace, cx).expect("the task's file");
    assert!(front.starts_with(&folder), "{}", front.display());
    typed(" thought", cx);
    let words = cx.update(|_, cx| {
        let dialog = workspace.read(cx).new_task_dialog().expect("New Task");
        dialog.read(cx).problem(cx)
    });
    assert_eq!(words, "Half a thought");
    assert_eq!(tasks(workspace, cx).len(), 1);

    // One that holds a file alone waits too.
    keys("escape", cx);
    run(NEW_TASK, workspace, cx);
    let file = stand.project.path("shot.png");
    let asks = cx.update(|_, cx| dialog(workspace, cx));
    asks.update(cx, |asks, cx| asks.attach_paths([file], cx));
    click("new-task-from-youtrack", cx);
    keys("escape", cx);
    assert!(!picker_is_open(workspace, cx));
    assert!(cx.update(|_, cx| dialog(workspace, cx) == asks));
}

/// The list goes on past its first page. ⌘↵ takes every issue listed that is not in Work yet, in
/// the list's order, and an issue that could not be taken is named beside those that could.
#[gpui_kit::test]
fn takes_all_listed(cx: &mut TestAppContext) {
    let stand = Stand::new((1..=53).map(|n| {
        let (entity, id) = (format!("2-{n}"), format!("ADM-{n}"));
        FakeIssue::new(&entity, &id, &format!("Issue {n}")).updated(CHANGED - 1000 * n)
    }));
    let (workspace, cx) = stand.window(cx);
    let workspace = &workspace;
    assert_eq!(take(workspace, cx).len(), 50);
    // To the last of them.
    keys("up", cx);
    wait(cx, "the next page", |cx| listed(workspace, cx).len() == 53);

    instead("Issue 5", cx);
    assert_eq!(listed(workspace, cx).len(), 9);
    keys("enter", cx);
    wait_for_tasks(1, workspace, cx);
    let gone = r#"{"error":"Not Found","error_description":"Entity with id 2-25 not found"}"#;
    stand
        .server
        .route("/api/issues/2-25", Reply::json(404, gone));
    keys("secondary-enter", cx);
    wait(cx, "the last is taken", |cx| {
        listed(workspace, cx)[8].contains("in Work")
    });
    assert_eq!(
        listed(workspace, cx),
        [
            "ADM-5 Issue 5 | in Work · 001",
            "ADM-15 Issue 15 | in Work · 002",
            "ADM-25 Issue 25 | In Progress · Major",
            "ADM-35 Issue 35 | in Work · 003",
            "ADM-45 Issue 45 | in Work · 004",
            "ADM-50 Issue 50 | in Work · 005",
            "ADM-51 Issue 51 | in Work · 006",
            "ADM-52 Issue 52 | in Work · 007",
            "ADM-53 Issue 53 | in Work · 008",
        ]
    );
    assert_eq!(
        failure(workspace, cx),
        "Could not take ADM-25: The issue was deleted, or the token's account does not see it."
    );
    assert_eq!(tasks(workspace, cx).len(), 8);
}

/// The answer to an older text, late, changes nothing. An id or a link finds its issue whoever has
/// it, and Enter waits for that one. A failure says what it is, and where nothing is found a link
/// opens the settings that have the query.
#[gpui_kit::test]
fn the_picker_answers_what_is_typed(cx: &mut TestAppContext) {
    let stand = Stand::new([
        FakeIssue::new("2-1", "ADM-1", "Slow lists").updated(CHANGED + 1),
        FakeIssue::new("2-2", "ADM-2", "Quick notes").updated(CHANGED),
        FakeIssue::new("2-9", "OPS-9", "Not mine").not_mine(),
    ]);
    let query = r#"{ "glint.youtrack.query": "for: me" }"#;
    stand.project.write(".glint/settings.json", query);
    let (workspace, cx) = stand.window(cx);
    let workspace = &workspace;
    assert_eq!(take(workspace, cx).len(), 2);

    let gate = stand.server.hold("Slow");
    instead("Slow", cx);
    wait(cx, "the question", |_| stand.asked("Slow") > 0);
    instead("Quick", cx);
    // The rows drawn answer another text: Enter takes none of them, nor waits, for this names no issue.
    keys("enter", cx);
    let rows = listed(workspace, cx);
    assert_eq!(rows, ["ADM-2 Quick notes | In Progress · Major"]);
    gate.open();
    stand.ask();
    assert_eq!(listed(workspace, cx), rows, "after the late answer");

    instead("OPS-9", cx);
    keys("enter", cx);
    wait_for_tasks(1, workspace, cx);
    assert_eq!(tasks(workspace, cx), ["001 OPS-9 Not mine: Inbox"]);
    instead("", cx);
    assert_eq!(listed(workspace, cx).len(), 2);
    instead(&format!("{}/issue/OPS-9/not-mine", stand.server.url()), cx);
    let rows = listed(workspace, cx);
    assert_eq!(rows, ["OPS-9 Not mine | in Work · 001"]);

    stand.server.route("/api/issues", Reply::json(401, "{}"));
    instead("notes", cx);
    assert!(listed(workspace, cx).is_empty());
    assert_eq!(failure(workspace, cx), "YouTrack did not accept the token.");
    stand.server.unroute("/api/issues");
    stand.server.route("/api/issues", Reply::json(503, "{}"));
    instead("quick", cx);
    assert!(listed(workspace, cx).is_empty());
    assert_eq!(failure(workspace, cx), "YouTrack is busy or down (503).");
    stand.server.unroute("/api/issues");
    // Try Again.
    click("youtrack-picker-remedy", cx);
    assert_eq!(listed(workspace, cx).len(), 1);

    instead("nothing like it", cx);
    assert!(listed(workspace, cx).is_empty());
    frame(cx);
    let query = cx.debug_bounds("youtrack-picker-query");
    let query = query.expect("the query's link").center();
    cx.simulate_click(query, Modifiers::default());
    wait(cx, "the project's settings are in front", |cx| {
        let project = stand.project.path(".glint/settings.json");
        file_in_front(workspace, cx) == Some(project)
    });
}

/// Who is not connected gets the form first. The server says whose token it is before anything is
/// kept, and Esc meanwhile keeps nothing; then the address is in the settings and the token in the
/// keychain alone. Disconnecting takes both away and leaves the tasks.
#[gpui_kit::test]
fn connects_then_takes(cx: &mut TestAppContext) {
    let stand = Stand::new([FakeIssue::new("2-1", "ADM-1", "Slow lists")]);
    stand.keep("perm:before");
    let (workspace, cx) = stand.window(cx);
    let workspace = &workspace;
    settings("{}", cx);
    let url = stand.server.url();
    // Gives the form the address of an issue and `token`, and presses Enter.
    let connect = |token: &str, cx: &mut VisualTestContext| {
        run(TAKE, workspace, cx);
        assert!(!picker_is_open(workspace, cx));
        typed(&format!("{url}/issue/ADM-1"), cx);
        keys("tab", cx);
        typed(token, cx);
        // Taken before Enter: with the right token the server may answer at once, and the form is closed by then.
        let form = cx.update(|_, cx| workspace.read(cx).youtrack_form().cloned());
        keys("enter", cx);
        form.expect("the form")
    };

    let form = connect("perm:wrong", cx);
    wait(cx, "the server refuses", |cx| {
        cx.update(|_, cx| form.read(cx).error().is_some())
    });
    cx.update(|_, cx| {
        let form = form.read(cx);
        assert_eq!(form.error(), Some("YouTrack did not accept the token."));
        // The stand-in has no certificate.
        assert!(form.is_unencrypted(cx));
    });

    // Esc while the server is being asked about the right one.
    let gate = stand.server.hold("/users/me");
    instead(TOKEN, cx);
    keys("enter", cx);
    wait(cx, "the question", |_| stand.asked("/users/me") == 2);
    keys("escape", cx);
    assert!(cx.update(|_, cx| workspace.read(cx).youtrack_form().is_none()));
    gate.open();
    stand.ask();
    cx.run_until_parked();
    assert_eq!(stand.kept().as_deref(), Some("perm:before"));
    assert!(!settings_text(cx).contains(&url));

    connect(TOKEN, cx);
    wait(cx, "the picker comes", |cx| picker_is_open(workspace, cx));
    assert_eq!(listed(workspace, cx).len(), 1);
    wait(cx, "the token is kept", |_| {
        stand.kept().as_deref() == Some(TOKEN)
    });
    let text = settings_text(cx);
    assert!(text.contains(&url) && !text.contains(TOKEN), "{text}");
    keys("enter", cx);
    wait_for_tasks(1, workspace, cx);
    keys("escape", cx);

    run(DISCONNECT, workspace, cx);
    wait(cx, "the token is gone", |_| stand.kept().is_none());
    assert!(!settings_text(cx).contains(&url));
    assert_eq!(tasks(workspace, cx), ["001 ADM-1 Slow lists: Inbox"]);
    run(TAKE, workspace, cx);
    assert!(!picker_is_open(workspace, cx));
    let shows = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| workspace.read(cx).youtrack_form().is_some())
    };
    assert!(shows(cx));
    click("youtrack-form-cancel", cx);
    assert!(!shows(cx));
}

/// Opens New Task and gives it `text`, as a person does.
fn ask_for(text: &str, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    typed(text, cx);
    keys("enter", cx);
    wait(cx, "the form is filled in", |cx| {
        cx.update(|_, cx| dialog(workspace, cx).read(cx).step() == Step::Form)
    });
}

fn dialog(workspace: &Entity<Workspace>, cx: &gpui_kit::App) -> Entity<NewTaskDialog> {
    let dialog = workspace.read(cx).new_task_dialog();
    dialog.cloned().expect("New Task")
}

/// A link alone fills New Task in and no agent runs; with a link in a text the agent gets the
/// issue's words. An issue that is a task already is said, and so is one that cannot be read, or
/// that nobody can be asked about since YouTrack was disconnected.
#[gpui_kit::test]
fn a_pasted_link_is_read(cx: &mut TestAppContext) {
    let issue = |entity: &str, id: &str| {
        FakeIssue::new(entity, id, &format!("Orders of {id} are slow"))
            .description("The list takes nine seconds.")
            .file("log.txt", b"slow", false)
    };
    let stand = Stand::new([issue("2-1", "ADM-1"), issue("2-2", "ADM-2")]);
    let (workspace, cx) = stand.window(cx);
    let workspace = &workspace;
    let question = stand.assembler(workspace, cx);
    let link = |id: &str| format!("{}/issue/{id}", stand.server.url());
    let form =
        |cx: &mut VisualTestContext| cx.update(|_, cx| dialog(workspace, cx).read(cx).form(cx));
    let note = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let note = dialog(workspace, cx).read(cx).note().map(str::to_owned);
            note.unwrap_or_default()
        })
    };

    run(NEW_TASK, workspace, cx);
    ask_for(&link("ADM-1"), workspace, cx);
    assert!(!question.exists(), "an agent ran");
    let filled = form(cx);
    assert_eq!(filled.title, "Orders of ADM-1 are slow");
    assert!(filled.description.contains("The list takes nine seconds."));
    assert_eq!(filled.context, [link("ADM-1"), "youtrack.md".to_owned()]);
    click("new-task-create", cx);
    wait_for_tasks(1, workspace, cx);
    let copied = ".glint/tasks/001-orders-of-adm-1";
    let log = stand.project.read(&format!("{copied}/youtrack/log.txt"));
    assert_eq!(log, "slow");
    let words = stand.project.read(&format!("{copied}/description.md"));
    assert!(words.contains("- youtrack.md"), "{words}");

    run(NEW_TASK, workspace, cx);
    let text = format!("Please fix {} before Friday", link("ADM-2"));
    ask_for(&text, workspace, cx);
    let asked = std::fs::read_to_string(&question).expect("the agent's question");
    for part in [
        "before Friday",
        "Orders of ADM-2 are slow",
        "The list takes nine seconds.",
    ] {
        assert!(asked.contains(part), "{part} is not in {asked}");
    }
    let filled = form(cx);
    assert_eq!(filled.title, "Assembled");
    assert!(filled.context.contains(&"youtrack.md".to_owned()));
    click("new-task-create", cx);
    wait_for_tasks(2, workspace, cx);

    run(NEW_TASK, workspace, cx);
    ask_for(&link("ADM-2"), workspace, cx);
    let said = note(cx);
    assert!(said.contains("ADM-2 is in Work already as 002"), "{said}");
    click("new-task-create", cx);
    wait_for_tasks(3, workspace, cx);
    assert_eq!(
        tasks(workspace, cx),
        [
            "001 ADM-1 Orders of ADM-1 are slow: Inbox",
            "002 ADM-2 Assembled: Inbox",
            "003 - Orders of ADM-2 are slow: Inbox",
        ]
    );

    // The agent that fails leaves the issue's words in the form, and the line says whose they are.
    let failing = Some("cat > /dev/null; exit 3".to_owned());
    cx.update(|_, cx| workspace.update(cx, |ws, _| ws.set_assemble_command(failing)));
    run(NEW_TASK, workspace, cx);
    ask_for(&text, workspace, cx);
    let filled = form(cx);
    assert_eq!(filled.title, "Orders of ADM-2 are slow");
    let said = note(cx);
    assert!(said.contains("the form is filled from the issue"), "{said}");
    keys("escape", cx);
    let question = stand.assembler(workspace, cx);

    // The agent gets the text as it is, and the note says why.
    for (id, connected, why) in [
        ("ADM-404", true, "ADM-404 could not be read: "),
        ("ADM-1", false, "YouTrack is not connected."),
    ] {
        std::fs::remove_file(&question).ok();
        run(NEW_TASK, workspace, cx);
        if !connected {
            settings("{}", cx);
        }
        ask_for(&link(id), workspace, cx);
        assert!(question.exists(), "{id}: no agent ran");
        let said = note(cx);
        assert!(said.contains(why), "{id}: {said}");
        keys("escape", cx);
    }
}

/// An issue changed in YouTrack marks its card, and Update brings its copy up to date, leaving what
/// the person wrote byte for byte. Resolved or deleted there is said, and the stage stays.
#[gpui_kit::test]
fn update_keeps_what_you_wrote(cx: &mut TestAppContext) {
    let issue = |text: &str, minutes: i64| {
        let issue = FakeIssue::new("2-1", "ADM-1", text).description(text);
        issue.updated(CHANGED + 60_000 * minutes)
    };
    let stand = Stand::new([issue("First", 0).file("old.txt", b"old", false)]);
    let (workspace, cx) = stand.window(cx);
    let workspace = &workspace;
    take(workspace, cx);
    keys("enter", cx);
    wait_for_tasks(1, workspace, cx);
    keys("escape", cx);
    run(BOARD, workspace, cx);
    frame(cx);
    // A click on its card shows the task in the panel.
    let card = cx.debug_bounds("work-card-1").expect("the task's card");
    cx.simulate_click(card.center(), Modifiers::default());
    let row = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let item = &workspace.read(cx).items_of::<TaskItem>(cx)[0];
            let (id, words) = item.read(cx).panel().read(cx).issue_row(cx)?;
            Some(format!("{id} {}", words.join(" · ")))
        })
    };
    wait(cx, "the panel's row", |cx| row(cx).is_some());
    let marked = |cx: &mut VisualTestContext| {
        frame(cx);
        cx.debug_bounds("work-card-issue-1-changed").is_some()
    };
    assert!(!marked(cx));

    let folder = stand.project.path(".glint/tasks/001-first");
    let read = |name: &str| std::fs::read_to_string(folder.join(name)).expect(name);
    let mine = "Mine.\r\n\n  Trailing  \n";
    std::fs::write(folder.join("description.md"), mine).expect("the description");
    std::fs::write(folder.join("notes.md"), "My notes\n").expect("the notes");
    stand
        .server
        .put(issue("Second", 1).file("new.txt", b"new", false));
    stand.next_question(cx);
    wait(cx, "the card's mark", marked);
    // Asking changes no copy.
    assert!(read("youtrack.md").contains("First"));
    let said = row(cx).expect("the panel's row");
    assert!(said.contains("changed in YouTrack"), "{said}");

    click("task-issue-update", cx);
    wait(cx, "the copy is new", |cx| !marked(cx));
    assert!(read("youtrack.md").contains("Second"));
    assert_eq!(read("youtrack/new.txt"), "new");
    assert!(!folder.join("youtrack/old.txt").exists());
    assert_eq!(read("description.md"), mine);
    assert_eq!(read("notes.md"), "My notes\n");

    stand.server.put(issue("Second", 2).resolved("Fixed"));
    stand.next_question(cx);
    wait(cx, "it is resolved", |cx| {
        row(cx).is_some_and(|row| row.contains("Fixed · resolved in YouTrack"))
    });
    stand.server.delete("2-1");
    stand.next_question(cx);
    wait(cx, "it is deleted", |cx| {
        row(cx).is_some_and(|row| row.contains("deleted in YouTrack, or closed to you"))
    });
    // The title is the person's too.
    assert_eq!(tasks(workspace, cx), ["001 ADM-1 First: Inbox"]);
    assert!(folder.join("youtrack.md").is_file());
}

/// Nothing is asked in an hour while Work is hidden, or with `refreshMinutes` at 0.
#[gpui_kit::test]
fn asks_only_while_work_is_seen(cx: &mut TestAppContext) {
    let stand = Stand::new([FakeIssue::new("2-1", "ADM-1", "Slow lists")]);
    let (workspace, cx) = stand.window(cx);
    let workspace = &workspace;
    take(workspace, cx);
    keys("enter", cx);
    wait_for_tasks(1, workspace, cx);
    keys("escape", cx);
    // The task is there, and what became of its issue is asked at once.
    let about_it = |cx: &mut VisualTestContext| {
        wait(cx, "the question about it", |_| stand.asked("ADM-1") > 0)
    };
    about_it(cx);
    let asked_in_an_hour = |cx: &mut VisualTestContext| {
        frame(cx);
        stand.server.clear_requests();
        for _ in 0..60 {
            cx.executor().advance_clock(Duration::from_secs(60));
            cx.run_until_parked();
        }
        // A question of Glint's is asked on a thread of its own: this one comes after it.
        stand.ask();
        stand.asked("") - 1
    };
    let never = r#", "glint.youtrack.refreshMinutes": 0"#;
    settings(&stand.settings(never), cx);
    assert_eq!(asked_in_an_hour(cx), 0, "with refreshMinutes at 0");
    // On again, long after the last question: the next one is asked at once.
    stand.server.clear_requests();
    settings(&stand.settings(""), cx);
    about_it(cx);
    // Another tool of the same panel in front of Work.
    show(ToolId::Files, workspace, cx);
    assert_eq!(asked_in_an_hour(cx), 0, "with Work hidden");
    let open = cx.update(|_, cx| workspace.read(cx).items_of::<WorkItem>(cx).len());
    assert_eq!(open, 1);
    show(ToolId::Work, workspace, cx);
    stand.next_question(cx);
}
