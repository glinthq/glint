//! Stand-in agents, outside a real checkout. Every wait is for an observed
//! state. The test executor supplies the time for Undo.
use super::*;
use crate::app::{self, App};
use glint_agent::fake::Step;
use glint_agent_ui::agent::AgentView;
use glint_work::host::work_asks::WorkTasks as _;
use serde_json::json;
use std::time::Duration;

mod folders;
mod safeguards;
mod updates;

fn question() -> Vec<Step> {
    let request = json!({"type":"control_request","request_id":"ask-list","request":{
        "subtype":"can_use_tool","tool_name":"AskUserQuestion","tool_use_id":"input",
        "input":{"questions":[{"question":"Which column?","options":[{"label":"Name"},{"label":"Age"}]}]}
    }});
    vec![
        Step::Say(request.to_string()),
        Step::ReadFor("ask-list".into()),
    ]
}

/// Waits until the stand-in agent `name` has read a line with `text`, and gives all it read.
/// Glint knows when a line is in the agent's input. The agent reads and records it after that.
fn receives(app: &mut App, name: &str, text: &str) -> Vec<String> {
    let dir = app::agent(app.project, name);
    let read = || glint_agent::fake::received(&dir);
    app.until(text, |_| read().iter().any(|line| line.contains(text)));
    read()
}

#[gpui_kit::test]
fn a_reused_rpc_id_gets_a_new_target_and_a_stale_send_cannot_answer_it(cx: &mut TestAppContext) {
    use glint_agent_ui::agent::panel::Answer;
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = install(&mut app, "renewed");
    let mut steps = question();
    steps.extend(question());
    let chat = app.new_chat("ask-twice", &[steps]);
    app.with(&chat, |chat, _, cx| chat.send("How to sort?", cx));
    answer(&mut app, &tab, &chat);
    let target = |app: &mut App| {
        tab.read_with(app.cx, |it, cx| {
            it.view(cx)?
                .sections
                .iter()
                .flat_map(|s| s.rows.iter())
                .find(|r| r.reply.is_some())?
                .target
                .clone()
        })
    };
    let first = target(&mut app).expect("a visible source");
    let old = chat.read_with(app.cx, |chat, _| chat.panel_questions().remove(0));
    app.with(&chat, |chat, _, cx| {
        assert!(chat.answer_panel(&old, &[Answer::Choice(vec![0])], cx))
    });
    app.until("a new request with identical words", |app| {
        chat.read_with(app.cx, |chat, _| {
            chat.panel_questions()
                .first()
                .is_some_and(|q| !q.same_request(&old))
        })
    });
    app.cx.executor().advance_clock(Duration::from_secs(4));
    app.until("the replacement question in the panel", |app| {
        target(app).is_some()
    });
    assert!(app.waits(&chat));
    assert_ne!(
        target(&mut app).as_deref(),
        Some(first.as_str()),
        "each new question needs its own target"
    );
}

fn install(app: &mut App, name: &str) -> (Installed, Entity<PanelItem>) {
    let store = Installed::new(name);
    store.add("panel");
    store.read(app.cx);
    app.cx.update(|window, _| window.activate_window());
    app.click_drawn("extension-status-panel.show");
    let tab = tabs(&app.workspace, app.cx).remove(0);
    // A project of legacy tasks offers to convert them over the top right
    // of the window. Dismiss that unrelated notice before clicking there.
    app.act(|ws, _, cx| {
        ws.notifications_mut().clear();
        cx.notify();
    });
    common::settle(app.cx);
    click("extension-panel-grant", app.cx);
    assert!(
        tab.read_with(app.cx, |tab, cx| tab
            .content()
            .read(cx)
            .permissions
            .is_empty()),
        "the access choice was taken"
    );
    wait_for_view(&tab, app.cx);
    (store, tab)
}

#[gpui_kit::test]
fn filtering_and_opening_a_child_finds_the_chat_without_a_tab(cx: &mut TestAppContext) {
    let project = Project::rust();
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = install(&mut app, "child-navigation");
    let parent = app.new_chat("lead", &[app::replies("Ready")]);
    app.say("Sort records", &parent);
    let child = app.starts_chat("Compare columns", &[question()], &parent);
    app.until("the child asks", |app| app.waits(&child));
    assert!(!app.chats().contains(&child));
    app.run("panel.show");
    click("tasks", app.cx);
    app.until("the guest filters out chats", |app| {
        tab.read_with(app.cx, |it, cx| {
            it.view(cx)
                .is_some_and(|v| v.state["scope"] == "tasks" && v.sections.is_empty())
        })
    });
    click("chats", app.cx);
    app.until("the child is visible again", |app| {
        rows(&tab, app.cx)
            .iter()
            .any(|r| r.1 == "Compare columns" && r.2)
    });
    let row = rows(&tab, app.cx)
        .into_iter()
        .find(|r| r.1 == "Compare columns")
        .expect("child");
    app.click_drawn(format!("extension-row-{}", row.0).leak());
    click("extension-panel-open", app.cx);
    app.until("the same child has a visible tab", |app| {
        app.chats().contains(&child) && app.in_sight(&child)
    });
    assert!(app.waits(&child), "navigation cannot count as an answer");
}

