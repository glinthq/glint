//! A chat's goal: the line over the field in each of its states, and the notices of how a goal
//! ended.

use std::time::{Duration, SystemTime};

use glint_agent::goal::{Goal, GoalState};
use glint_base::tools::Dock;

use crate::demo::Demo;
use crate::scene::{Scene, Step, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "agent-goal-working",
    "agent-goal-stopped",
    "agent-goal-waiting",
    "agent-goal-clearing",
    "agent-goal-paused",
    "agent-goal-opened",
    "agent-goal-narrow",
    "agent-goal-narrow-paused",
    "agent-goal-with-queue",
    "agent-goal-ended",
    "ru-agent-goal-clearing",
];

/// The scenes of this file.
pub(crate) fn scenes(_demo: &Demo) -> Vec<Scene> {
    // In a side panel 280px wide, the narrowest a chat gets.
    let narrow = |what| {
        let mut steps = goal_scene(what);
        // Opening the chat makes the panel as wide as a chat wants.
        steps.insert(1, step(|ws, _, cx| ws.set_dock_size(Dock::Right, 280., cx)));
        steps
    };
    // Signed in, whatever the machine's own Claude Code is.
    let scene = |name, steps| Scene {
        signed_in: true,
        ..scene(name, steps)
    };
    vec![
        scene("agent-goal-working", goal_scene(What::Working)),
        scene("agent-goal-stopped", goal_scene(What::Stopped)),
        scene("agent-goal-waiting", goal_scene(What::Waiting)),
        scene("agent-goal-clearing", goal_scene(What::Clearing)),
        scene("agent-goal-paused", goal_scene(What::Paused)),
        scene("agent-goal-opened", goal_scene(What::Opened)),
        scene("agent-goal-narrow", narrow(What::Working)),
        scene("agent-goal-narrow-paused", narrow(What::Paused)),
        scene("agent-goal-with-queue", goal_scene(What::WithQueue)),
        scene("agent-goal-ended", ended_scene()),
        Scene {
            locale: glint_l10n::Locale::Ru,
            ..scene("ru-agent-goal-clearing", goal_scene(What::Clearing))
        },
    ]
}

#[derive(Clone, Copy, PartialEq)]
enum What {
    Working,
    Stopped,
    Waiting,
    Clearing,
    Paused,
    Opened,
    WithQueue,
}

const GOAL: &str = "every caret test passes with Reduce Motion on, and the change is in the \
    changelog";
const LONG: &str = "every caret test passes with Reduce Motion on, and the change is in the \
    changelog\n\nThe caret, the selection and the scroll each have a check of their own. Leave \
    the timing of the glide as it is for everyone else, and touch no other animation.\n\nDone \
    means `cargo test -p glint-editor` is green three times in a row.";

/// A chat at work on its goal, twelve minutes in.
fn goal_scene(what: What) -> Vec<Step> {
    use glint_agent::fake::{self, Step as Line};
    let first = step(move |ws, window, cx| {
        let Some(root) = ws.root(cx) else { return };
        // The context is nearly full where the queue is there too.
        let tokens = if what == What::WithQueue {
            185_000
        } else {
            64_000
        };
        let said = serde_json::json!({"type": "assistant", "message": {"id": "m-1",
            "content": [{"type": "text", "text": "Two of the caret tests fail: both read the \
                glide's progress. I make the caret jump first."}],
            "usage": {"input_tokens": tokens}}});
        let mut lines = vec![
            Line::Read,
            fake::initialized(),
            Line::Read,
            fake::session_started("shot-goal"),
            Line::Say(said.to_string()),
        ];
        match what {
            What::Stopped | What::Paused => lines.push(Line::Say(
                serde_json::json!({"type": "result", "subtype": "success", "is_error": false,
                    "duration_ms": 64_000})
                .to_string(),
            )),
            What::Waiting => lines.push(Line::Say(
                serde_json::json!({"type": "control_request", "request_id": "p-1", "request": {
                    "subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": "t-1",
                    "input": {"command": "cargo test -p glint-editor caret"}}})
                .to_string(),
            )),
            // How big the context is comes with a turn's end; the next turn runs.
            What::WithQueue => {
                lines.push(Line::Say(
                    serde_json::json!({"type": "result", "subtype": "success",
                        "is_error": false, "duration_ms": 64_000,
                        "modelUsage": {"claude-opus-5-5": {"contextWindow": 200_000}}})
                    .to_string(),
                ));
                lines.push(Line::Read);
                lines.push(fake::session_started("shot-goal"));
            }
            _ => {}
        }
        lines.push(Line::Read);
        let Ok(script) = fake::write(&root.join(".glint/fake-goal"), &lines) else {
            return;
        };
        ws.open_agent_chat(window, cx);
        each(ws, cx, |view, cx| {
            view.set_program(&script.display().to_string(), window, cx);
            view.send("Make the caret jump with Reduce Motion on.", cx);
        });
    });
    let mut steps = vec![first];
    waits(&mut steps);
    if what == What::WithQueue {
        steps.push(step(|ws, _, cx| {
            each(ws, cx, |view, cx| view.send("Go on.", cx));
        }));
        waits(&mut steps);
    }
    steps.push(step(move |ws, window, cx| {
        let since = SystemTime::now() - Duration::from_secs(12 * 60 + 10);
        let text = if what == What::Opened { LONG } else { GOAL };
        let mut goal = Goal::set(text, since);
        if what == What::Paused {
            goal.state = GoalState::Paused;
        }
        each(ws, cx, |view, cx| {
            view.stand_in_goal(goal.clone(), what == What::Clearing, cx);
            if what == What::Opened {
                view.toggle_goal(window, cx);
            }
            if what == What::WithQueue {
                for text in ["Then run the whole workspace's tests.", "And the docs."] {
                    view.set_draft(text, window, cx);
                    view.submit(window, cx);
                }
            }
        });
    }));
    steps
}

