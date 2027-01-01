//! The SDK example linked just as an extension author would link it. Its
//! only inputs are the demo project's tasks and a stand-in agent's questions.

use crate::demo::Demo;
use crate::scene::{Scene, Step, click_at, click_on, on, scene, step};
use glint_agent::fake::Step as Say;
use glint_agent_ui::agent::chats_list;
use glint_base::tools::Dock;
use glint_extensions::glint::panel::Filter;
use glint_l10n::Locale;
use glint_tabs::items::extension_panel::PanelItem;
use glint_theme::Platform;
use glint_work::host::work_asks::WorkRunner as _;
use gpui_kit::Focusable as _;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};

pub(crate) const LIGHT: &[&str] = &[
    "extension-panel",
    "extension-panel-access",
    "extension-panel-question",
    "extension-panel-empty",
    "extension-panel-loading",
    "extension-panel-error",
    "extension-panel-partial",
    "extension-panel-quick",
    "extension-panel-open",
    "extension-panel-pending",
    "extension-panel-away",
    "extension-panel-several",
    "extension-panel-keys",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Access,
    Loading,
    Empty,
    Error,
    Partial,
    List,
    Question,
}

fn install(page: Page) -> Step {
    step(move |ws, window, cx| {
        glint_app::app::track_workspace(&cx.entity(), window, cx);
        let Some(root) = ws.root(cx) else { return };
        ws.pause_runner();
        ws.trust_workspace(cx);
        let Some(folder) = root.parent() else { return };
        let dir = folder.join("panel-example");
        let source = dir.join("source");
        let store = dir.join("installed");
        let manifest = include_str!(
            "../../../../infra/extensions-registry/examples/panel/glint-extension.json"
        )
        .replace(">=0.13.0", concat!(">=", env!("CARGO_PKG_VERSION")));
        let made = std::fs::create_dir_all(&source)
            .and_then(|()| std::fs::write(source.join("glint-extension.json"), manifest))
            .and_then(|()| {
                std::fs::write(
                    source.join("extension.wasm"),
                    include_bytes!(
                        "../../../glint-extension-host/tests/fixtures/example-panel.wasm"
                    ),
                )
            });
        if let Err(err) = made {
            eprintln!("panel sample: {err}");
            return;
        }
        if let Err(err) =
            glint_extensions::glint::link_folder(&source, &store, &glint_base::extensions::host())
        {
            eprintln!("panel install: {err}");
            return;
        }
        glint_base::extensions::set_glint_extensions_dir(store, cx);
        if page == Page::Empty {
            ws.notifications_mut().clear();
            return;
        }
        for (n, stage, title) in [
            (1, "in-progress", "Open a file beside its diff"),
            (2, "plan", "Remember the last search"),
            (3, "inbox", "Show the active branch"),
        ] {
            let dir = root.join(".glint/tasks").join(format!("{n:03}-example"));
            if let Err(error) = std::fs::create_dir_all(&dir) {
                eprintln!("panel demo folder: {error}");
                return;
            }
            let text = format!("---\nstage: {stage}\nautostart: false\n---\n# {title}");
            if let Err(err) = glint_tasks::json::create(&dir, n, &text, None) {
                eprintln!("panel demo task: {err}");
            }
        }
        ws.follow_own_work(cx);
        ws.notifications_mut().clear();
    })
}

fn wait(steps: &mut Vec<Step>) {
    // The component answers between frames on the extension thread.
    steps.extend((0..20).map(|_| step(|_, _, _| std::thread::sleep(Duration::from_millis(15)))));
}

/// A turn that says why it asks, then puts `questions` to the person.
fn asks(questions: &Value) -> Vec<Say> {
    let said = "The caret can jump in two places: when a line is longer than the window, and when \
                you go to a definition far away. Both look at the same setting today, so whatever \
                is chosen here holds for the terminal too, and for every window that is open. \
                Nothing else in the editor reads it.";
    vec![
        Say::Say(
            json!({"type": "assistant", "message": {"id": "m1", "content": [
                {"type": "text", "text": said}]}})
            .to_string(),
        ),
        Say::Say(
            json!({"type": "control_request", "request_id": "ask-1", "request": {
                "subtype": "can_use_tool", "tool_name": "AskUserQuestion", "tool_use_id": "q1",
                "input": {"questions": questions}}})
            .to_string(),
        ),
    ]
}

