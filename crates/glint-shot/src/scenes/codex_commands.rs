//! Codex's pictures and commands in a chat.

use crate::demo::Demo;
use crate::scene::{Scene, Step, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "agent-codex-picture",
    "agent-codex-review",
    "agent-codex-goal",
];

/// The scenes of this file.
pub(crate) fn scenes(_demo: &Demo) -> Vec<Scene> {
    vec![
        scene("agent-codex-picture", codex_commands_scene("picture")),
        scene("agent-codex-review", codex_commands_scene("review")),
        scene("agent-codex-goal", codex_commands_scene("goal")),
    ]
}

/// A Codex chat after what `what` names: a picture it made and two it could not, a review, or a
/// goal it worked on until it was reached.
fn codex_commands_scene(what: &'static str) -> Vec<Step> {
    use glint_agent::fake::{self, codex as server};
    use serde_json::json;
    let ended = |id: &str| server::turn_ended(id);
    let mut steps = vec![step(move |ws, window, cx| {
        let Some(root) = ws.root(cx) else { return };
        let mut steps = server::handshake(true);
        steps.extend(server::thread("shot-codex"));
        let message = match what {
            "picture" => {
                let picture = |id: &str, prompt: &str, more: serde_json::Value| {
                    let mut item = json!({"type": "imageGeneration", "id": id,
                        "status": "completed", "revisedPrompt": prompt, "failure": null,
                        "result": ""});
                    for (key, value) in more.as_object().into_iter().flatten() {
                        item[key] = value.clone();
                    }
                    server::item("completed", &item.to_string())
                };
                let saved = root.join("docs/images/glint-dark.png");
                steps.extend(server::next_turn("turn-1"));
                steps.push(picture(
                    "picture-1",
                    "A dark code editor with two files side by side",
                    json!({ "savedPath": saved }),
                ));
                steps.extend(server::says(
                    "msg-1",
                    "Here is the dark one. The light one next.",
                ));
                steps.push(picture(
                    "picture-2",
                    "The same editor in its light theme",
                    json!({"status": "failed", "failure": {"type": "other"}}),
                ));
                steps.push(picture(
                    "picture-3",
                    "The same editor in its light theme",
                    json!({"status": "failed", "failure": {"type": "usageLimitExceeded",
                        "limitId": "images", "resetsAt": 1_798_250_400}}),
                ));
                steps.extend(ended("turn-1"));
                "Draw the editor for the README, dark and light."
            }
            "review" => {
                steps.extend(server::takes_settings());
                steps.extend(server::review_begins("turn-1", "current changes"));
                steps.extend(server::review_ends(
                    "turn-1",
                    "The change makes the caret jump when Reduce Motion is on, and one case is left out.\n\n- **[P2] The selection still glides** (`crates/glint-editor/src/element.rs:41`): `paint_selection` reads the animation's progress without looking at `reduce_motion`.",
                ));
                steps.extend(ended("turn-1"));
                "/review"
            }
            _ => {
                let goal = "every caret test passes with Reduce Motion on";
                steps.extend(server::takes_settings());
                steps.extend(server::takes_goal(goal, "active"));
                for (id, said) in [
                    (
                        "turn-1",
                        "Two of the caret tests fail: both read the glide's progress.",
                    ),
                    (
                        "turn-2",
                        "The caret jumps now, and all 14 caret tests pass.",
                    ),
                ] {
                    steps.push(server::own_turn(id));
                    steps.extend(server::says(&format!("{id}-msg"), said));
                    if id == "turn-2" {
                        steps.push(server::goal_told(goal, "complete"));
                    }
                    steps.extend(ended(id));
                }
                "/goal every caret test passes with Reduce Motion on"
            }
        };
        steps.push(fake::Step::Read);
        let Ok(script) = fake::write(&root.join(".glint/fake-codex"), &steps) else {
            return;
        };
        ws.open_agent_chat(window, cx);
        for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
            let view = item.read(cx).tool().clone();
            view.update(cx, |view, cx| {
                view.set_codex_program(&script.display().to_string(), window, cx);
                view.set_agent(glint_agent::Agent::Codex, window, cx);
                view.send(message, cx);
            });
        }
    })];
    steps.extend((0..4).map(|_| {
        step(|ws, _, cx| {
            std::thread::sleep(std::time::Duration::from_millis(350));
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| view.pump(cx));
            }
        })
    }));
    steps
}
