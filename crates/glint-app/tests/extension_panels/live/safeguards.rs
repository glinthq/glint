//! A grant never crosses project, request or extension boundaries.
use super::*;
use glint_agent_ui::agent::panel::Answer;

#[gpui_kit::test]
fn the_panel_palette_only_offers_actions_on_the_current_source(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let commands = |app: &mut App| app.act(|ws, _, cx| ws.palette_commands(cx));
    let refresh = "glint.extensions.refreshPanel".to_string();
    let open = "glint.extensions.openPanelSource".to_string();
    let undo = "glint.extensions.undoPanelReply".to_string();
    assert!(!commands(&mut app).contains(&refresh));
    let (_store, tab) = install(&mut app, "palette");
    let chat = app.new_chat("source", &[question()]);
    app.with(&chat, |v, _, cx| v.send("Choose", cx));
    expand(&mut app, &tab, &chat);
    let items = commands(&mut app);
    assert!(items.contains(&refresh) && items.contains(&open));
    assert!(!items.contains(&undo));
    app.run(&open);
    assert!(app.in_sight(&chat));
}

#[gpui_kit::test]
fn a_panel_can_read_tasks_without_a_work_tab_or_a_runner(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let dir = project.path(".glint/tasks/001-cold");
    std::fs::create_dir_all(&dir).expect("task folder");
    glint_tasks::json::create(
        &dir,
        1,
        "---\nstage: inbox\nautostart: false\n---\n# Cold task",
        None,
    )
    .expect("a task");
    let settings = json!({"glint.agents.mainChat":false,"glint.layout.left":["files"],"glint.layout.right":["outline"]});
    cx.executor().allow_parking();
    let (workspace, cx) = common::window(None, common::options(), cx);
    common::settings(&settings.to_string(), cx);
    let mut app = App {
        project: &project,
        workspace,
        cx,
    };
    app.act(|ws, w, cx| ws.open_project(project.root(), w, cx));
    assert_eq!(
        app.act(|ws, _, _| ws.work_reads()),
        0,
        "Work is not active in this layout"
    );
    let (_store, tab) = install_after_trust(&mut app, "cold");
    app.until("a task or an incomplete snapshot", |app| {
        tab.read_with(app.cx, |t, cx| t.view(cx).is_some())
    });
    assert!(
        tab.read_with(app.cx, |t, cx| t.error(cx).is_some()
            || t.view(cx).is_some_and(|v| !v.sections.is_empty())),
        "a pending read cannot look like a complete empty project"
    );
    app.until("the panel reads tasks without starting Work", |app| {
        rows(&tab, app.cx).iter().any(|r| r.1 == "Cold task")
    });
    assert!(app.live().is_empty());
    assert!(
        app.act(|ws, _, _| ws.work_reads() == 0),
        "no active task runner or chat scan"
    );
}

fn install_after_trust(app: &mut App, name: &str) -> (Installed, Entity<PanelItem>) {
    common::trust(&app.workspace, app.cx);
    let store = Installed::new(name);
    store.add("panel");
    store.read(app.cx);
    app.run("panel.show");
    let item = tabs(&app.workspace, app.cx).remove(0);
    click("extension-panel-grant", app.cx);
    (store, item)
}

#[gpui_kit::test]
fn a_closed_agent_input_does_not_consume_the_question(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = install(&mut app, "pipe");
    let mut steps = question();
    steps.pop();
    steps.push(Step::Wait("release".into()));
    let chat = app.new_chat("closed-pipe", &[steps]);
    let dir = app::agent(&project, "closed-pipe");
    let program = dir.join("fake-claude");
    let original = std::fs::read_to_string(&program).expect("the stand-in");
    let mark = original
        .lines()
        .find(|l| l.starts_with("printf") && l.contains("ask-list"))
        .expect("question");
    std::fs::write(
        &program,
        original.replacen(mark, &format!("exec 0<&-\n{mark}"), 1),
    )
    .expect("close the reader before asking");
    app.with(&chat, |v, _, cx| v.send("Fields", cx));
    answer(&mut app, &tab, &chat);
    app.cx.executor().advance_clock(Duration::from_secs(4));
    common::settle(app.cx);
    app.until("the failed write was reported", |app| {
        tab.read_with(app.cx, |t, cx| t.error(cx).is_some()) || !app.waits(&chat)
    });
    assert!(app.waits(&chat), "the agent still needs this answer");
    assert!(tab.read_with(app.cx, |t, cx| t.error(cx).is_some()));
    glint_agent::fake::open_gate(&dir, "release").expect("let the stand-in finish");
}

