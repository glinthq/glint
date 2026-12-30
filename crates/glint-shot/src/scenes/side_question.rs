//! Questions asked beside a chat: the panel over the field.

use std::time::Duration;

use glint_base::tools::Dock;

use crate::demo::Demo;
use crate::scene::{Scene, Step, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "agent-side-question-waiting",
    "agent-side-question-answer",
    "agent-side-question-error",
    "agent-side-question-two",
    "agent-side-question-permission",
    "agent-side-question-narrow",
    "agent-side-question-narrow-error",
    "agent-side-question-narrow-waiting",
];

/// The scenes of this file.
pub(crate) fn scenes(_demo: &Demo) -> Vec<Scene> {
    // In a side panel 320px wide.
    let narrow = |what| {
        let mut steps = side_scene(what);
        // Opening the chat makes the panel as wide as a chat wants.
        steps.insert(1, step(|ws, _, cx| ws.set_dock_size(Dock::Right, 320., cx)));
        steps
    };
    // Signed in, whatever the machine's own Claude Code is.
    let scene = |name, steps| Scene {
        signed_in: true,
        ..scene(name, steps)
    };
    vec![
        scene("agent-side-question-waiting", side_scene(What::Waiting)),
        scene("agent-side-question-answer", side_scene(What::Answer)),
        scene("agent-side-question-error", side_scene(What::Error)),
        scene("agent-side-question-two", side_scene(What::Two)),
        scene(
            "agent-side-question-permission",
            side_scene(What::Permission),
        ),
        scene("agent-side-question-narrow", narrow(What::Permission)),
        scene("agent-side-question-narrow-error", narrow(What::Error)),
        scene("agent-side-question-narrow-waiting", narrow(What::Waiting)),
    ]
}

#[derive(Clone, Copy, PartialEq)]
enum What {
    Waiting,
    Answer,
    Error,
    Two,
    Permission,
}

const WHY: &str = "Why did you touch `element.rs` and not only the caret?";
const BECAUSE: &str = "The caret is painted in `crates/glint-editor/src/element.rs`, in \
    `paint_caret`: it reads the glide's progress there. `caret.rs` only keeps where the caret \
    is.\n\nSo the check for Reduce Motion belongs in one of two places:\n\n- in `paint_caret`, \
    which is what I am changing now;\n- in `caret.rs`, which would make the selection jump too.";

/// A Claude Code chat whose turn runs, with questions asked beside it.
fn side_scene(what: What) -> Vec<Step> {
    use glint_agent::fake::{self, Step as Line};
    let mut steps = vec![step(move |ws, window, cx| {
        let Some(root) = ws.root(cx) else { return };
        let said = serde_json::json!({"type": "assistant", "message": {"id": "m-1",
            "content": [{"type": "text", "text": "The caret glides even with Reduce Motion on. \
                I look at how it is painted, then make it jump."}]}});
        let mut lines = vec![
            Line::Read,
            fake::initialized(),
            Line::Read,
            fake::session_started("shot-side"),
            Line::Say(said.to_string()),
        ];
        if what != What::Waiting {
            lines.push(fake::asked_beside());
            lines.push(if what == What::Error {
                Line::Say(
                    serde_json::json!({"type": "control_response", "response": {
                        "subtype": "error", "request_id": "{request_id}",
                        "error": "Unsupported control request subtype: side_question",
                        "error_code": "unsupported_request"}})
                    .to_string(),
                )
            } else {
                fake::answers_beside(BECAUSE, false)
            });
        }
        if matches!(what, What::Two | What::Permission) {
            lines.push(fake::asked_beside());
            lines.push(fake::answers_beside(
                "No. The selection keeps its glide until you ask for it.",
                false,
            ));
        }
        if what == What::Permission {
            lines.push(Line::Say(
                serde_json::json!({"type": "control_request", "request_id": "p-1", "request": {
                    "subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": "t-1",
                    "input": {"command": "cargo test -p glint-editor caret"}}})
                .to_string(),
            ));
        }
        lines.push(Line::Read);
        lines.push(Line::Read);
        let Ok(script) = fake::write(&root.join(".glint/fake-side"), &lines) else {
            return;
        };
        ws.open_agent_chat(window, cx);
        each(ws, cx, |view, cx| {
            view.set_program(&script.display().to_string(), window, cx);
            view.send("Make the caret jump with Reduce Motion on.", cx);
        });
    })];
    let asks = move |question: &'static str| {
        step(move |ws, window, cx| {
            each(ws, cx, |view, cx| {
                view.set_draft(&format!("/btw {question}"), window, cx);
                view.submit(window, cx);
            });
        })
    };
    let waits = |steps: &mut Vec<Step>| {
        steps.extend((0..4).map(|_| {
            step(|ws, _, cx| {
                std::thread::sleep(Duration::from_millis(300));
                each(ws, cx, |view, cx| view.pump(cx));
            })
        }));
    };
    waits(&mut steps);
    steps.push(asks(WHY));
    waits(&mut steps);
    if matches!(what, What::Two | What::Permission) {
        steps.push(asks("Does the selection jump too?"));
        waits(&mut steps);
    }
    steps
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