fn rows(item: &Entity<PanelItem>, cx: &mut VisualTestContext) -> Vec<(String, String, bool)> {
    item.read_with(cx, |tab, cx| {
        let Some(view) = tab.view(cx) else {
            return Vec::new();
        };
        view.sections
            .iter()
            .flat_map(|s| s.rows.iter())
            .map(|r| (r.id.clone(), r.title.clone(), r.reply.is_some()))
            .collect()
    })
}

#[gpui_kit::test]
fn the_keyboard_keeps_the_selected_row_in_sight_and_escape_closes_its_card(
    cx: &mut TestAppContext,
) {
    use gpui_kit::Focusable as _;
    let project = Project::new(&[]);
    for n in 1..=32 {
        let dir = project.path(&format!(".glint/tasks/{n:03}-example"));
        std::fs::create_dir_all(&dir).expect("task folder");
        let text = format!("---\nstage: inbox\nautostart: false\n---\n# Task {n}");
        glint_tasks::json::create(&dir, n, &text, None).expect("a task");
    }
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    app.act(|ws, _, cx| ws.follow_own_work(cx));
    let (_store, tab) = install(&mut app, "long");
    app.until("all rows", |app| rows(&tab, app.cx).len() == 32);
    let last = rows(&tab, app.cx).pop().expect("last task").0;
    let selector = format!("extension-row-{last}").leak();
    let bottom = app.cx.update(|w, cx| {
        w.focus(&tab.read(cx).focus_handle(cx), cx);
        w.viewport_size().height
    });
    for _ in 0..32 {
        common::keys("down", app.cx);
        common::frame(app.cx);
    }
    let bounds = app
        .cx
        .debug_bounds(selector)
        .expect("the last row must be drawn");
    assert!(
        bounds.bottom() <= bottom,
        "the cursor has gone below the window"
    );
    common::keys("enter", app.cx);
    assert!(app.draws("extension-panel-open"));
    common::keys("escape", app.cx);
    assert!(!app.draws("extension-panel-open"));
}

fn answer(app: &mut App, tab: &Entity<PanelItem>, chat: &Entity<AgentView>) {
    let id = format!("chat-{}", chat.entity_id().as_u64());
    app.until("a question in this chat", |app| {
        rows(tab, app.cx).iter().any(|r| r.0 == id && r.2)
    });
    // A new chat is allowed to take the same dock. Return to the panel.
    app.cx.update(|window, _| window.activate_window());
    app.run("panel.show");
    let selector = format!("extension-row-{id}").leak();
    app.click_drawn(selector);
    app.click_drawn("panel-choice-0-1");
    app.click_drawn("panel-submit");
    assert!(app.draws("extension-panel-undo"));
}

#[gpui_kit::test]
fn a_chat_is_shared_and_an_undone_answer_never_reaches_it(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = install(&mut app, "live");
    let chat = app.new_chat("sample", &[question()]);
    app.with(&chat, |chat, _, cx| chat.send("Choose a column", cx));
    app.until("the agent needs a reply", |app| app.waits(&chat));
    let mut other = app.window(Some(project.root()));
    other.act(|ws, win, cx| ws.show_chat_here(&chat, None, win, cx));
    answer(&mut app, &tab, &chat);
    assert_eq!(
        rows(&tab, app.cx)
            .iter()
            .filter(|r| r.1 == "Choose a column")
            .count(),
        1
    );
    app.click_drawn("extension-panel-undo");
    app.cx.executor().advance_clock(Duration::from_secs(5));
    common::settle(app.cx);
    assert!(app.waits(&chat));
    app.click_drawn("panel-choice-0-0");
    app.click_drawn("panel-submit");
    app.cx.executor().advance_clock(Duration::from_secs(3));
    app.until("the agent receives the answer", |app| !app.waits(&chat));
    let lines = receives(&mut app, "sample", "ask-list");
    let sent: Vec<_> = lines
        .iter()
        .filter(|line| line.contains("ask-list"))
        .collect();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains("Name"), "{sent:?}");
}