/// A chat opened again after three goals: one reached, one that cannot be, one cleared.
fn ended_scene() -> Vec<Step> {
    let first = step(move |ws, window, cx| {
        let Some(root) = ws.root(cx) else { return };
        let line = |kind: &str, fields: serde_json::Value| {
            let mut line = serde_json::json!({"type": kind, "isSidechain": false,
                "sessionId": "shot-goal", "timestamp": "2026-12-26T18:00:00.000Z"});
            for (key, value) in fields.as_object().into_iter().flatten() {
                line[key] = value.clone();
            }
            line.to_string()
        };
        let person = |uuid: &str, text: &str| {
            line(
                "user",
                serde_json::json!({"uuid": uuid,
                    "message": {"role": "user", "content": text}}),
            )
        };
        let agent = |uuid: &str, text: &str| {
            line(
                "assistant",
                serde_json::json!({"uuid": uuid, "message": {"id": uuid, "role": "assistant",
                    "content": [{"type": "text", "text": text}]}}),
            )
        };
        let status = |goal: &str, fields: serde_json::Value| {
            let mut attachment = serde_json::json!({"type": "goal_status", "condition": goal});
            for (key, value) in fields.as_object().into_iter().flatten() {
                attachment[key] = value.clone();
            }
            line("attachment", serde_json::json!({"attachment": attachment}))
        };
        let caret = "every caret test passes with Reduce Motion on";
        let windows = "the same tests pass on Windows";
        let docs = "the docs name the setting";
        let set = serde_json::json!({"met": false, "sentinel": true});
        let lines = [
            person("u1", "Make the caret jump with Reduce Motion on."),
            status(caret, set.clone()),
            agent("a1", "The caret jumps now. I run its tests."),
            status(
                caret,
                serde_json::json!({"met": false,
                    "reason": "two of the 14 caret tests still fail"}),
            ),
            agent("a2", "Both read the glide's progress. All 14 pass now."),
            status(
                caret,
                serde_json::json!({"met": true, "iterations": 2, "durationMs": 724_000,
                    "reason": "`cargo test -p glint-editor caret` reports 14 passed"}),
            ),
            person("u2", "And on Windows?"),
            status(windows, set.clone()),
            agent("a3", "There is no Windows machine to run them on here."),
            status(
                windows,
                serde_json::json!({"met": false, "failed": true, "iterations": 1,
                    "reason": "no Windows machine can be reached from this one"}),
            ),
            person("u3", "Then the docs."),
            status(docs, set),
            status(docs, serde_json::json!({"met": true, "sentinel": true})),
        ];
        let transcript = root.join(".glint/shot-goal.jsonl");
        if let Some(folder) = transcript.parent()
            && let Err(error) = std::fs::create_dir_all(folder)
        {
            eprintln!("the scene's folder: {error}");
        }
        if let Err(error) = std::fs::write(&transcript, lines.join("\n")) {
            eprintln!("the scene's chat: {error}");
            return;
        }
        ws.open_agent_chat(window, cx);
        let state = serde_json::json!({"agent": "claude", "session": "shot-goal",
            "transcript": transcript.display().to_string()});
        each(ws, cx, |view, cx| view.restore_state(&state, cx));
    });
    let mut steps = vec![first];
    waits(&mut steps);
    steps
}

/// Time for the agent's stand-in to say its lines.
fn waits(steps: &mut Vec<Step>) {
    steps.extend((0..4).map(|_| {
        step(|ws, _, cx| {
            std::thread::sleep(Duration::from_millis(300));
            each(ws, cx, |view, cx| view.pump(cx));
        })
    }));
}

/// Runs `update` on every chat of the window.
fn each(
    ws: &mut glint_app::workspace::Workspace,
    cx: &mut gpui_kit::Context<glint_app::workspace::Workspace>,
    mut update: impl FnMut(
        &mut glint_agent_ui::agent::AgentView,
        &mut gpui_kit::Context<glint_agent_ui::agent::AgentView>,
    ),
) {
    for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
        let view = item.read(cx).tool().clone();
        view.update(cx, |view, cx| update(view, cx));
    }
}