#[gpui_kit::test]
fn an_oversized_reply_is_rejected_before_undo(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = install(&mut app, "long-reply");
    let chat = app.new_chat("reply-limit", &[question()]);
    app.with(&chat, |v, _, cx| v.send("Choose", cx));
    expand(&mut app, &tab, &chat);
    app.click_drawn("panel-input-0");
    common::typed(&"x".repeat(4097), app.cx);
    app.click_drawn("panel-submit");
    assert!(!app.draws("extension-panel-undo"));
    assert!(app.waits(&chat));
    assert!(app.draws("panel-text-too-long"));
}

#[gpui_kit::test]
fn a_broken_project_file_never_reenables_a_disabled_panel(cx: &mut TestAppContext) {
    let first = Project::new(&[(
        ".glint/settings.json",
        r#"{"glint.extensions.disabled":["panel"]}"#,
    )]);
    let second = Project::new(&[]);
    let mut a = App::open(&first, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&a.workspace, a.cx);
    let mut b = a.window(Some(second.root()));
    common::trust(&b.workspace, b.cx);
    let (_store, tab) = install(&mut b, "malformed");
    let chat = a.new_chat("private", &[question()]);
    a.with(&chat, |it, _, cx| it.send("Other folder", cx));
    a.until("the private question", |app| app.waits(&chat));
    std::fs::write(first.path(".glint/settings.json"), "{").expect("an edit in progress");
    b.cx.update(|_, cx| extensions::disabled_changed(cx));
    common::settle(a.cx);
    let before = tab.read_with(b.cx, |t, cx| t.view(cx).expect("a snapshot"));
    b.run("panel.show");
    b.until("a new result", |app| {
        tab.read_with(app.cx, |t, cx| {
            t.view(cx)
                .is_some_and(|v| !std::sync::Arc::ptr_eq(&v, &before))
        })
    });
    assert!(rows(&tab, b.cx).iter().all(|r| r.1 != "Other folder"));
    a.run("panel.show");
    assert!(tabs(&a.workspace, a.cx).is_empty());
}

