//! New Task from text: the text step, the agent's answer read into the form, the form made from the
//! text when the agent fails, and a change by text that keeps hand edits.
//!
//! The agent is not run here: the dialog asks for it with [`NewTaskEvent::Assemble`] and gets
//! its answer through [`NewTaskDialog::assembled`], as the window gives it. The window's side
//! (the one-shot through a stand-in command) is `crates/glint-app/tests/work.rs`.

extern crate gpui_kit as gpui;

use crate::common;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use common::*;
use glint_agent::one_shot::Failure;
use glint_tasks::roles::{Role, RoleDefaults};
use glint_tasks::{Config, Stage};
use glint_work_ui::assemble::{Form, PROMPT};
use glint_work_ui::new_task::{NewTaskDialog, NewTaskEvent, NewTaskOptions, Step};
use glint_work_ui::picks::MachinePick;
use glint_work_ui::places::{Load, Says};
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};
use serde_json::{Value, json};

type Events = Rc<RefCell<Vec<NewTaskEvent>>>;

fn options() -> NewTaskOptions {
    NewTaskOptions {
        stage: Stage::Inbox,
        stage_chosen: false,
        agents: vec![("claude".into(), "Claude".into())],
        roles: RoleDefaults {
            default: "claude".into(),
            ..RoleDefaults::default()
        },
        autostart: true,
        config: Config::legacy(),
        assembler: "Claude Code".into(),
        machines: Vec::new(),
        auto: Vec::new(),
        roles_config: Default::default(),
    }
}

const TEXT: &str = "https://youtrack.example/issue/ADM-12\nКарточка из чата открывает только чат\nСкрин: ~/shots/card.png";

/// New Task with the keyboard in it, as the window opens it.
fn shown(
    cx: &mut TestAppContext,
    options: NewTaskOptions,
) -> (AnyWindowHandle, Entity<NewTaskDialog>) {
    let (window, dialog) = open(cx, |window, cx| NewTaskDialog::new(options, window, cx));
    with_window(cx, window, &dialog, |dialog, window, cx| {
        dialog.focus_first(window, cx)
    });
    settle(cx, window);
    (window, dialog)
}

/// Types `text` into New Task, sends it by Enter and waits for the agent.
fn sent(
    cx: &mut TestAppContext,
    options: NewTaskOptions,
    text: &str,
) -> (AnyWindowHandle, Entity<NewTaskDialog>, Events) {
    let (window, dialog) = shown(cx, options);
    let events = record(cx, &dialog);
    type_text(cx, window, text);
    press(cx, window, "enter");
    settle(cx, window);
    assert_eq!(cx.update(|cx| dialog.read(cx).step()), Step::Assembling);
    (window, dialog, events)
}

/// What the agent was asked last.
fn asked(events: &Events) -> String {
    match events.borrow().last() {
        Some(NewTaskEvent::Assemble(prompt)) => prompt.clone(),
        other => panic!("the agent is asked, got {other:?}"),
    }
}

fn answer(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    dialog: &Entity<NewTaskDialog>,
    answer: Result<&str, Failure>,
) {
    let answer = answer.map(str::to_owned);
    with_window(cx, window, dialog, |dialog, window, cx| {
        dialog.assembled(answer, window, cx)
    });
    settle(cx, window);
    assert_eq!(cx.update(|cx| dialog.read(cx).step()), Step::Form);
}

/// The form as it stands, and the line under it.
fn form(cx: &mut TestAppContext, dialog: &Entity<NewTaskDialog>) -> (Form, Option<String>) {
    cx.update(|cx| {
        let dialog = dialog.read(cx);
        (dialog.form(cx), dialog.note().map(str::to_owned))
    })
}

fn failure(reason: &str, sign_in: bool) -> Failure {
    Failure {
        reason: reason.into(),
        sign_in,
    }
}