/// Three chats at once: one asks a single question and recommends an answer, one asks three
/// questions, and one is at work.
fn chats(locale: Locale) -> Vec<Step> {
    let option = |label: &str, about: &str| json!({"label": label, "description": about});
    let single = json!([{"question": "Where should the caret stop gliding?", "header": "Caret",
        "multiSelect": false, "options": [
            option("Only in long lines", "The glide stays everywhere else."),
            option("Everywhere", "The caret always jumps."),
            option("As the system says (Recommended)", "Reduce Motion decides.")]}]);
    let several = json!([
        {"question": "Which parts should the notes have?", "header": "Parts",
            "multiSelect": true, "options": [
                option("What is new", "One line for each feature."),
                option("What was fixed", "Only what people met."),
                option("For extension authors", "")]},
        {"question": "How long may they be?", "header": "Length", "multiSelect": false,
            "options": [option("One screen", ""), option("As long as it takes", "")]},
        {"question": "Add pictures?", "header": "Pictures", "multiSelect": false,
            "options": [option("Yes", ""), option("No", "")]}
    ]);
    let words = if locale == Locale::Ru {
        [
            "Каретка и «Уменьшение движения»",
            "Собери заметки о выпуске",
            "Раздели страницу настроек",
        ]
    } else {
        [
            "Make the caret respect Reduce Motion",
            "Write the release notes",
            "Split the settings page",
        ]
    };
    let mut steps = vec![step(move |ws, window, cx| {
        let Some(root) = ws.root(cx) else { return };
        let turns = [
            asks(&single),
            asks(&several),
            vec![Say::Wait("never".into())],
        ];
        for (n, (title, turn)) in words.into_iter().zip(turns).enumerate() {
            let dir = root.with_file_name(format!("panel-chat-{n}"));
            let Some(script) = super::chat::shot_script(&dir, &format!("panel-{n}"), turn) else {
                return;
            };
            ws.new_chat_in_front(window, cx).update(cx, |chat, cx| {
                chat.set_program(&script.display().to_string(), window, cx);
                chat.send(title, cx);
            });
        }
    })];
    steps.extend((0..4).map(|_| {
        step(|_, _, cx| {
            std::thread::sleep(Duration::from_millis(250));
            for chat in chats_list::chats(cx).read(cx).live() {
                chat.update(cx, |chat, cx| chat.pump(cx));
            }
        })
    }));
    steps
}

/// Opens the row whose title has `text`.
fn open(text: &'static str) -> Step {
    step(move |ws, window, cx| {
        for tab in ws.items_of::<PanelItem>(cx) {
            let Some(view) = tab.read(cx).view(cx) else {
                continue;
            };
            let mut rows = view.sections.iter().flat_map(|s| &s.rows);
            match rows.find(|row| row.title.contains(text)) {
                Some(row) => tab.update(cx, |tab, cx| tab.reveal(row.id.clone(), window, cx)),
                None => println!("extension panel: no row has {text:?} in its title"),
            }
        }
    })
}