#[gpui_kit::test]
fn smart_mode_follows_the_window_that_opens_the_panel(cx: &mut TestAppContext) {
    let first = Project::new(&[]);
    let second = Project::new(&[(".glint/settings.json", r#"{"glint.smartMode":false}"#)]);
    let mut a = App::open(&first, json!({}), cx);
    common::trust(&a.workspace, a.cx);
    let mut b = a.window(Some(second.root()));
    common::trust(&b.workspace, b.cx);
    let store = Installed::new("two-modes");
    store.add("panel");
    store.read(a.cx);
    b.run("panel.show");
    assert!(tabs(&b.workspace, b.cx).is_empty());
    a.run("panel.show");
    assert_eq!(tabs(&a.workspace, a.cx).len(), 1);
}

fn expand(app: &mut App, tab: &Entity<PanelItem>, chat: &Entity<AgentView>) {
    let id = format!("chat-{}", chat.entity_id().as_u64());
    app.until("the question row", |app| {
        rows(tab, app.cx).iter().any(|r| r.0 == id && r.2)
    });
    app.run("panel.show");
    app.click_drawn(format!("extension-row-{id}").leak());
}

/// The question of [`question`], to which several answers can be marked.
fn several() -> Vec<Step> {
    let mut steps = question();
    if let Step::Say(ref mut text) = steps[0] {
        let mut q: serde_json::Value = serde_json::from_str(text).expect("question");
        q["request"]["input"]["questions"][0]["multiSelect"] = json!(true);
        *text = q.to_string();
    }
    steps
}

#[gpui_kit::test]
fn a_draft_survives_a_different_question_disappearing(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = install(&mut app, "draft");
    let a = app.new_chat("choices", &[several()]);
    app.with(&a, |v, _, cx| v.send("First", cx));
    let b = app.new_chat("other", &[question()]);
    app.with(&b, |v, _, cx| v.send("Second", cx));
    app.until("both waiting", |app| {
        rows(&tab, app.cx).iter().filter(|r| r.2).count() == 2
    });
    expand(&mut app, &tab, &a);
    app.click_drawn("panel-choice-0-0");
    app.with(&b, |v, _, cx| {
        let q = v.panel_questions().remove(0);
        assert!(v.answer_panel(&q, &[Answer::Choice(vec![1])], cx));
    });
    app.until("only the first question", |app| {
        rows(&tab, app.cx).iter().filter(|r| r.2).count() == 1
    });
    assert!(
        app.draws("panel-submit"),
        "the unrelated answer must not close this form"
    );
    app.click_drawn("panel-submit");
    assert!(
        app.draws("extension-panel-undo"),
        "the selected answer is still present"
    );
    app.cx.executor().advance_clock(Duration::from_secs(4));
    receives(&mut app, "choices", r#""Which column?":"Name""#);
}

#[gpui_kit::test]
fn the_native_panel_keeps_free_text_and_multiple_choices(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = install(&mut app, "both");
    let chat = app.new_chat("mixed", &[several()]);
    app.with(&chat, |v, _, cx| v.send("Fields", cx));
    expand(&mut app, &tab, &chat);
    app.click_drawn("panel-choice-0-0");
    app.click_drawn("panel-choice-0-1");
    app.click_drawn("panel-input-0");
    common::typed("Height", app.cx);
    app.click_drawn("panel-submit");
    app.cx.executor().advance_clock(Duration::from_secs(4));
    app.until("the full answer", |app| !app.waits(&chat));
    receives(&mut app, "mixed", "Name, Age, Height");
}

#[gpui_kit::test]
fn a_runtime_stop_cancels_a_send_on_another_panel_of_that_extension(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let store = Installed::new("crash");
    store.add_clock();
    store.read(app.cx);
    let chat = app.new_chat("trap-form", &[question()]);
    app.with(&chat, |v, _, cx| v.send("Column", cx));
    app.until("the question", |app| app.waits(&chat));
    app.run("probe.answers");
    click("extension-panel-grant", app.cx);
    let tab = tabs(&app.workspace, app.cx).remove(0);
    app.until("the question row", |app| rows(&tab, app.cx).len() == 1);
    app.click_drawn(format!("extension-row-chat-{}", chat.entity_id().as_u64()).leak());
    app.click_drawn("panel-choice-0-0");
    assert!(app.draws("extension-panel-undo"));
    for _ in 0..3 {
        app.run("probe.crash");
    }
    app.until("three traps stop this extension", |app| {
        app.cx
            .update(|_, cx| glint_project_host::extension_host::is_off("probe", cx))
    });
    app.cx.executor().advance_clock(Duration::from_secs(61));
    common::settle(app.cx);
    assert!(
        app.waits(&chat),
        "a stopped extension cannot send queued answers"
    );
    assert!(
        tab.read_with(app.cx, |t, cx| t.view(cx).is_none()),
        "stale controls are gone"
    );
}

#[gpui_kit::test]
fn stopping_the_agent_during_undo_cancels_the_send(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = install(&mut app, "stop-during-undo");
    let mut script = question();
    script.pop();
    script.extend([
        Step::ReadFor("interrupt".into()),
        Step::Wait("finish".into()),
        Step::Read,
    ]);
    let chat = app.new_chat("interrupted", &[script]);
    app.with(&chat, |v, _, cx| v.send("Column", cx));
    answer(&mut app, &tab, &chat);
    app.with(&chat, |v, _, cx| v.stop(cx));
    app.cx.executor().advance_clock(Duration::from_secs(4));
    common::settle(app.cx);
    let folder = app::agent(&project, "interrupted");
    assert!(!app.draws("extension-panel-undo"));
    assert!(chat.read_with(app.cx, |v, _| v.panel_questions().is_empty()));
    glint_agent::fake::open_gate(&folder, "finish").expect("let the interrupted agent read again");
    assert!(
        glint_agent::fake::received(&folder)
            .iter()
            .all(|s| !s.contains("ask-list"))
    );
}

#[gpui_kit::test]
fn panel_answers_cannot_reuse_old_chat_cards(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = install(&mut app, "native-cache");
    let mut requests = question();
    let mut second = question();
    if let Step::Say(ref mut text) = second[0] {
        let mut q: serde_json::Value = serde_json::from_str(text).expect("question");
        q["request"]["input"]["questions"][0]["options"]
            .as_array_mut()
            .expect("options")
            .push(json!({"label":"Height"}));
        *text = q.to_string();
    }
    requests.extend(second);
    let chat = app.new_chat("reuse", &[requests]);
    app.with(&chat, |v, _, cx| v.send("Column", cx));
    app.until("the original card is visible", |app| {
        app.draws("agent-question-0-0")
    });
    let old = chat.read_with(app.cx, |v, _| v.panel_questions().remove(0));
    answer(&mut app, &tab, &chat);
    app.cx.executor().advance_clock(Duration::from_secs(4));
    app.until("a different question", |app| {
        chat.read_with(app.cx, |v, _| {
            v.panel_questions()
                .first()
                .is_some_and(|q| !q.same_request(&old))
        })
    });
    app.bring_to_front(&chat);
    assert!(
        app.draws("agent-question-0-2"),
        "the replacement card must show its own options"
    );
}
