//! Chats an agent starts and a project's main chat.

use glint_app::workspace::work_asks::*;
use std::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use glint_base::tools::ToolId;
use glint_theme::Platform;
use gpui_kit::{App, px};

use super::chat::shot_script;
use crate::demo::Demo;
use crate::scene::{Scene, Step, StepFn, on, scene, shot_chats, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    // Chats an agent starts.
    "child-chats-working",
    "child-chats-work",
    "child-chats-child",
    "child-chats-told",
    "child-chats-held",
    // The project's main chat.
    "main-chat-empty",
    "main-chat-working",
    "main-chat-row-menu",
    "main-chat-waiting",
];

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let open_files = &demo.open_files;
    let mut scenes = Vec::new();
    scenes.extend(child_chats_scenes(open_files));
    scenes.extend(main_chat_scenes(open_files));
    scenes
}

/// What a scene of chats an agent starts shows.
#[derive(Clone, Copy, PartialEq)]
enum ChildShot {
    /// The parent at work: one chat it started needs the person, the other works; Chats beside
    /// it has both under their parent.
    Working,
    /// The same with Work's list in place of Chats, its chats of no task open.
    Work,
    /// The one that needs the person, in front, with what its parent wrote to it later.
    Child,
    /// One finished, and its reply went to the parent, which went on.
    Told,
    /// The person stopped the parent: what came of the chats, one finished and one failed,
    /// waits over the field.
    Held,
}

/// Chats an agent starts: Claude Code hands a flaky test to a chat of its own and to Codex.
fn child_chats_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    let shots = [
        ("child-chats-working", ChildShot::Working),
        ("child-chats-work", ChildShot::Work),
        ("child-chats-child", ChildShot::Child),
        ("child-chats-told", ChildShot::Told),
        ("child-chats-held", ChildShot::Held),
    ];
    shots
        .into_iter()
        .map(|(name, shot)| Scene {
            signed_in: true,
            ..scene(name, child_chats_steps(open_files, shot))
        })
        .collect()
}

