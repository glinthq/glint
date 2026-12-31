//! What stays on the screen, and what still works, while the sources change and the extension
//! draws its next view.
use super::*;
use glint_agent_ui::agent::panel::Answer;
use std::cell::RefCell;
use std::rc::Rc;

/// Whether the panel had a view at each change of what it shows.
fn views(
    tab: &Entity<PanelItem>,
    cx: &mut VisualTestContext,
) -> (Rc<RefCell<Vec<bool>>>, gpui_kit::Subscription) {
    let seen: Rc<RefCell<Vec<bool>>> = Rc::default();
    let content = tab.read_with(cx, |t, _| t.content().clone());
    let log = seen.clone();
    let sub = cx.update(|_, cx| {
        cx.observe(&content, move |data, cx| {
            log.borrow_mut().push(data.read(cx).view.is_some())
        })
    });
    (seen, sub)
}

/// Agents, git and the extension answer on their own threads. Gives them real time, for what
/// must not happen in it: there is no state to wait for.
fn goes_on(app: &mut App, ms: u64) {
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        app.cx.run_until_parked();
        app.cx.executor().advance_clock(Duration::from_millis(5));
        std::thread::sleep(Duration::from_millis(2));
    }
    common::frame(app.cx);
}

fn expand(app: &mut App, tab: &Entity<PanelItem>, chat: &Entity<AgentView>) {
    let id = format!("chat-{}", chat.entity_id().as_u64());
    app.until("the question row", |app| {
        rows(tab, app.cx).iter().any(|r| r.0 == id && r.2)
    });
    app.run("panel.show");
    app.click_drawn(format!("extension-row-{id}").leak());
}

#[gpui_kit::test]
fn undo_works_as_a_command_right_after_submit(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = install(&mut app, "review-undo");
    let chat = app.new_chat("undone", &[question()]);
    app.with(&chat, |v, _, cx| v.send("Column", cx));
    answer(&mut app, &tab, &chat);
    // The field is gone from the screen. Its keyboard is the panel's now, not nobody's.
    common::keys("escape", app.cx);
    assert!(!app.draws("extension-panel-open"), "Escape closes the card");
    // From the palette the command finds the panel wherever the keyboard is.
    app.cx.update(|window, cx| window.blur(cx));
    app.run("glint.extensions.undoPanelReply");
    assert!(
        !app.draws("extension-panel-undo"),
        "the reply was taken back"
    );
    goes_on(&mut app, 3000);
    assert!(app.waits(&chat), "nothing was sent");
}

#[gpui_kit::test]
fn a_reply_that_was_not_sent_says_so(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = install(&mut app, "review-unsent");
    let mut script = question();
    script.pop();
    script.extend([
        Step::ReadFor("interrupt".into()),
        Step::Wait("finish".into()),
        Step::Read,
    ]);
    let chat = app.new_chat("stopped", &[script]);
    app.with(&chat, |v, _, cx| v.send("Column", cx));
    answer(&mut app, &tab, &chat);
    app.with(&chat, |v, _, cx| v.stop(cx));
    goes_on(&mut app, 3000);
    let said = tab.read_with(app.cx, |t, cx| t.error(cx).map(str::to_owned));
    glint_agent::fake::open_gate(&app::agent(&project, "stopped"), "finish").expect("the gate");
    assert!(
        said.is_some(),
        "the person is told that the reply did not go"
    );
    app.run("glint.extensions.refreshPanel");
    app.until("the next gesture takes the message away", |app| {
        tab.read_with(app.cx, |t, cx| t.error(cx).is_none())
    });
}

#[gpui_kit::test]
fn typing_goes_on_while_another_question_is_answered(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = install(&mut app, "review-typing");
    let a = app.new_chat("one", &[question()]);
    app.with(&a, |v, _, cx| v.send("First", cx));
    let b = app.new_chat("two", &[question()]);
    app.with(&b, |v, _, cx| v.send("Second", cx));
    app.until("both waiting", |app| {
        rows(&tab, app.cx).iter().filter(|r| r.2).count() == 2
    });
    expand(&mut app, &tab, &a);
    app.click_drawn("panel-input-0");
    common::typed("abc", app.cx);
    let (seen, _sub) = views(&tab, app.cx);
    app.with(&b, |v, _, cx| {
        let q = v.panel_questions().remove(0);
        assert!(v.answer_panel(&q, &[Answer::Choice(vec![1])], cx));
    });
    goes_on(&mut app, 1500);
    assert!(
        seen.borrow().iter().all(|there| *there),
        "the list stays while the extension answers"
    );
    common::typed("def", app.cx);
    app.click_drawn("panel-submit");
    app.cx.executor().advance_clock(Duration::from_secs(4));
    receives(&mut app, "one", "abcdef");
}