/// The text goes to the agent with the assembling prompt, and its JSON fills the form; nothing is
/// made before Create. A title that is a link is taken from the text, and an agent that failed or
/// did not answer with a task leaves the form made from the text: one red line says which.
#[gpui_kit::test]
fn the_answer_fills_the_form(cx: &mut TestAppContext) {
    let filled = |title: &str, description: &str, context: &[&str], stage| Form {
        title: title.into(),
        description: description.into(),
        context: context.iter().map(|item| (*item).to_owned()).collect(),
        stage,
        machine: None,
    };
    let links = ["https://youtrack.example/issue/ADM-12", "~/shots/card.png"];
    let title = "Карточка из чата открывает только чат";
    let from_text = || filled(title, TEXT, &links, Stage::Plan);
    let told = r#"Here it is:
```json
{"title": "Карточка не открывает панель задачи",
 "description": "Клик открывает чат. Нужна панель задачи.",
 "context": ["https://youtrack.example/issue/ADM-12", "~/shots/card.png"],
 "stage": "in-progress"}
```"#;
    let a_link = r#"{"title": "https://youtrack.example/issue/ADM-12", "description": "A card opens the chat.", "stage": "inbox"}"#;
    let odd = r#"{"title": " Fix it ", "context": " ~/a.png ", "stage": "done"}"#;
    #[rustfmt::skip]
    let cases = [
        (Ok(told), filled("Карточка не открывает панель задачи", "Клик открывает чат. Нужна панель задачи.",
            &links, Stage::InProgress), None),
        (Ok(odd), filled("Fix it", "", &["~/a.png"], Stage::Plan), None),
        (Ok(a_link), filled(title, "A card opens the chat.", &[], Stage::Inbox),
            Some("Claude Code gave a link as the title: the title is taken from your text")),
        (Ok("Sure! I can help with that."), from_text(),
            Some("Claude Code did not answer with a task: the form is filled from your text")),
        (Err(failure("not signed in", true)), from_text(),
            Some("Claude Code is not signed in: the form is filled from your text")),
        (Err(failure("no network", false)), from_text(),
            Some("Claude Code could not fill in the task (no network): the form is filled from your text")),
    ];
    for (told, filled, note) in cases {
        let (window, dialog, events) = sent(cx, options(), TEXT);
        assert_eq!(asked(&events), format!("{PROMPT}\n\nThe text:\n\n{TEXT}"));
        answer(cx, window, &dialog, told);
        assert_eq!(form(cx, &dialog), (filled, note.map(str::to_owned)));
        assert_eq!(drawn(cx, window, "new-task-note"), note.is_some());
        assert_eq!(events.borrow().len(), 1, "nothing is made before Create");
    }

    // The links stand under the description that is written.
    let (window, dialog, _) = sent(cx, options(), TEXT);
    answer(cx, window, &dialog, Ok(told));
    let description = cx.update(|cx| dialog.read(cx).fields(cx).description);
    let list = "Context:\n- https://youtrack.example/issue/ADM-12\n- ~/shots/card.png";
    let whole = format!("Клик открывает чат. Нужна панель задачи.\n\n{list}");
    assert_eq!(description, whole);
}

