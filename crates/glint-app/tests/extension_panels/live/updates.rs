//! What stays on the screen, and what still works, while the sources change and the extension
//! draws its next view.
use super::*;
use glint_agent_ui::agent::panel::Answer;
use glint_base::panel::StateFile;
use glint_tabs::items::extension_panel::{Gesture, Interaction};
use glint_work::host::work_asks::WorkWindow as _;
use gpui_kit::Focusable as _;
use std::cell::RefCell;
use std::rc::Rc;

const GONE: &str = "This request is no longer available.";

fn error(tab: &Entity<PanelItem>, app: &mut App) -> Option<String> {
    tab.read_with(app.cx, |tab, cx| tab.error(cx).map(str::to_owned))
}

/// Whether the panel itself has the keyboard, so that letters are its keys.
fn listens(tab: &Entity<PanelItem>, app: &mut App) -> bool {
    common::frame(app.cx);
    let focus = tab.read_with(app.cx, |tab, cx| tab.focus_handle(cx));
    app.cx.update(|window, _| focus.is_focused(window))
}

/// A trusted window on `project` that shows no Work, so a panel reads the tasks itself.
fn without_work<'a>(project: &'a Project, cx: &'a mut TestAppContext) -> App<'a> {
    cx.executor().allow_parking();
    let mut options = common::options();
    options.watch = true;
    let (workspace, cx) = common::window(None, options, cx);
    common::settings(
        r#"{"glint.agents.mainChat":false,"glint.layout.left":["files"],"glint.layout.right":["outline"]}"#,
        cx,
    );
    let mut app = App {
        project,
        workspace,
        cx,
    };
    app.act(|ws, w, cx| ws.open_project(project.root(), w, cx));
    common::trust(&app.workspace, app.cx);
    app
}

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

pub(super) fn expand(app: &mut App, tab: &Entity<PanelItem>, chat: &Entity<AgentView>) {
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
fn undo_gives_the_keyboard_back_to_the_field(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = install(&mut app, "review-again");
    let chat = app.new_chat("corrected", &[question()]);
    app.with(&chat, |v, _, cx| v.send("Column", cx));
    expand(&mut app, &tab, &chat);
    app.click_drawn("panel-input-0");
    common::typed("abc", app.cx);
    common::keys("enter", app.cx);
    assert!(app.draws("extension-panel-undo"));
    assert!(listens(&tab, &mut app), "the panel's keys work meanwhile");
    app.run("glint.extensions.undoPanelReply");
    assert!(!app.draws("extension-panel-undo"));
    common::typed("def", app.cx);
    common::keys("enter", app.cx);
    assert!(app.draws("extension-panel-undo"));
    app.cx.executor().advance_clock(Duration::from_secs(4));
    receives(&mut app, "corrected", "abcdef");
    app.until("the answered question leaves", |app| {
        rows(&tab, app.cx).iter().all(|r| !r.2)
    });
    assert!(
        listens(&tab, &mut app),
        "a reply that went does not give the keyboard back"
    );
}

#[gpui_kit::test]
fn an_answer_from_elsewhere_does_not_turn_typing_into_panel_keys(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = install(&mut app, "review-elsewhere");
    let chat = app.new_chat("elsewhere", &[question()]);
    app.with(&chat, |v, _, cx| v.send("Column", cx));
    expand(&mut app, &tab, &chat);
    app.click_drawn("panel-input-0");
    common::typed("abc", app.cx);
    app.with(&chat, |v, _, cx| {
        let q = v.panel_questions().remove(0);
        assert!(v.answer_panel(&q, &[Answer::Choice(vec![1])], cx));
    });
    app.until("the question leaves", |app| {
        rows(&tab, app.cx).iter().all(|r| !r.2)
    });
    assert!(
        !listens(&tab, &mut app),
        "the rest of the sentence is not for the panel"
    );
}

#[gpui_kit::test]
fn an_extensions_error_does_not_hide_what_came_of_a_gesture(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let store = Installed::new("review-error");
    store.add("panel");
    let file = StateFile::new(&store.0, "panel", "panel.show").expect("the panel's data");
    file.save(&json!({"scope":"all"})).expect("a state");
    let folder = store.0.join("panel-state/panel");
    let mut inside = folder.read_dir().expect("a folder");
    let path = inside.next().expect("a panel").expect("its path").path();
    // Nothing the extension is asked for can work while its state cannot be read.
    std::fs::write(path.join("state.json"), "{").expect("broken data");
    store.read(app.cx);
    app.run("panel.show");
    click("extension-panel-grant", app.cx);
    let tab = tabs(&app.workspace, app.cx).remove(0);
    app.until("the extension's error", |app| error(&tab, app).is_some());
    let own = error(&tab, &mut app);
    let content = tab.read_with(app.cx, |tab, _| tab.content().clone());
    app.cx.update(|window, cx| {
        let window = window.window_handle();
        content.update(cx, |content, cx| {
            cx.emit(Gesture {
                window,
                revision: content.revision,
                action: Interaction::Open("chat-0".into()),
            })
        })
    });
    assert_eq!(error(&tab, &mut app).as_deref(), Some(GONE));
    // Another chat asks the extension again, and it fails again.
    let chat = app.new_chat("later", &[question()]);
    app.with(&chat, |v, _, cx| v.send("Column", cx));
    app.until("the question", |app| app.waits(&chat));
    goes_on(&mut app, 1000);
    assert_eq!(error(&tab, &mut app).as_deref(), Some(GONE));
    app.run("panel.show");
    app.run("glint.extensions.refreshPanel");
    app.until("the extension's error is still there", |app| {
        error(&tab, app) == own
    });
}

#[gpui_kit::test]
fn opening_another_folder_does_not_hide_that_a_reply_did_not_go(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let other = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = install(&mut app, "review-moved");
    let chat = app.new_chat("left", &[question()]);
    app.with(&chat, |v, _, cx| v.send("Column", cx));
    answer(&mut app, &tab, &chat);
    // No window may show the panel until the person trusts the new folder.
    app.act(|ws, w, cx| ws.open_project(other.root(), w, cx));
    common::settle(app.cx);
    common::trust(&app.workspace, app.cx);
    app.run("panel.show");
    let tab = tabs(&app.workspace, app.cx).remove(0);
    app.until("the panel of the new folder", |app| {
        tab.read_with(app.cx, |tab, cx| tab.view(cx).is_some())
    });
    assert_eq!(error(&tab, &mut app).as_deref(), Some(GONE));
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
    app.until("the other question leaves", |app| {
        rows(&tab, app.cx).iter().filter(|r| r.2).count() == 1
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
    let mut app = without_work(&project, cx);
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

#[gpui_kit::test]
fn a_change_while_old_tasks_are_read_is_read_too(cx: &mut TestAppContext) {
    let task = "tasks/001-old/task.md";
    let project = Project::new(&[(task, "---\nstage: inbox\n---\n# Old\n")]);
    let mut app = without_work(&project, cx);
    let path = project.path(task);
    // Only the read tells that the tasks are in the folder of an earlier Glint.
    let again = app.act(|ws, _, cx| {
        ws.read_panel_tasks(cx);
        assert!(!ws.work().panel_snapshot_expired());
        ws.work_files_changed(&[glint_project::ProjectEvent::Modified { path }], cx);
        ws.work().panel_snapshot_expired()
    });
    assert!(again, "the read may have missed the change");
}
