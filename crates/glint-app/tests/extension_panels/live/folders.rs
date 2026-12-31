//! Folder changes while a panel is open, including in a second window.
use super::*;

#[gpui_kit::test]
fn disabling_the_panels_project_on_disk_cancels_a_reply(cx: &mut TestAppContext) {
    revoke_during_undo(true, cx);
}

#[gpui_kit::test]
fn disabling_the_chats_project_on_disk_cancels_a_reply(cx: &mut TestAppContext) {
    revoke_during_undo(false, cx);
}

fn revoke_during_undo(origin: bool, cx: &mut TestAppContext) {
    let first = Project::new(&[(".glint/settings.json", "{}")]);
    let second = Project::new(&[(".glint/settings.json", "{}")]);
    let mut chat_window = App::open(&first, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&chat_window.workspace, chat_window.cx);
    let mut panel_window = chat_window.window(Some(second.root()));
    common::trust(&panel_window.workspace, panel_window.cx);
    let (_store, tab) = install(&mut panel_window, "revoke-on-disk");
    let chat = chat_window.new_chat("revoked", &[question()]);
    chat_window.with(&chat, |v, _, cx| v.send("Choose a field", cx));
    answer(&mut panel_window, &tab, &chat);
    // No watcher has notified Glint by the time Undo expires.
    let disabled = if origin { &second } else { &first };
    std::fs::write(
        disabled.path(".glint/settings.json"),
        r#"{"glint.extensions.disabled":["panel"]}"#,
    )
    .expect("disable in one folder");
    panel_window
        .cx
        .executor()
        .advance_clock(Duration::from_secs(4));
    common::settle(panel_window.cx);
    panel_window.until("the queued send has been retired", |app| {
        !app.draws("extension-panel-undo")
    });
    assert!(chat_window.waits(&chat), "permission was withdrawn");
    assert!(
        glint_agent::fake::received(&app::agent(&first, "revoked"))
            .iter()
            .all(|s| !s.contains("ask-list"))
    );
}

#[gpui_kit::test]
fn ignored_settings_still_withdraw_a_panel_in_another_window(cx: &mut TestAppContext) {
    let project = Project::new(&[(".gitignore", ".glint/\n"), (".glint/settings.json", "{}")]);
    project.commit();
    let other = Project::new(&[]);
    let mut options = common::options();
    options.watch = true;
    let mut app = App::open_with(
        options,
        &project,
        json!({"glint.agents.mainChat":false,"explorer.excludeGitIgnore":true}),
        cx,
    );
    common::trust(&app.workspace, app.cx);
    let _other = app.window(Some(other.root()));
    let (_store, _tab) = install(&mut app, "ignored-settings");
    project.write(
        ".glint/settings.json",
        r#"{"glint.extensions.disabled":["panel"]}"#,
    );
    app.until("the watcher withdraws the panel", |app| {
        tabs(&app.workspace, app.cx).is_empty()
    });
}

#[gpui_kit::test]
fn trust_applies_to_both_windows_of_the_same_folder(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let first = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    let mut second = first.window(Some(project.root()));
    let store = Installed::new("shared-trust");
    store.add("panel");
    store.read(first.cx);
    second.run("panel.show");
    assert!(tabs(&second.workspace, second.cx).is_empty());
    common::trust(&first.workspace, first.cx);
    common::settle(second.cx);
    second.run("panel.show");
    assert_eq!(tabs(&second.workspace, second.cx).len(), 1);
}