/// A change by text refills the form, but a field edited by hand is kept unless the line names it.
/// A change the agent could not make leaves the form as it was and says so.
#[gpui_kit::test]
fn a_change_keeps_hand_edits(cx: &mut TestAppContext) {
    let (window, dialog, events) = sent(cx, options(), TEXT);
    let first = r#"{"title": "Card opens the chat", "description": "First.", "stage": "plan"}"#;
    answer(cx, window, &dialog, Ok(first));
    press(cx, window, "end");
    type_text(cx, window, " (mine)");
    let change = |cx: &mut TestAppContext, line: &str, told: Result<&str, Failure>| {
        click(cx, window, "new-task-change");
        type_text(cx, window, line);
        press(cx, window, "enter");
        settle(cx, window);
        let prompt = asked(&events);
        answer(cx, window, &dialog, told);
        let (form, note) = form(cx, &dialog);
        (prompt, [form.title, form.description], note)
    };

    let everywhere =
        r#"{"title": "On every OS", "description": "First. Windows too.", "stage": "plan"}"#;
    let (prompt, filled, note) = change(cx, "it happens on Windows too", Ok(everywhere));
    let (_, prompt) = prompt
        .split_once("The task as it stands, as JSON:\n\n")
        .expect("the form");
    let (form, line) = prompt.split_once("\n\n").expect("what to change");
    let mine = json!({
        "title": "Card opens the chat (mine)", "description": "First.", "context": [], "stage": "plan", "machine": null,
    });
    assert_eq!(serde_json::from_str::<Value>(form).ok(), Some(mine));
    let asks = "Change it as this line says, and keep the rest:\n\nit happens on Windows too";
    assert_eq!(line, asks);
    assert_eq!(
        filled,
        ["Card opens the chat (mine)", "First. Windows too."]
    );
    assert_eq!(note, None);

    let failures = [
        (
            Err(failure("no network", false)),
            "could not fill in the task (no network)",
        ),
        (Err(failure("no network", true)), "is not signed in"),
        (Ok("Sure!"), "did not answer with a task"),
    ];
    // The line still stands in its field: Enter sends it again.
    let mut line = "make the title shorter";
    for (told, why) in failures {
        let (_, filled, note) = change(cx, line, told);
        assert_eq!(
            filled,
            ["Card opens the chat (mine)", "First. Windows too."]
        );
        let said = format!("The change was not made: Claude Code {why}");
        assert_eq!(note, Some(said));
        line = "";
    }
    let shorter = r#"{"title": "Card opens chat", "description": "First. Windows too."}"#;
    let (_, filled, note) = change(cx, "", Ok(shorter));
    assert_eq!(filled, ["Card opens chat", "First. Windows too."]);
    assert_eq!(note, None);
}

/// Files dropped or pasted on New Task are attachments shown as chips, not paths in its text; the
/// agent gets their names, and Create carries them.
#[gpui_kit::test]
fn dropped_files_become_attachments(cx: &mut TestAppContext) {
    let (window, dialog) = shown(cx, options());
    let events: Events = record(cx, &dialog);
    type_text(cx, window, "The card opens the chat");
    let paths = ["/tmp/card.png", "/tmp/b.log"].map(PathBuf::from);
    // The same file dropped again is attached once.
    for paths in [&paths[..], &paths[..1]] {
        let paths = paths.to_vec();
        cx.update(|cx| dialog.update(cx, |dialog, cx| dialog.attach_paths(paths, cx)));
    }
    frame(cx, window);
    assert!(drawn(cx, window, "new-task-attachments"));
    let text = cx.update(|cx| dialog.read(cx).problem(cx));
    assert_eq!(text, "The card opens the chat");
    press(cx, window, "enter");
    settle(cx, window);
    let prompt = asked(&events);
    assert!(prompt.ends_with("\n- card.png\n- b.log"), "{prompt}");

    // × takes one off; Create carries the rest.
    cx.update(|cx| {
        dialog.update(cx, |dialog, cx| {
            dialog.remove_attachment(Path::new("/tmp/b.log"), cx)
        })
    });
    let told = r#"{"title": "Card opens chat", "description": "See card.png."}"#;
    answer(cx, window, &dialog, Ok(told));
    let attached = cx.update(|cx| dialog.read(cx).fields(cx).attachments);
    assert_eq!(attached, [PathBuf::from("/tmp/card.png")]);
}