fn child_chats_steps(open_files: &Arc<StepFn>, shot: ChildShot) -> Vec<Step> {
    use glint_agent::children::server::Request;
    use glint_agent::children::tools::{self, Call, Start};
    use glint_agent::fake::{self, Step as Say};
    use glint_agent_ui::agent::{chats_list, children};

    const REVIEW: &str = "Review the login test";
    const READ: &str = "Read the session code";
    const REVIEW_PROMPT: &str = "Read tests/login.rs and find out why the test fails now and then. Run it as often as \
         you need, change nothing, and answer with the cause.";
    const READ_PROMPT: &str = "Read src/session.rs and say what in it depends on the clock.";
    const CAUSE: &str = "The test compares **whole seconds**: a login that crosses a second's \
                         edge gets another expiry than the test works out.\n\n\
                         - `tests/login.rs`, line 48: `now()` is read a second time\n\
                         - 6 of 400 runs failed, each at a second's edge";

    let claude_says = |text: &str| {
        Say::Say(
            serde_json::json!({"type": "assistant", "message": {"id": "m1", "content": [
                {"type": "text", "text": text}]}})
            .to_string(),
        )
    };
    let claude_ends = || {
        Say::Say(r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#.into())
    };
    // The step of the parent that started the chat `id`, with its answer.
    let starts = |step: &str, id: &str, title: &str, prompt: &str, agent: &str| {
        let answer = tools::started(id, &format!("\"{title}\", {agent}."));
        [
            serde_json::json!({"type": "assistant", "message": {"id": "m1", "content": [
                {"type": "tool_use", "id": step, "name": "mcp__glint__start_chat",
                 "input": {"title": title, "prompt": prompt}}]}}),
            serde_json::json!({"type": "user", "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": step, "content": answer}]}}),
        ]
        .map(|line| Say::Say(line.to_string()))
    };
    let mut parent = vec![claude_says(
        "I'll give this to two chats: one looks at the test, the other at the code it calls.",
    )];
    parent.extend(starts("t1", "chat-1", REVIEW, REVIEW_PROMPT, "Claude Code"));
    parent.extend(starts("t2", "chat-2", READ, READ_PROMPT, "Codex"));
    parent.push(claude_says(
        "Both are at work. I'll go on with what they find.",
    ));
    match shot {
        ChildShot::Working | ChildShot::Work | ChildShot::Child => parent.push(Say::Wait("never".into())),
        ChildShot::Told => parent.extend([
            claude_ends(),
            Say::Read,
            claude_says(
                "The test reads the clock twice. I'll fix the time in the test once and wait for \
                 what the session code says before I change more.",
            ),
            claude_ends(),
        ]),
        ChildShot::Held => parent.extend([
            Say::ReadFor(r#""subtype":"interrupt""#.into()),
            Say::Say(
                r#"{"type":"result","subtype":"error_during_execution","is_error":true,"duration_ms":5}"#
                    .into(),
            ),
        ]),
    }
    let review = match shot {
        ChildShot::Working | ChildShot::Work | ChildShot::Child => vec![
            claude_says("I'll run the test until it fails."),
            Say::Say(
                serde_json::json!({"type": "assistant", "message": {"id": "m2", "content": [
                    {"type": "tool_use", "id": "r1", "name": "Bash",
                     "input": {"command": "cargo test --test login -- --test-threads 1"}}]}})
                .to_string(),
            ),
            Say::Say(
                serde_json::json!({"type": "control_request", "request_id": "p1", "request": {
                    "subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": "r1",
                    "input": {"command": "cargo test --test login -- --test-threads 1"}}})
                .to_string(),
            ),
            Say::Wait("never".into()),
        ],
        ChildShot::Told | ChildShot::Held => {
            vec![Say::Wait("end".into()), claude_says(CAUSE), claude_ends()]
        }
    };
    let mut read = fake::codex::handshake(true);
    read.extend(fake::codex::thread("shot-child-codex"));
    read.extend(fake::codex::next_turn("t-1"));
    match shot {
        // Codex is gone in the middle of its turn.
        ChildShot::Held => {
            read.extend([Say::Wait("end".into()), Say::Shell("kill $$".into())]);
        }
        ChildShot::Working | ChildShot::Work | ChildShot::Child | ChildShot::Told => {
            read.push(Say::Wait("never".into()));
        }
    }

    let pump = || {
        step(|_, _, cx| {
            std::thread::sleep(Duration::from_millis(350));
            for chat in chats_list::chats(cx).read(cx).live() {
                chat.update(cx, |chat, cx| chat.pump(cx));
            }
        })
    };
    let files = open_files.clone();
    let mut steps = vec![
        step(move |ws, window, cx| files(ws, window, cx)),
        step(move |ws, window, cx| {
            glint_app::app::track_workspace(&cx.entity(), window, cx);
            let Some(root) = ws.root(cx) else { return };
            let folder = root.with_file_name("shot-children");
            let scripts = (
                shot_script(&folder.join("parent"), "shot-parent", parent.clone()),
                shot_script(&folder.join("review"), "shot-review", review.clone()),
                fake::write(&folder.join("read"), &read).ok(),
            );
            let (Some(own), Some(claude), Some(codex)) = scripts else {
                return;
            };
            // Beside Chats, or in the panel on the right, where a chat is narrow.
            let chat = if matches!(
                shot,
                ChildShot::Working | ChildShot::Work | ChildShot::Child
            ) {
                ws.show_chats(window, cx);
                Some(ws.new_chat_in_front(window, cx))
            } else {
                ws.open_agent_chat(window, cx);
                shot_chats(ws, cx).into_iter().next()
            };
            let Some(chat) = chat else { return };
            chat.update(cx, |chat, cx| {
                chat.set_program(&own.display().to_string(), window, cx);
                chat.send(
                    "The login test fails now and then. Find out why, with a chat for the test \
                     and one in Codex for the code it calls.",
                    cx,
                );
            });
            // Its calls, as they come from its agent, once the window is no longer updated.
            let parent = chat.downgrade();
            cx.defer(move |cx| {
                let programs = serde_json::json!({
                    "glint.agent.claudePath": claude.display().to_string(),
                    "glint.agent.codexPath": codex.display().to_string(),
                });
                glint_base::config::set_user_settings_text(&programs.to_string(), cx);
                for (title, prompt, agent) in [
                    (REVIEW, REVIEW_PROMPT, "claude"),
                    (READ, READ_PROMPT, "codex"),
                ] {
                    let Some(parent) = parent.upgrade() else {
                        return;
                    };
                    let call = Call::Start(Start {
                        prompt: prompt.into(),
                        title: Some(title.into()),
                        agent: Some(agent.into()),
                        model: None,
                        effort: None,
                        access: None,
                        worktree: false,
                    });
                    let (request, answer) = Request::new(parent.read(cx).chats_token(), call);
                    children::called(request, cx);
                    if let Some((said, true)) = answer.now() {
                        eprintln!("glint-shot: no chat was started: {said}");
                    }
                }
            });
        }),
    ];
    steps.extend([pump(), pump(), pump()]);
    if shot == ChildShot::Held {
        steps.push(step(|ws, _, cx| {
            for chat in shot_chats(ws, cx) {
                chat.update(cx, |chat, cx| chat.stop(cx));
            }
        }));
        steps.push(pump());
    }
    match shot {
        ChildShot::Working => {}
        ChildShot::Work => {
            steps.push(step(|ws, window, cx| {
                ws.focus_tool(ToolId::Work, window, cx);
                ws.read_work(cx);
            }));
            steps.push(pump());
            steps.push(step(|ws, _, cx| {
                for item in ws.items_of::<glint_tabs::items::work::WorkItem>(cx) {
                    let list = item.read(cx).list().clone();
                    list.update(cx, |list, cx| {
                        list.toggle_group(glint_work_ui::list::Group::Chats, cx)
                    });
                }
            }));
        }
        ChildShot::Child => steps.push(step(|ws, window, cx| {
            let live = chats_list::chats(cx).read(cx).live();
            let child = live.iter().find(|chat| {
                let chat = chat.read(cx);
                chat.is_child() && chat.title().as_deref() == Some(REVIEW)
            });
            let Some(child) = child else { return };
            // Its parent, as its agent's call comes: no window is updated then.
            let parent = live
                .iter()
                .find(|chat| !chat.read(cx).is_child() && !chat.read(cx).is_blank())
                .map(|chat| chat.read(cx).chats_token().to_owned());
            cx.defer(move |cx| {
                let Some(token) = parent else { return };
                let call = Call::Send {
                    chat: "chat-1".into(),
                    message: "Look at the clock too: Codex says the session reads it twice.".into(),
                };
                let (request, answer) = Request::new(&token, call);
                children::called(request, cx);
                if let Some((said, true)) = answer.now() {
                    eprintln!("glint-shot: the chat was not written to: {said}");
                }
            });
            ws.show_chat_here(child, None, window, cx);
        })),
        ChildShot::Told | ChildShot::Held => {
            steps.push(step(|ws, _, cx| {
                let Some(root) = ws.root(cx) else { return };
                let folder = root.with_file_name("shot-children");
                for chat in ["review", "read"] {
                    fake::open_gate(&folder.join(chat), "end").ok();
                }
            }));
            steps.extend([pump(), pump(), pump()]);
        }
    }
    if shot == ChildShot::Told {
        // The reply it was told, unfolded.
        steps.push(step(|ws, _, cx| {
            let Some(chat) = shot_chats(ws, cx).into_iter().next() else {
                return;
            };
            chat.update(cx, |chat, cx| {
                let told = chat
                    .session()
                    .thread()
                    .entries()
                    .iter()
                    .rev()
                    .find_map(|entry| {
                        matches!(&entry.kind, glint_agent::EntryKind::User { .. })
                            .then_some(entry.id)
                    });
                if let Some(told) = told {
                    chat.toggle_result(told, 0, cx);
                }
            });
        }));
    }
    steps.push(pump());
    steps
}