#[gpui_kit::test]
fn a_closed_chat_takes_only_its_own_row_away(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = install(&mut app, "review-closed");
    let a = app.new_chat("stays", &[question()]);
    app.with(&a, |v, _, cx| v.send("First", cx));
    let b = app.new_chat("goes", &[question()]);
    app.with(&b, |v, _, cx| v.send("Second", cx));
    app.until("both waiting", |app| {
        rows(&tab, app.cx).iter().filter(|r| r.2).count() == 2
    });
    let content = tab.read_with(app.cx, |t, _| t.content().clone());
    let seen: Rc<RefCell<Vec<Vec<String>>>> = Rc::default();
    let log = seen.clone();
    let _sub = app.cx.update(|_, cx| {
        cx.observe(&content, move |data, cx| {
            let view = data.read(cx).view.clone();
            let rows = view.iter().flat_map(|v| &v.sections).flat_map(|s| &s.rows);
            log.borrow_mut()
                .push(rows.map(|r| r.title.clone()).collect())
        })
    });
    app.close(b);
    app.until("the closed chat's row goes", |app| {
        rows(&tab, app.cx).len() == 1
    });
    goes_on(&mut app, 500);
    let seen = seen.borrow();
    assert!(!seen.is_empty(), "the panel changed");
    assert!(
        seen.iter().all(|rows| rows == &["First"]),
        "its row went at once, and the other one never did: {seen:?}"
    );
}

#[gpui_kit::test]
fn a_saved_file_does_not_blank_a_task_panel(cx: &mut TestAppContext) {
    let project = Project::new(&[("notes.txt", "one\n")]);
    let dir = project.path(".glint/tasks/001-cold");
    std::fs::create_dir_all(&dir).expect("task folder");
    glint_tasks::json::create(
        &dir,
        1,
        "---\nstage: inbox\nautostart: false\n---\n# Cold task",
        None,
    )
    .expect("a task");
    project.commit();
    cx.executor().allow_parking();
    let mut options = common::options();
    options.watch = true;
    let (workspace, cx) = common::window(None, options, cx);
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
    let store = Installed::new("review-saved");
    store.add("panel");
    store.read(app.cx);
    app.run("panel.show");
    let tab = tabs(&app.workspace, app.cx).remove(0);
    click("extension-panel-grant", app.cx);
    app.until("the task", |app| {
        rows(&tab, app.cx).iter().any(|r| r.1 == "Cold task")
    });
    goes_on(&mut app, 1000);
    let (seen, _sub) = views(&tab, app.cx);
    project.write("notes.txt", "two\n");
    goes_on(&mut app, 3000);
    assert!(
        seen.borrow().iter().all(|there| *there),
        "no task changed, so the list stays: {:?}",
        seen.borrow()
    );
    // What does change the tasks still arrives, and the list stays until it does.
    let task = project.path(".glint/tasks/001-cold/task.json");
    let text = std::fs::read_to_string(&task).expect("the task");
    std::fs::write(&task, text.replace("Cold task", "Warm task")).expect("another title");
    app.until("the new title", |app| {
        rows(&tab, app.cx).iter().any(|r| r.1 == "Warm task")
    });
    // Work starts with the task and reads the folder itself.
    let row = rows(&tab, app.cx).remove(0).0;
    app.click_drawn(format!("extension-row-{row}").leak());
    app.click_drawn("extension-panel-open");
    app.until("Work read the tasks", |app| {
        app.act(|ws, _, _| ws.work_reads() > 0)
    });
    goes_on(&mut app, 500);
    assert!(
        seen.borrow().iter().all(|there| *there),
        "the list never went blank: {:?}",
        seen.borrow()
    );
    assert_eq!(rows(&tab, app.cx).len(), 1);
}