#[gpui_kit::test]
fn a_new_work_folder_has_its_own_task_ids(cx: &mut TestAppContext) {
    let project = Project::new(&[
        (
            ".glint/tasks/001-old/task.md",
            "---\nstage: inbox\n---\n# Old\n",
        ),
        ("backlog/001-new/task.md", "---\nstage: inbox\n---\n# New\n"),
    ]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    app.act(|ws, _, cx| ws.follow_own_work(cx));
    let (_store, tab) = install(&mut app, "work-place");
    app.until("the first task", |app| {
        rows(&tab, app.cx).iter().any(|r| r.1 == "Old")
    });
    let old = rows(&tab, app.cx).remove(0).0;
    common::settings(
        r#"{"glint.agents.mainChat":false,"glint.work.folder":"backlog"}"#,
        app.cx,
    );
    app.act(|ws, _, cx| ws.read_work(cx));
    app.until("the replacement", |app| {
        rows(&tab, app.cx).iter().any(|r| r.1 == "New")
    });
    assert_ne!(old, rows(&tab, app.cx).remove(0).0);
}

#[gpui_kit::test]
fn a_passive_task_retains_its_waiting_chat_and_saved_review(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let dir = project.path(".glint/tasks/001-linked");
    std::fs::create_dir_all(&dir).expect("task folder");
    glint_tasks::json::create(
        &dir,
        1,
        "---\nstage: inbox\nautostart: false\n---\n# Linked",
        None,
    )
    .expect("a task");
    glint_tasks::json::update(&dir, |doc| {
        doc["chats"] = json!([{"agent":"claude", "session":"waiting-field"}]);
        doc["pull_request"] =
            json!({"number":45,"url":"https://example.org/pull/45","state":"open"});
        Ok(())
    })
    .expect("a linked chat and a saved review");
    cx.executor().allow_parking();
    let (workspace, cx) = common::window(None, common::options(), cx);
    common::settings(
        r#"{"glint.agents.mainChat":false,"glint.layout.left":["files"],"glint.layout.right":["outline"]}"#,
        cx,
    );
    let mut app = App {
        project: &project,
        workspace,
        cx,
    };
    app.act(|ws, w, cx| ws.open_project(project.root(), w, cx));
    common::trust(&app.workspace, app.cx);
    let store = Installed::new("linked-task");
    store.add_probe(&["chats", "tasks"]);
    store.read(app.cx);
    app.run("probe.sources");
    click("extension-panel-grant", app.cx);
    let tab = tabs(&app.workspace, app.cx).remove(0);
    let chat = app.new_chat("waiting-field", &[question()]);
    app.with(&chat, |v, _, cx| v.send("Field", cx));
    let snapshot = |app: &mut App| {
        tab.read_with(app.cx, |t, cx| {
            t.view(cx).map(|v| v.memory.clone()).unwrap_or_default()
        })
    };
    app.until("a task and a question in the same snapshot", |app| {
        let seen = snapshot(app);
        seen["chats"][0]["status"] == "waiting" && seen["tasks"][0]["title"] == "Linked"
    });
    let seen = snapshot(&mut app);
    let task = &seen["tasks"][0];
    assert_eq!(app.act(|ws, _, _| ws.work_reads()), 0);
    assert_eq!(seen["chats"][0]["task"], task["id"]);
    assert_eq!(task["status"], "waiting");
    assert_eq!(
        task["pullRequest"],
        json!({"number":45,"state":"open","checks":null})
    );
}

#[gpui_kit::test]
fn a_closed_folder_takes_its_words_away_and_leaves_a_draft(cx: &mut TestAppContext) {
    let first = Project::new(&[]);
    let second = Project::new(&[]);
    let mut app = App::open(&first, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let mut other = app.window(Some(second.root()));
    common::trust(&other.workspace, other.cx);
    let (_store, tab) = install(&mut app, "closed-folder");
    let stays = app.new_chat("stays", &[question()]);
    app.with(&stays, |v, _, cx| v.send("First", cx));
    let goes = other.new_chat("goes", &[question()]);
    other.with(&goes, |v, _, cx| v.send("Second", cx));
    app.until("both waiting", |app| {
        rows(&tab, app.cx).iter().filter(|r| r.2).count() == 2
    });
    updates::expand(&mut app, &tab, &stays);
    app.click_drawn("panel-input-0");
    common::typed("abc", app.cx);
    let item = other.tab(&goes);
    drop(goes);
    let view = |app: &mut App| tab.read_with(app.cx, |tab, cx| tab.view(cx));
    // The extension's next view is not in between the two: it needs a turn of the executor.
    let ws = other.workspace.clone();
    other
        .cx
        .update(|w, cx| ws.update(cx, |ws, cx| ws.close_item(item, w, cx)));
    common::frame(other.cx);
    assert_eq!(rows(&tab, app.cx).len(), 1, "its last chat went");
    assert!(view(&mut app).is_some(), "the folder is still open");
    // The window goes once nothing keeps its workspace.
    let App { workspace, cx, .. } = other;
    drop((ws, workspace));
    cx.update(|w, _| w.remove_window());
    assert!(
        view(&mut app).is_none(),
        "a title or a status may still name what is in the closed folder"
    );
    app.until("the next view", |app| view(app).is_some());
    common::typed("def", app.cx);
    app.click_drawn("panel-submit");
    app.cx.executor().advance_clock(Duration::from_secs(4));
    receives(&mut app, "stays", "abcdef");
}