/// The project's main chat: its row before the first message, a result it answered with a chat that
/// needs the person under it, and results that wait after a restart.
fn main_chat_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    let files = || {
        let files = open_files.clone();
        step(move |ws, window, cx| {
            files(ws, window, cx);
            glint_app::app::track_workspace(&cx.entity(), window, cx);
        })
    };
    let working = || {
        let mut steps = vec![files()];
        steps.extend(main_chat_at_work());
        steps
    };
    let shot = |scene: Scene| Scene {
        signed_in: true,
        ..scene
    };
    vec![
        shot(scene(
            "main-chat-empty",
            vec![files(), step(|ws, window, cx| ws.show_chats(window, cx))],
        )),
        shot(scene("main-chat-working", working())),
        // The menu of a chat at work, by a right click on its row.
        shot(scene("main-chat-row-menu", {
            let mut steps = working();
            steps.push(step(|ws, _, cx| {
                // The menu reads the workspace, which this step is updating.
                if let Some(list) = ws.chats_lists(cx).into_iter().next() {
                    cx.defer(move |cx| {
                        list.update(cx, |list, cx| {
                            list.open_row_menu(1, gpui_kit::point(px(120.), px(150.)), cx)
                        });
                    });
                }
            }));
            steps.push(step(|_, _, _| {}));
            steps
        })),
        shot(on(
            Platform::Windows,
            scene("win-main-chat-working", working()),
        )),
        shot(on(
            Platform::Linux,
            scene("linux-main-chat-working", working()),
        )),
        shot(scene(
            "main-chat-waiting",
            vec![
                files(),
                step(|ws, window, cx| {
                    let Some(root) = ws.root(cx) else { return };
                    if let Err(error) = restarted_main_chat(&root, cx) {
                        eprintln!("glint-shot: no main chat: {error}");
                    }
                    ws.show_chats(window, cx);
                }),
                step(|_, _, _| {}),
            ],
        )),
    ]
}