#[gpui_kit::test]
fn a_permission_is_not_a_question_and_disable_cancels_a_send(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = install(&mut app, "permissions");
    let chat = app.new_chat("approval", &[app::asks()]);
    app.with(&chat, |chat, _, cx| chat.send("Run the tests", cx));
    app.until("the command needs approval", |app| app.waits(&chat));
    app.until("the command appears without a reply form", |app| {
        rows(&tab, app.cx)
            .iter()
            .any(|r| r.1 == "Run the tests" && !r.2)
    });
    let ask = app.new_chat("form", &[question()]);
    app.with(&ask, |chat, _, cx| chat.send("Pick a column", cx));
    answer(&mut app, &tab, &ask);
    settings(r#"{"glint.extensions.disabled":["panel"]}"#, app.cx);
    app.cx.executor().advance_clock(Duration::from_secs(4));
    common::settle(app.cx);
    assert!(tabs(&app.workspace, app.cx).is_empty());
    assert!(app.waits(&chat) && app.waits(&ask));
}

#[gpui_kit::test]
fn changing_the_originating_folder_cancels_a_send_even_if_the_chat_stays_open(
    cx: &mut TestAppContext,
) {
    let first = Project::new(&[]);
    let next = Project::new(&[]);
    let mut app = App::open(&first, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let mut second = app.window(Some(first.root()));
    common::trust(&second.workspace, second.cx);
    let another = app.window(Some(next.root()));
    common::trust(&another.workspace, another.cx);
    let (_store, tab) = install(&mut app, "switch");
    let chat = app.new_chat("switch", &[question()]);
    app.with(&chat, |chat, _, cx| chat.send("Choose a column", cx));
    second.act(|ws, w, cx| ws.show_chat_here(&chat, None, w, cx));
    answer(&mut app, &tab, &chat);
    app.act(|ws, w, cx| ws.open_project(next.root(), w, cx));
    assert_eq!(
        app.workspace
            .read_with(app.cx, |ws, cx| ws.root(cx))
            .as_deref(),
        Some(next.root())
    );
    app.cx.executor().advance_clock(Duration::from_secs(4));
    common::settle(app.cx);
    assert!(
        second.waits(&chat),
        "the old window no longer owns this send"
    );
}

#[gpui_kit::test]
fn tasks_are_scoped_to_their_project_and_refresh_without_a_count_change(cx: &mut TestAppContext) {
    let task = ".glint/tasks/001-change/task.md";
    let project = Project::new(&[(task, "---\nstage: inbox\n---\n# One\n")]);
    let other = Project::new(&[(task, "---\nstage: inbox\n---\n# Two\n")]);
    let mut a = App::open(&project, json!({}), cx);
    common::trust(&a.workspace, a.cx);
    let mut b = a.window(Some(other.root()));
    a.act(|ws, _, cx| ws.follow_own_work(cx));
    b.act(|ws, _, cx| ws.follow_own_work(cx));
    let (_store, tab) = install(&mut a, "folders");
    a.until("the task of the trusted project", |app| {
        rows(&tab, app.cx).iter().any(|r| r.1 == "One")
    });
    assert!(rows(&tab, a.cx).iter().all(|r| r.1 != "Two"));
    common::trust(&b.workspace, b.cx);
    b.act(|ws, _, cx| ws.read_work(cx));
    a.until("both tasks with the same number", |app| {
        rows(&tab, app.cx).len() == 2
    });
    let original = rows(&tab, a.cx);
    assert_ne!(original[0].0, original[1].0);
    std::fs::write(other.path(task), "---\nstage: inbox\n---\n# Changed\n").expect("update");
    b.act(|ws, _, cx| ws.read_work(cx));
    a.until("the new title", |app| {
        rows(&tab, app.cx).iter().any(|r| r.1 == "Changed")
    });
    assert_eq!(rows(&tab, a.cx).len(), 2);
}

#[gpui_kit::test]
fn disabling_one_folder_withdraws_its_rows_and_keeps_the_other(cx: &mut TestAppContext) {
    let task = ".glint/tasks/001-work/task.md";
    let first = Project::new(&[(task, "---\nstage: inbox\n---\n# First\n")]);
    let second = Project::new(&[(task, "---\nstage: inbox\n---\n# Second\n")]);
    let mut a = App::open(&first, json!({}), cx);
    common::trust(&a.workspace, a.cx);
    let mut b = a.window(Some(second.root()));
    common::trust(&b.workspace, b.cx);
    a.act(|ws, _, cx| ws.follow_own_work(cx));
    b.act(|ws, _, cx| ws.follow_own_work(cx));
    let (_store, tab) = install(&mut a, "hide-one");
    a.until("both projects visible", |app| rows(&tab, app.cx).len() == 2);
    b.cx.update(|_, cx| glint_base::config::set_project_root(Some(second.root()), cx));
    common::settle(b.cx);
    b.run("panel.show");
    let other = tabs(&b.workspace, b.cx).remove(0);
    b.cx.update(|_, cx| {
        glint_base::config::write_project_setting(
            first.root(),
            "glint.extensions.disabled",
            json!(["panel"]),
            cx,
        )
        .expect("project switch");
        extensions::disabled_changed(cx);
    });
    common::settle(a.cx);
    assert!(
        tabs(&a.workspace, a.cx).is_empty(),
        "the panel is off only in the first folder"
    );
    b.until("withdraw the first project's data everywhere", |app| {
        let visible = rows(&other, app.cx);
        visible.len() == 1 && visible[0].1 == "Second"
    });
}

#[gpui_kit::test]
fn open_task_selects_its_owner_and_never_an_equal_number_elsewhere(cx: &mut TestAppContext) {
    use glint_tabs::items::work::TaskItem;
    let task = ".glint/tasks/001-work/task.md";
    let a = Project::new(&[(task, "---\nstage: inbox\n---\n# First\n")]);
    let b = Project::new(&[(task, "---\nstage: inbox\n---\n# Second\n")]);
    let mut app = App::open(&a, json!({}), cx);
    common::trust(&app.workspace, app.cx);
    let mut other = app.window(Some(b.root()));
    common::trust(&other.workspace, other.cx);
    app.act(|ws, _, cx| ws.follow_own_work(cx));
    other.act(|ws, _, cx| ws.follow_own_work(cx));
    let (_store, tab) = install(&mut app, "jump");
    app.until("two tasks", |app| rows(&tab, app.cx).len() == 2);
    let target = rows(&tab, app.cx)
        .into_iter()
        .find(|r| r.1 == "Second")
        .expect("second row");
    app.click_drawn(format!("extension-row-{}", target.0).leak());
    click("extension-panel-open", app.cx);
    let selected = |app: &mut App| {
        app.workspace.read_with(app.cx, |ws, cx| {
            ws.items_of::<TaskItem>(cx).into_iter().find_map(|it| {
                it.read(cx)
                    .panel()
                    .read(cx)
                    .task()
                    .map(|task| task.task.title.clone())
            })
        })
    };
    assert_eq!(selected(&mut other).as_deref(), Some("Second"));
    assert_eq!(selected(&mut app), None);
}

#[gpui_kit::test]
fn child_and_terminal_chats_have_distinct_sources_without_tool_data(cx: &mut TestAppContext) {
    use glint_agent_ui::agent::terminal_chat::{self, Launch, Run};
    use glint_terminal::{GridSize, Terminal};
    use std::sync::Arc;
    let project = Project::rust();
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let store = Installed::new("families");
    store.add_clock();
    store.read(app.cx);
    app.run("probe.sources");
    click("extension-panel-grant", app.cx);
    let tab = tabs(&app.workspace, app.cx).remove(0);
    wait_for_view(&tab, app.cx);
    let parent = app.new_chat("parent", &[app::replies("Private transcript.")]);
    app.say("Compare columns", &parent);
    let child = app.starts_chat("Choose a field", &[question()], &parent);
    app.until("the child asks", |app| app.waits(&child));
    terminal_chat::stand_in_terminals(Some(Arc::new(|_: &Launch| {
        Ok(Terminal::display_only(GridSize::new(80, 24), 1000))
    })));
    let terminal = app.new_by(|app| app.run("glint.agent.newTerminalChat"));
    app.until("shell", |app| app.draws("agent-terminal-offer-Shell"));
    app.click_drawn("agent-terminal-offer-Shell");
    app.until("running", |app| {
        terminal.read_with(app.cx, |view, _| view.terminal_run() == Some(&Run::Running))
    });
    let snapshot = |app: &mut App| {
        tab.read_with(app.cx, |tab, cx| {
            tab.view(cx)
                .map(|view| view.memory.clone())
                .unwrap_or_default()
        })
    };
    app.until("the panel sees all three sources", |app| {
        snapshot(app)["chats"].as_array().is_some_and(|chats| {
            chats.iter().any(|c| c["terminal"] == true)
                && chats
                    .iter()
                    .any(|c| c["questions"][0]["items"][0]["text"] == "Which column?")
        })
    });
    let seen = snapshot(&mut app);
    assert_eq!(seen["tasks"], json!([]), "only chat access");
    assert_eq!(seen["partial"], false);
    let chats = seen["chats"].as_array().expect("chats");
    assert_eq!(chats.len(), 3);
    let parent = chats
        .iter()
        .find(|c| c["title"] == "Compare columns")
        .expect("the parent");
    let child = chats
        .iter()
        .find(|c| c["title"] == "Choose a field")
        .expect("the child");
    assert_ne!(parent["id"], child["id"]);
    assert_eq!(child["parent"], parent["id"]);
    assert_eq!(child["status"], "waiting");
    let encoded = seen.to_string();
    for secret in [
        "Private transcript.",
        "ask-list",
        "tool_use_id",
        &project.root().to_string_lossy(),
    ] {
        assert!(!encoded.contains(secret), "unexpected source data");
    }
}