/// While the agent assembles, the status line stays inside the dialog: a long agent name
/// moves "Esc stops it" to the next line instead of past the dialog's edge (the
/// owner's screenshot of 2026-12-17 showed it cut at "Esc st").
#[gpui_kit::test]
fn the_esc_hint_stays_inside_the_dialog(cx: &mut TestAppContext) {
    let long = NewTaskOptions {
        assembler: "Claude Code · the profile with a very long name for work at the office".into(),
        ..options()
    };
    let (window, _, _) = sent(cx, long, TEXT);
    let dialog = bounds(cx, window, "new-task").expect("the dialog");
    let hint = bounds(cx, window, "new-task-esc-hint").expect("the hint");
    assert!(
        hint.right() <= dialog.right() && hint.size.width > gpui_kit::px(0.),
        "the hint {hint:?} goes past the dialog {dialog:?}"
    );
}

/// New Task from text fills Where only when the text names a machine; the agent is shown the
/// machines and may name one by its id or its name.
#[gpui_kit::test]
fn text_names_the_machine(cx: &mut TestAppContext) {
    let machines = [("auto", "Auto"), ("local", "This Mac"), ("pc", "Home PC")];
    for (named, machine) in [
        (r#""pc""#, Some("pc")),
        (r#""home pc""#, Some("pc")),
        (r#""local""#, Some("local")),
        // One that is not set up here, and none.
        (r#""laptop""#, None),
        (r#""auto""#, None),
        ("null", None),
    ] {
        let options = NewTaskOptions {
            machines: machines
                .map(|(id, name)| MachinePick::new(id, name, ""))
                .to_vec(),
            ..options()
        };
        let (window, dialog, events) = sent(cx, options, "Fix the import on the home PC");
        let prompt = asked(&events);
        let list = "\n\nMachines:\n- `local`: This Mac\n- `pc`: Home PC\n\nThe text:";
        assert!(prompt.contains(list), "{prompt}");
        let told = format!(r#"{{"title": "Fix the import", "machine": {named}}}"#);
        answer(cx, window, &dialog, Ok(&told));
        let runs_on = cx.update(|cx| dialog.read(cx).fields(cx).machine);
        assert_eq!(runs_on.as_deref(), machine, "{named}");
    }
}

/// Where says at once that an agent which starts only here cannot go to another machine, as the
/// agents are chosen, and Auto names the machine it would take now.
#[gpui_kit::test]
fn where_follows_the_chosen_agents(cx: &mut TestAppContext) {
    let machines = [("auto", "Auto"), ("local", "This Mac"), ("pc", "Home PC")];
    let options = NewTaskOptions {
        machines: machines
            .map(|(id, name)| MachinePick::new(id, name, ""))
            .to_vec(),
        // The PC is freer, so it is the one that Auto would take now.
        auto: vec![
            ("local".into(), Says::Room(Load { busy: 1, limit: 2 })),
            ("pc".into(), Says::Room(Load { busy: 0, limit: 4 })),
        ],
        roles_config: glint_work_ui::RolesConfig {
            agents: [("claude", "Claude"), ("cursor", "Cursor")]
                .map(|(id, name)| (id.into(), name.into()))
                .to_vec(),
            only_here: vec!["cursor".into()],
            ..Default::default()
        },
        ..options()
    };
    let (_, dialog) = shown(cx, options);
    let choices = |cx: &mut TestAppContext| {
        cx.update(|cx| dialog.read(cx).where_choices(glint_l10n::Locale::En))
    };
    let auto = |cx: &mut TestAppContext| choices(cx)[0].1.clone();
    assert!(choices(cx).iter().all(|(.., can)| *can));
    assert_eq!(auto(cx), "Auto · now: Home PC");
    cx.update(|cx| {
        dialog.update(cx, |dialog, cx| {
            dialog.set_role(Role::Build, Some("cursor".into()), cx);
        });
    });
    let cannot: Vec<_> = choices(cx).into_iter().filter(|(.., can)| !can).collect();
    assert_eq!(cannot.len(), 1);
    assert!(
        cannot[0]
            .1
            .starts_with("Home PC · Cursor runs only on this")
    );
    assert_eq!(auto(cx), "Auto · now: This Mac");
}