/// The main chat answers what came of one chat it started; another needs the person.
fn main_chat_at_work() -> Vec<Step> {
    use glint_agent::children::server::Request;
    use glint_agent::children::tools::{Call, Start};
    use glint_agent::fake::{self, Step as Say};
    use glint_agent_ui::agent::{chats_list, children};

    const BLINK: &str = "Fix the caret blink";
    const LOGIN: &str = "Review the login test";
    let says = |text: &str| {
        Say::Say(
            serde_json::json!({"type": "assistant", "message": {"id": "m1", "content": [
                {"type": "text", "text": text}]}})
            .to_string(),
        )
    };
    let ends = || {
        Say::Say(r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#.into())
    };
    let main = vec![
        says(
            "Two chats are on it: [Fix the caret blink](chat-1) and \
             [Review the login test](chat-2).",
        ),
        ends(),
        Say::Read,
        says(
            "The caret blinks again: a timer was dropped when the window lost focus. \
             [Fix the caret blink](chat-1) has the change on a branch of its own, with a test. \
             Shall it be merged?",
        ),
        ends(),
    ];
    let blink = vec![
        Say::Wait("end".into()),
        says("The timer is kept while the window is in the background; `caret_blinks` checks it."),
        ends(),
    ];
    let command = serde_json::json!({"command": "cargo test --test login -- --test-threads 1"});
    let login = vec![
        says("I'll run the test until it fails."),
        Say::Say(
            serde_json::json!({"type": "assistant", "message": {"id": "m2", "content": [
                {"type": "tool_use", "id": "r1", "name": "Bash", "input": command}]}})
            .to_string(),
        ),
        Say::Say(
            serde_json::json!({"type": "control_request", "request_id": "p1", "request": {
                "subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": "r1",
                "input": command}})
            .to_string(),
        ),
        Say::Wait("never".into()),
    ];
    let pump = || {
        step(|_, _, cx| {
            std::thread::sleep(Duration::from_millis(350));
            for chat in chats_list::chats(cx).read(cx).live() {
                chat.update(cx, |chat, cx| chat.pump(cx));
            }
        })
    };
    // Starts the chat `title`, as the main chat's agent does, on the script in `name`.
    let start = |name: &'static str, title: &'static str, turn: Vec<Say>| {
        step(move |ws, _, cx| {
            let Some(root) = ws.root(cx) else { return };
            let folder = root.with_file_name("shot-main-chat").join(name);
            let Some(script) = shot_script(&folder, name, turn.clone()) else {
                return;
            };
            let live = chats_list::chats(cx).read(cx).live();
            let main = live.iter().find(|chat| chat.read(cx).is_main_chat());
            let Some(token) = main.map(|chat| chat.read(cx).chats_token().to_owned()) else {
                return;
            };
            // Once the window is no longer updated, as an agent's call comes.
            cx.defer(move |cx| {
                let programs =
                    serde_json::json!({"glint.agent.claudePath": script.display().to_string()});
                glint_base::config::set_user_settings_text(&programs.to_string(), cx);
                let call = Call::Start(Start {
                    prompt: format!("{title}. Answer with what you did."),
                    title: Some(title.into()),
                    ..Start::default()
                });
                let (request, answer) = Request::new(&token, call);
                children::called(request, cx);
                if let Some((said, true)) = answer.now() {
                    eprintln!("glint-shot: no chat was started: {said}");
                }
            });
        })
    };
    vec![
        step(move |ws, window, cx| {
            let Some(root) = ws.root(cx) else { return };
            let folder = root.with_file_name("shot-main-chat").join("main");
            let Some(script) = shot_script(&folder, "shot-main", main.clone()) else {
                return;
            };
            ws.show_chats(window, cx);
            let Some(chat) = ws.show_main_chat(window, cx) else {
                return;
            };
            chat.update(cx, |chat, cx| {
                chat.set_program(&script.display().to_string(), window, cx);
                chat.send(
                    "The caret stopped blinking, and the login test fails now and then.",
                    cx,
                );
            });
        }),
        pump(),
        pump(),
        pump(),
        start("blink", BLINK, blink),
        pump(),
        start("login", LOGIN, login),
        pump(),
        pump(),
        step(|ws, _, cx| {
            let Some(root) = ws.root(cx) else { return };
            let folder = root.with_file_name("shot-main-chat").join("blink");
            fake::open_gate(&folder, "end").ok();
        }),
        pump(),
        pump(),
        pump(),
        pump(),
    ]
}

/// Glint started again: the main chat of the project at `root` has not heard of a chat that
/// ended with no window open, nor of one that was cut short.
// glint-shot draws screenshots for review, not the app: the scene writes its record first.
#[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
fn restarted_main_chat(root: &Path, cx: &mut App) -> Result<(), Box<dyn Error>> {
    use glint_agent::children::Policy;
    use glint_agent::children::family::Family;
    use glint_agent::children::letters::Came;

    const ID: &str = "shot-main-chat";
    let folder = root.with_file_name("shot-main-chat-records");
    std::fs::create_dir_all(&folder)?;
    let project = std::fs::canonicalize(root)?;
    let mut family = Family::new(ID.into(), "Main Chat".into(), Policy::of_a_main_chat(4));
    family.is_main = true;
    family.project = Some(project.clone());
    let ended = family.start("Fix the caret blink", "claude", "Claude Code")?;
    family.start("Review the login test", "codex", "Codex")?;
    family.ended(&ended, Came::Finished, "", "The caret blinks again.", false);
    let started = folder.join("child-chats.json");
    std::fs::write(&started, serde_json::json!([family.to_json()]).to_string())?;
    let records = folder.join("main-chats");
    glint_agent::main_chat::Record {
        id: ID.into(),
        project,
        chat: serde_json::json!({"agent": "claude", "session": "shot-main"}),
    }
    .write(&records.join("shot.json"))?;
    glint_tabs::main_chat::keep_main_chats_in(Some(records), cx);
    glint_agent_ui::agent::children::keep_child_chats_in(Some(started), cx);
    Ok(())
}