/// Gives the list the keyboard.
fn focus() -> Step {
    step(|ws, window, cx| {
        for tab in ws.items_of::<PanelItem>(cx) {
            let focus = tab.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
    })
}

fn key(name: &'static str) -> Step {
    step(move |_, window, cx| {
        window.defer(cx, move |window, cx| {
            match gpui_kit::Keystroke::parse(name) {
                Ok(key) => drop(window.dispatch_keystroke(key, cx)),
                Err(err) => println!("extension panel: {name}: {err}"),
            }
        });
    })
}

/// Filters with the mark of an agent and its number, as a panel of chats has them.
fn marks() -> Step {
    step(|ws, _, cx| {
        for tab in ws.items_of::<PanelItem>(cx) {
            let content = tab.read(cx).content().clone();
            content.update(cx, |content, cx| {
                let Some(view) = &mut content.view else {
                    return;
                };
                let view = Arc::make_mut(view);
                let targets: Vec<_> = view
                    .sections
                    .iter()
                    .flat_map(|s| &s.rows)
                    .filter_map(|row| row.target.clone())
                    .take(2)
                    .collect();
                for (n, target) in targets.into_iter().enumerate() {
                    view.filters.push(Filter {
                        id: format!("agent-{n}"),
                        label: "Claude Code".into(),
                        count: Some(if n == 0 { 2 } else { 130 }),
                        target: Some(target),
                        selected: false,
                    });
                }
                cx.notify();
            });
        }
    })
}

/// The panel at work with three chats, then `more`, each step given the time to be answered.
fn at_work(demo: &Demo, name: &'static str, locale: Locale, width: f32, more: Vec<Step>) -> Scene {
    let files = demo.open_files.clone();
    let mut steps = vec![step(move |ws, w, cx| files(ws, w, cx)), install(Page::List)];
    steps.extend(chats(locale));
    wait(&mut steps);
    steps.push(step(move |ws, window, cx| {
        ws.notifications_mut().clear();
        ws.set_dock_size(Dock::Right, width, cx);
        ws.run_command("panel.show", window, cx);
    }));
    steps.push(click_on("extension-panel-grant"));
    wait(&mut steps);
    // Nothing waits after the last one: a reply goes in two and a half seconds of the scene's
    // clock, and its picture is of the time before.
    let last = more.len().saturating_sub(1);
    for (n, one) in more.into_iter().enumerate() {
        steps.push(one);
        if n < last {
            wait(&mut steps);
        }
    }
    Scene {
        fresh: true,
        signed_in: true,
        locale,
        ..scene(name, steps)
    }
}

pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let panel = |name, page: Page, width: f32| {
        let files = demo.open_files.clone();
        let mut steps = vec![step(move |ws, w, cx| files(ws, w, cx)), install(page)];
        if page == Page::Question {
            steps.extend(super::chat::question_steps());
        }
        wait(&mut steps);
        steps.push(step(move |ws, window, cx| {
            ws.notifications_mut().clear();
            ws.set_dock_size(Dock::Right, width, cx);
            ws.run_command("panel.show", window, cx);
        }));
        if !matches!(page, Page::Access | Page::Loading | Page::Error) {
            steps.push(click_on("extension-panel-grant"));
            wait(&mut steps);
            if page == Page::Question {
                steps.push(step(|ws, window, cx| {
                    for tab in ws.items_of::<PanelItem>(cx) {
                        let Some(view) = tab.read(cx).view(cx) else {
                            continue;
                        };
                        if let Some(row) = view
                            .sections
                            .iter()
                            .flat_map(|s| &s.rows)
                            .find(|row| row.reply.is_some())
                        {
                            tab.update(cx, |tab, cx| tab.reveal(row.id.clone(), window, cx));
                        }
                    }
                }));
                wait(&mut steps);
            }
        }
        // Hold the transient states still for one frame. The other scenes
        // exercise the installed example, including its native reply form.
        if matches!(page, Page::Loading | Page::Error | Page::Partial) {
            steps.push(step(move |ws, _, cx| {
                for tab in ws.items_of::<PanelItem>(cx) {
                    let data = tab.read(cx).content().clone();
                    data.update(cx, |data, cx| {
                        data.permissions.clear();
                        data.error = match page {
                            Page::Error => {
                                Some("The panel could not load. Try refreshing it.".into())
                            }
                            Page::Partial => Some("Some sources are unavailable.".into()),
                            _ => None,
                        };
                        cx.notify();
                    });
                }
            }));
        }
        Scene {
            fresh: true,
            signed_in: true,
            ..scene(name, steps)
        }
    };
    // The section is folded by its heading before the reply goes: no wait between the two.
    let mut away = at_work(
        demo,
        "extension-panel-away",
        Locale::En,
        360.,
        vec![focus(), key("j"), key("enter")],
    );
    away.steps.push(click_at(1121., 167.));
    vec![
        panel("extension-panel-access", Page::Access, 360.),
        panel("extension-panel", Page::List, 360.),
        panel("extension-panel-question", Page::Question, 400.),
        panel("extension-panel-empty", Page::Empty, 360.),
        panel("extension-panel-loading", Page::Loading, 360.),
        panel("extension-panel-error", Page::Error, 360.),
        panel("extension-panel-partial", Page::Partial, 360.),
        Scene {
            locale: Locale::Ru,
            ..panel("ru-extension-panel", Page::List, 360.)
        },
        Scene {
            locale: Locale::Ru,
            ..panel("narrow-extension-panel", Page::Question, 240.)
        },
        on(
            Platform::Windows,
            panel("win-extension-panel", Page::List, 360.),
        ),
        on(
            Platform::Linux,
            panel("linux-extension-panel", Page::List, 360.),
        ),
        at_work(
            demo,
            "extension-panel-quick",
            Locale::En,
            360.,
            vec![marks(), focus(), key("j")],
        ),
        at_work(
            demo,
            "extension-panel-open",
            Locale::En,
            360.,
            vec![open("caret"), focus()],
        ),
        at_work(
            demo,
            "extension-panel-pending",
            Locale::En,
            360.,
            vec![focus(), key("j"), key("enter")],
        ),
        at_work(
            demo,
            "extension-panel-several",
            Locale::En,
            360.,
            vec![
                open("notes"),
                focus(),
                key("1"),
                key("2"),
                click_on("panel-submit"),
            ],
        ),
        at_work(
            demo,
            "extension-panel-keys",
            Locale::En,
            360.,
            vec![open("notes"), focus(), key("shift-/")],
        ),
        at_work(
            demo,
            "ru-extension-panel-open",
            Locale::Ru,
            360.,
            vec![open("Каретка")],
        ),
        at_work(
            demo,
            "ru-extension-panel-keys",
            Locale::Ru,
            360.,
            vec![open("Каретка"), focus(), key("?")],
        ),
        at_work(
            demo,
            "narrow-extension-panel-pending",
            Locale::Ru,
            240.,
            vec![focus(), key("j"), key("enter")],
        ),
        at_work(
            demo,
            "narrow-extension-panel-quick",
            Locale::Ru,
            240.,
            vec![marks(), focus(), key("j")],
        ),
        away,
        on(
            Platform::Windows,
            at_work(
                demo,
                "win-extension-panel-keys",
                Locale::En,
                360.,
                vec![open("caret"), focus(), key("?")],
            ),
        ),
        on(
            Platform::Linux,
            at_work(
                demo,
                "linux-extension-panel-open",
                Locale::En,
                360.,
                vec![open("caret")],
            ),
        ),
    ]
}
