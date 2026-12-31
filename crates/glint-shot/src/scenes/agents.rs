//! The agents a chat can run: the menus, installing, signing in, and what only some of them do.

use std::sync::Arc;

use glint_base::tools::Dock;
use glint_platform::num::saturate;
use glint_theme::Platform;

use super::chat::agent_scene;
use crate::demo::Demo;
use crate::scene::{
    Scene, Step, StepFn, click_at, click_on, files, on, scene, shot_agents, shot_agents_running,
    shot_chats, step,
};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "agent-effort-submenu",
    "agent-effort-submenu-edge",
    // Ultracode and workflows.
    "agent-ultracode-menu",
    "agent-ultracode-unavailable",
    "agent-workflow-running",
    "agent-workflow-done",
    "agent-workflow-permission",
    "agent-cards-many",
    "agent-cards-many-narrow",
    "agent-picker",
    "agent-picker-registry",
    "agent-acp",
    "agent-acp-mode-menu",
    "agent-runtime-node",
    "agent-runtime-uv",
    "agent-untrusted",
    "agent-download",
    "agent-sign-in-methods",
    "agent-sign-in-terminal",
];

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let open_files = &demo.open_files;
    let mut scenes = vec![
        scene(
            "agent-add-menu",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.open_agent_chat(window, cx)),
                click_at(999., 841.),
            ],
        ),
        // A chat whose agent is not installed: the card that says how.
        scene(
            "agent-install",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    ws.open_agent_chat(window, cx);
                    for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                        let view = item.read(cx).tool().clone();
                        view.update(cx, |view, cx| {
                            view.set_codex_program("/nonexistent/codex", window, cx);
                            view.set_agent(glint_agent::Agent::Codex, window, cx);
                        });
                    }
                }),
                step(|ws, _, cx| {
                    std::thread::sleep(std::time::Duration::from_millis(400));
                    for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                        let view = item.read(cx).tool().clone();
                        view.update(cx, |view, cx| {
                            view.pump(cx);
                            view.pump_sign_in(cx);
                        });
                    }
                }),
            ],
        ),
        // A chosen effort: after the model's name and in its menu, in the accent.
        scene(
            "agent-effort-menu",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    ws.open_agent_chat(window, cx);
                    for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                        let view = item.read(cx).tool().clone();
                        view.update(cx, |view, cx| {
                            view.set_preferences(
                                &glint_agent_ui::agent::ChatPreferences {
                                    model: "claude-opus-5-6".into(),
                                    effort: Some("xhigh".into()),
                                    ..Default::default()
                                },
                                cx,
                            );
                        });
                    }
                }),
                click_at(1240., 841.),
            ],
        ),
        // The pointer on "Effort: Extra ›". The menu ends near the window's edge,
        // so the levels open on its left.
        scene("agent-effort-submenu", effort_submenu(open_files, None)),
        // The room on the right of the menu is narrower than the
        // menu, but wide enough for the levels. They open on the right from the
        // first frame and stay there (vendor/README.md, the submenu-side patch).
        scene(
            "agent-effort-submenu-edge",
            effort_submenu(open_files, Some(560.)),
        ),
        scene("agent-codex", {
            let mut steps = vec![files(open_files)];
            steps.extend(codex_scene());
            steps
        }),
        scene("agent-cursor", {
            let mut steps = vec![files(open_files)];
            steps.extend(cursor_scene());
            steps
        }),
        scene("agent-cursor-model-menu", {
            let mut steps = vec![files(open_files)];
            steps.extend(cursor_scene());
            // The model button, after the agent's name under the field.
            steps.push(click_at(1150., 841.));
            steps
        }),
        // The real Cursor CLI, when it is installed and signed in: one short
        // turn about the demo project. Like every `-live` scene it runs only
        // when named in full (it spends the account's requests).
        scene(
            "agent-cursor-live",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    ws.open_agent_chat(window, cx);
                    for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                        let view = item.read(cx).tool().clone();
                        view.update(cx, |view, cx| {
                            view.set_cursor_program("", window, cx);
                            view.set_agent(glint_agent::Agent::Cursor, window, cx);
                            view.send(
                                "In two sentences: what does crates/glint-editor/src/caret.rs do? Read it first.",
                                cx,
                            );
                        });
                    }
                }),
                step(|ws, _, cx| {
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
                    while std::time::Instant::now() < deadline {
                        std::thread::sleep(std::time::Duration::from_millis(250));
                        let mut waiting = false;
                        for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                            let view = item.read(cx).tool().clone();
                            view.update(cx, |view, cx| view.pump(cx));
                            let thread = view.read(cx).session().thread();
                            waiting |=
                                thread.is_running() && thread.pending_permissions().is_empty();
                        }
                        if !waiting {
                            break;
                        }
                    }
                }),
            ],
        ),
        // Cursor's agent not installed: the card says how.
        scene(
            "agent-cursor-install",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    ws.open_agent_chat(window, cx);
                    for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                        let view = item.read(cx).tool().clone();
                        view.update(cx, |view, cx| {
                            view.set_cursor_program("/nonexistent/cursor-agent", window, cx);
                            view.set_agent(glint_agent::Agent::Cursor, window, cx);
                        });
                    }
                }),
                step(|ws, _, cx| {
                    std::thread::sleep(std::time::Duration::from_millis(400));
                    for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                        let view = item.read(cx).tool().clone();
                        view.update(cx, |view, cx| {
                            view.pump(cx);
                            view.pump_sign_in(cx);
                        });
                    }
                }),
            ],
        ),
        scene("agent-codex-model-menu", {
            let mut steps = vec![files(open_files)];
            steps.extend(codex_scene());
            steps.push(click_at(1211., 841.));
            steps
        }),
        // The model menu of a running chat with Fast mode and Ultracode on.
        scene("agent-ultracode-menu", {
            let mut steps = vec![files(open_files)];
            steps.extend(ultracode_scene(true));
            steps
        }),
        // A model without Extra: the row says why it is dimmed.
        scene("agent-ultracode-unavailable", {
            let mut steps = vec![files(open_files)];
            steps.extend(ultracode_scene(false));
            steps
        }),
        // A workflow past its turn: an agent in every state, Stop, the line above the field.
        scene("agent-workflow-running", {
            let mut steps = vec![files(open_files)];
            steps.extend(workflow_scene(WorkflowShot::Running));
            steps
        }),
        // Two workflows that ended: one folded, one opened with its script.
        scene("agent-workflow-done", {
            let mut steps = vec![files(open_files)];
            steps.extend(workflow_scene(WorkflowShot::Done));
            steps
        }),
        scene("agent-workflow-permission", {
            let mut steps = vec![files(open_files)];
            steps.extend(workflow_scene(WorkflowShot::Permission));
            steps
        }),
        scene("agent-sign-in", {
            use glint_agent::fake::{self, Step as Say};
            let mut steps = vec![files(open_files)];
            steps.push(step(|ws, window, cx| {
                // A stand-in CLI whose session has expired: the turn fails with 401.
                let Some(root) = ws.root(cx) else { return };
                let script = fake::write(
                    &root.join(".glint/fake-agent-auth"),
                    &[
                        Say::Read,
                        fake::initialized(),
                        fake::session_started("shot-auth"),
                        Say::Read,
                        Say::Say(r#"{"type":"assistant","message":{"id":"x","content":[{"type":"text","text":"Failed to authenticate. API Error: 401 OAuth access token has been revoked."}]},"error":"authentication_failed"}"#.into()),
                        Say::Say(r#"{"type":"result","subtype":"success","is_error":true,"api_error_status":401,"duration_ms":2700,"result":"Failed to authenticate. API Error: 401 OAuth access token has been revoked."}"#.into()),
                    ],
                );
                let Ok(script) = script else { return };
                ws.open_agent_chat(window, cx);
                for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                    let view = item.read(cx).tool().clone();
                    view.update(cx, |view, cx| {
                        view.set_program(&script.display().to_string(), window, cx);
                        view.send("Explain how the caret animation works.", cx);
                    });
                }
            }));
            for _ in 0..2 {
                steps.push(step(|ws, _, cx| {
                    std::thread::sleep(std::time::Duration::from_millis(350));
                    for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                        let view = item.read(cx).tool().clone();
                        view.update(cx, |view, cx| view.pump(cx));
                    }
                }));
            }
            steps
        }),
        scene(
            "agent-cursor-reopen",
            vec![
                // A past Cursor chat opened again: Cursor replays it (a
                // stand-in here), the chat shows it whole.
                files(open_files),
                step(|ws, window, cx| {
                    let Some(root) = ws.root(cx) else { return };
                    let file = root.join("crates/glint-editor/src/caret.rs");
                    let replay = [
                        r#"{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"What does caret.rs do? Read it first."}}"#.to_string(),
                        r#"{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"Reading caret.rs before answering."}}"#.to_string(),
                        serde_json::json!({"sessionUpdate": "tool_call", "toolCallId": "replay-0-1",
                            "title": "Read caret.rs", "kind": "read", "status": "pending",
                            "rawInput": {"path": file}, "locations": [{"path": file}]}).to_string(),
                        r#"{"sessionUpdate":"tool_call_update","toolCallId":"replay-0-1","status":"completed"}"#.to_string(),
                        r#"{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"`caret.rs` declares the `Caret` the editor draws: where it is, whether it shows, and its glide between positions."}}"#.to_string(),
                    ];
                    let replay: Vec<&str> = replay.iter().map(String::as_str).collect();
                    let Ok(agent) = glint_agent::fake::acp::responder(
                        &root.join(".glint/fake-cursor-reopen"),
                        glint_agent::fake::acp::INITIALIZED,
                        &[("session/load", &replay, "{}")],
                    ) else {
                        return;
                    };
                    ws.open_agent_chat(window, cx);
                    for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                        let view = item.read(cx).tool().clone();
                        view.update(cx, |view, cx| {
                            view.set_cursor_program(&agent.display().to_string(), window, cx);
                            view.open_session(
                                &glint_agent::history::SessionSummary {
                                    id: "c1".into(),
                                    title: "Caret position logic".into(),
                                    modified: std::time::SystemTime::now(),
                                    path: std::path::PathBuf::new(),
                                    agent: glint_agent::Agent::Cursor,
                                    folder: std::path::PathBuf::new(),
                                    branch: None,
                                    profile: None,
                                    machine: None,
                                },
                                cx,
                            );
                        });
                    }
                }),
                step(|_, _, _| std::thread::sleep(std::time::Duration::from_millis(800))),
            ],
        ),
    ];

    scenes.extend(acp_agent_scenes(open_files));
    scenes
}

/// A chat with Codex in the middle of a turn, driven by a scripted stand-in for
/// `codex app-server`: reasoning, a reply, commands that read and search, the
/// to-do list, and a change to a file waiting for a yes.
fn codex_scene() -> Vec<Step> {
    use glint_agent::fake::{self, Step as Say, codex as server};
    let wait = || {
        step(|ws, _, cx| {
            std::thread::sleep(std::time::Duration::from_millis(350));
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| view.pump(cx));
            }
        })
    };
    vec![
        step(|ws, window, cx| {
            let Some(root) = ws.root(cx) else { return };
            let file = |rel: &str| root.join(rel).display().to_string();
            let command = |id: &str, line: &str, action: serde_json::Value, output: &str| {
                server::item(
                    "completed",
                    &serde_json::json!({"type": "commandExecution", "id": id,
                        "command": format!("/bin/zsh -lc '{line}'"), "cwd": root,
                        "status": "completed", "commandActions": [action],
                        "aggregatedOutput": output, "exitCode": 0})
                    .to_string(),
                )
            };
            let mut steps = server::handshake(true);
            steps.extend(server::thread("shot-codex"));
            steps.extend(server::turn(5, "turn-1"));
            steps.push(server::item(
                "completed",
                &serde_json::json!({"type": "reasoning", "id": "rs-1", "content": [], "summary": [
                    "**Finding where the caret glides**\n\nThe glide should respect Reduce Motion: find what drives the animation first."]})
                .to_string(),
            ));
            steps.extend(server::says(
                "msg-1",
                "I'll look at how the caret animation is driven, then make it respect **Reduce Motion**.",
            ));
            steps.push(command(
                "exec-1",
                "rg ease_out_cubic crates",
                serde_json::json!({"type": "search", "command": "rg ease_out_cubic crates",
                    "query": "ease_out_cubic", "path": "crates"}),
                "crates/glint-editor/src/caret.rs:12:fn ease_out_cubic(t: f32) -> f32 {\ncrates/glint-editor/src/element.rs:27:    ease_out_cubic(glide)\n",
            ));
            steps.push(command(
                "exec-2",
                "sed -n 1,80p crates/glint-editor/src/caret.rs",
                serde_json::json!({"type": "read", "command": "sed -n 1,80p crates/glint-editor/src/caret.rs",
                    "name": "caret.rs", "path": file("crates/glint-editor/src/caret.rs")}),
                "pub struct Caret { .. }\n",
            ));
            steps.push(server::notify(
                "turn/plan/updated",
                &serde_json::json!({"turnId": "turn-1", "plan": [
                    {"step": "Find where the caret animation is driven", "status": "completed"},
                    {"step": "Skip the glide when Reduce Motion is on", "status": "inProgress"},
                    {"step": "Run the caret tests", "status": "pending"}]})
                .to_string(),
            ));
            steps.extend(server::says(
                "msg-2",
                "`EditorElement::paint_carets` drives the glide. I'll have it jump straight to the target when `reduce_motion` is set.",
            ));
            steps.push(server::item(
                "started",
                &serde_json::json!({"type": "fileChange", "id": "patch-1", "status": "inProgress", "changes": [{
                    "path": file("crates/glint-editor/src/element.rs"),
                    "kind": {"type": "update", "move_path": null},
                    "diff": "@@ -26,3 +26,7 @@\n         for caret in &layout.carets {\n-            let glide = caret.animation.progress(); // 70ms ease-out\n+            let glide = if self.style.reduce_motion {\n+                1.0\n+            } else {\n+                caret.animation.progress() // 70ms ease-out\n+            };\n             let origin = caret.from.lerp(caret.to, ease_out_cubic(glide));\n"}]})
                .to_string(),
            ));
            steps.push(Say::Say(
                serde_json::json!({"method": "item/fileChange/requestApproval", "id": 0, "params": {
                    "threadId": "shot-codex", "turnId": "turn-1", "itemId": "patch-1",
                    "reason": null, "grantRoot": null}})
                .to_string(),
            ));
            let Ok(script) = fake::write(&root.join(".glint/fake-codex"), &steps) else {
                return;
            };
            ws.open_agent_chat(window, cx);
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| {
                    view.set_codex_program(&script.display().to_string(), window, cx);
                    view.set_agent(glint_agent::Agent::Codex, window, cx);
                    view.send("Make the caret animation respect Reduce Motion.", cx);
                });
            }
        }),
        wait(),
        wait(),
        wait(),
    ]
}

/// A chat with Cursor's agent in the middle of a turn, driven by a scripted
/// stand-in for `cursor-agent acp` (the Agent Client Protocol): a thought, a
/// reply, a read and a search, the plan, and an edit waiting for a yes.
fn cursor_scene() -> Vec<Step> {
    use glint_agent::fake::{self, Step as Say};
    let wait = || {
        step(|ws, _, cx| {
            std::thread::sleep(std::time::Duration::from_millis(350));
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| view.pump(cx));
            }
        })
    };
    vec![
        step(|ws, window, cx| {
            let Some(root) = ws.root(cx) else { return };
            let file = |rel: &str| root.join(rel).display().to_string();
            let say = |value: serde_json::Value| Say::Say(value.to_string());
            let update = |update: serde_json::Value| {
                say(
                    serde_json::json!({"jsonrpc": "2.0", "method": "session/update",
                    "params": {"sessionId": "shot-cursor", "update": update}}),
                )
            };
            let chunk = |kind: &str, text: &str| {
                update(serde_json::json!({"sessionUpdate": kind,
                    "content": {"type": "text", "text": text}}))
            };
            let steps = vec![
                Say::Read,
                say(serde_json::json!({"jsonrpc": "2.0", "id": 1, "result": {
                    "protocolVersion": 1,
                    "agentCapabilities": {"loadSession": true,
                        "promptCapabilities": {"image": true}},
                    "authMethods": [{"id": "cursor_login", "name": "Cursor"}]}})),
                Say::Read,
                say(serde_json::json!({"jsonrpc": "2.0", "id": 2, "result": {
                    "sessionId": "shot-cursor",
                    "configOptions": [
                        {"id": "mode", "name": "Mode", "category": "mode", "type": "select",
                         "currentValue": "agent", "options": [
                            {"value": "agent", "name": "Agent"},
                            {"value": "plan", "name": "Plan"},
                            {"value": "ask", "name": "Ask"}]},
                        {"id": "model", "name": "Model", "category": "model", "type": "select",
                         "currentValue": "auto", "options": [
                            {"value": "auto", "name": "Auto"},
                            {"value": "composer-2", "name": "Composer 2"},
                            {"value": "gpt-6", "name": "GPT-6"},
                            {"value": "sonnet-5.5", "name": "Sonnet 5.5"}]}]}})),
                Say::Read,
                chunk(
                    "agent_thought_chunk",
                    "**Finding where the caret glides**\n\nThe glide should respect Reduce Motion: find what drives the animation first.",
                ),
                chunk(
                    "agent_message_chunk",
                    "I'll find what drives the caret animation, then make it respect **Reduce Motion**.",
                ),
                update(
                    serde_json::json!({"sessionUpdate": "tool_call", "toolCallId": "search-1",
                    "title": "Search for ease_out_cubic", "kind": "search", "status": "completed",
                    "rawInput": {"pattern": "ease_out_cubic", "path": "crates"},
                    "content": [{"type": "content", "content": {"type": "text",
                        "text": "crates/glint-editor/src/caret.rs:12\ncrates/glint-editor/src/element.rs:27"}}]}),
                ),
                update(
                    serde_json::json!({"sessionUpdate": "tool_call", "toolCallId": "read-1",
                    "title": "Read element.rs", "kind": "read", "status": "completed",
                    "locations": [{"path": file("crates/glint-editor/src/element.rs")}]}),
                ),
                update(serde_json::json!({"sessionUpdate": "plan", "entries": [
                    {"content": "Find where the caret animation is driven", "priority": "high", "status": "completed"},
                    {"content": "Skip the glide when Reduce Motion is on", "priority": "high", "status": "in_progress"},
                    {"content": "Run the caret tests", "priority": "medium", "status": "pending"}]})),
                chunk(
                    "agent_message_chunk",
                    "`EditorElement::paint_carets` drives the glide. I'll have it jump straight to the target when `reduce_motion` is set.",
                ),
                update(
                    serde_json::json!({"sessionUpdate": "tool_call", "toolCallId": "edit-1",
                    "title": "Edit element.rs", "kind": "edit", "status": "pending",
                    "locations": [{"path": file("crates/glint-editor/src/element.rs")}],
                    "content": [{"type": "diff", "path": file("crates/glint-editor/src/element.rs"),
                        "oldText": "        for caret in &layout.carets {\n            let glide = caret.animation.progress(); // 70ms ease-out\n            let origin = caret.from.lerp(caret.to, ease_out_cubic(glide));\n",
                        "newText": "        for caret in &layout.carets {\n            let glide = if self.style.reduce_motion {\n                1.0\n            } else {\n                caret.animation.progress() // 70ms ease-out\n            };\n            let origin = caret.from.lerp(caret.to, ease_out_cubic(glide));\n"}]}),
                ),
                say(serde_json::json!({"jsonrpc": "2.0", "id": "perm-1",
                    "method": "session/request_permission", "params": {
                        "sessionId": "shot-cursor", "toolCall": {"toolCallId": "edit-1"},
                        "options": [
                            {"optionId": "allow-once", "name": "Allow", "kind": "allow_once"},
                            {"optionId": "allow-always", "name": "Always allow", "kind": "allow_always"},
                            {"optionId": "reject-once", "name": "Reject", "kind": "reject_once"}]}})),
            ];
            let Ok(script) = fake::write(&root.join(".glint/fake-cursor"), &steps) else {
                return;
            };
            ws.open_agent_chat(window, cx);
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| {
                    view.set_cursor_program(&script.display().to_string(), window, cx);
                    view.set_agent(glint_agent::Agent::Cursor, window, cx);
                    view.send("Make the caret animation respect Reduce Motion.", cx);
                });
            }
        }),
        wait(),
        wait(),
        wait(),
    ]
}

/// A chat whose stand-in Claude Code runs `lines` after its session started, with
/// `preferences`, asked `message`, and given the time to say it all.
fn ultracode_chat(
    settings: glint_agent::fake::Step,
    lines: Vec<glint_agent::fake::Step>,
    preferences: glint_agent_ui::agent::ChatPreferences,
    message: &'static str,
) -> Vec<Step> {
    use glint_agent::fake::{self, Step as Say};
    let mut script = vec![
        settings,
        Say::Read,
        fake::initialized(),
        Say::Read,
        fake::session_started("shot-ultracode"),
    ];
    script.extend(lines);
    let mut steps = vec![step(move |ws, window, cx| {
        let Some(root) = ws.root(cx) else { return };
        let Ok(program) = fake::write(&root.join(".glint/fake-ultracode"), &script) else {
            return;
        };
        ws.open_agent_chat(window, cx);
        for view in shot_chats(ws, cx) {
            view.update(cx, |view, cx| {
                view.set_program(&program.display().to_string(), window, cx);
                view.set_preferences(&preferences, cx);
                view.set_ultracode(true, cx);
                view.send(message, cx);
            });
        }
    })];
    for _ in 0..3 {
        steps.push(step(|ws, _, cx| {
            std::thread::sleep(std::time::Duration::from_millis(350));
            for view in shot_chats(ws, cx) {
                view.update(cx, |view, cx| view.pump(cx));
            }
        }));
    }
    steps
}

/// The model menu of a chat with Ultracode asked for: on, with Fast mode, or with a model that
/// cannot have it.
pub(crate) fn ultracode_scene(available: bool) -> Vec<Step> {
    use glint_agent::fake::{self, Step as Say};
    let model = if available {
        "claude-opus-5-6"
    } else {
        "claude-opus-4-6"
    };
    let lines = vec![
        Say::Say(
            serde_json::json!({"type": "assistant", "message": {"id": "m1", "content": [
                {"type": "text", "text": "The caret now jumps straight to its target when `reduce_motion` is set, and a new test covers it."}]}})
            .to_string(),
        ),
        Say::Say(r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":64000}"#.into()),
    ];
    let mut steps = ultracode_chat(
        fake::ultracode(available, true, available, model),
        lines,
        glint_agent_ui::agent::ChatPreferences {
            model: model.into(),
            effort: Some("high".into()),
            fast: Some(available),
            ..Default::default()
        },
        "Make the caret animation respect Reduce Motion.",
    );
    steps.push(click_on("agent-model"));
    steps
}

/// What a scene of a workflow shows.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum WorkflowShot {
    Running,
    Done,
    Permission,
}

pub(crate) fn workflow_scene(shot: WorkflowShot) -> Vec<Step> {
    use glint_agent::fake::{self, Step as Say, workflow};
    use serde_json::json;
    let script = "export const meta = {\n  name: 'review-changes',\n  description: 'Review the branch from four sides, then check each finding',\n  phases: [{ title: 'Review' }, { title: 'Verify' }],\n}\n\nconst sides = ['bugs', 'performance', 'tests', 'documentation']\n\nphase('Review')\nconst found = await parallel(\n  sides.map((side) => () => agent(`Review the diff for ${side}`, { label: side })),\n)\n\nphase('Verify')\nconst checked = await parallel(\n  found.filter(Boolean).map((finding) => () => agent(`Is this real? ${finding}`)),\n)\nreturn checked.filter(Boolean)";
    // Two runs are to fit in one picture.
    let script = if shot == WorkflowShot::Done {
        "export const meta = {\n  name: 'review-changes',\n  description: 'Review the branch, then check it',\n  phases: [{ title: 'Review' }, { title: 'Verify' }],\n}\nphase('Review')\nconst found = await agent('Review the diff')\nphase('Verify')\nreturn agent(`Is this real? ${found}`)"
    } else {
        script
    };
    let say = |line: serde_json::Value| Say::Say(line.to_string());
    let call = |tool: &str| {
        say(
            json!({"type": "assistant", "message": {"id": format!("m-{tool}"), "content": [
            {"type": "tool_use", "id": tool, "name": "Workflow", "input": {"script": script}}]}}),
        )
    };
    let text = |id: &str, text: &str| {
        say(
            json!({"type": "assistant", "message": {"id": id, "content": [
            {"type": "text", "text": text}]}}),
        )
    };
    let launched = |tool: &str| {
        let mut steps = workflow::launched(tool, "review-changes");
        steps[0] = call(tool);
        steps
    };
    let done = |label: &str, phase: u64, said: &str| {
        let mut agent = workflow::agent(label, phase, "done");
        agent["resultPreview"] = said.into();
        agent
    };
    let result = || {
        say(
            json!({"type": "result", "subtype": "success", "is_error": false, "duration_ms": 21_000}),
        )
    };
    let mut lines = Vec::new();
    if shot != WorkflowShot::Done {
        lines.push(text(
            "m0",
            "I'll review the branch from four sides at once, then check every finding.",
        ));
    }
    match shot {
        WorkflowShot::Running => {
            lines.extend(launched("w1"));
            let mut tests = workflow::agent("tests", 1, "start");
            let started = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| saturate::<u64>(since.as_millis()))
                .saturating_sub(12_000);
            tests["startedAt"] = started.into();
            let mut queued = workflow::agent("documentation", 1, "start");
            if let Some(agent) = queued.as_object_mut() {
                agent.remove("startedAt");
            }
            lines.push(workflow::progress(
                "w1",
                json!([
                    workflow::phase(1, "Review"),
                    workflow::phase(2, "Verify"),
                    done("bugs", 1, "One finding: the glide is skipped, but the blink timer still restarts on every move."),
                    workflow::agent("performance", 1, "error"),
                    tests,
                    queued,
                ]),
            ));
            lines.push(text(
                "m2",
                "The review runs in the background. I'll go on when it ends.",
            ));
            lines.push(result());
        }
        WorkflowShot::Done => {
            for tool in ["w0", "w1"] {
                lines.extend(launched(tool));
                lines.push(workflow::progress(
                    tool,
                    json!([
                        workflow::phase(1, "Review"),
                        workflow::phase(2, "Verify"),
                        done(
                            "bugs",
                            1,
                            "One finding: the blink timer still restarts on every move."
                        ),
                        done("tests", 1, "Nothing to add."),
                        done(
                            "the blink timer",
                            2,
                            "Real: `restart` runs before the check."
                        ),
                    ]),
                ));
                lines.push(say(
                    json!({"type": "system", "subtype": "task_notification",
                    "task_id": format!("task-{tool}"), "tool_use_id": tool, "status": "completed",
                    "summary": "Dynamic workflow completed", "usage": {"duration_ms": 72_000}}),
                ));
                lines.push(text(&format!("m-after-{tool}"), "One finding is real."));
            }
            lines.push(result());
        }
        WorkflowShot::Permission => {
            lines.push(call("w1"));
            lines.push(say(
                json!({"type": "control_request", "request_id": "perm-1", "request": {
                "subtype": "can_use_tool", "tool_name": "Workflow", "tool_use_id": "w1",
                "description": "Review the branch from four sides, then check each finding",
                "input": {"script": script}}}),
            ));
        }
    }
    let mut steps = ultracode_chat(
        fake::ultracode(true, true, true, "claude-opus-5-6"),
        lines,
        glint_agent_ui::agent::ChatPreferences {
            model: "claude-opus-5-6".into(),
            effort: Some("high".into()),
            ..Default::default()
        },
        "Review my branch thoroughly.",
    );
    match shot {
        // Its first phase, opened: "Review".
        WorkflowShot::Running => steps.push(click_at(1065., 256.)),
        WorkflowShot::Done => {
            steps.push(step(|ws, _, cx| {
                for view in shot_chats(ws, cx) {
                    view.update(cx, |view, cx| view.toggle_tool("w1", cx));
                }
            }));
            steps.push(step(|_, _, _| {}));
            // "Script", under the phases of the run just opened.
            steps.push(click_at(1046., 328.));
        }
        WorkflowShot::Permission => {}
    }
    steps.push(step(|_, _, _| {}));
    steps
}

/// A chat with a chosen effort (Opus 5.6, Extra), its model menu open, and the
/// pointer on the menu's "Effort: Extra ›".
///
/// With `dock`, the chat is a running one, whose model button is under the
/// field, and the right panel is `dock` px wide, which moves the button away
/// from the window's edge. Without it, the chat is a blank one, and the menu
/// opens from the model select on Claude's card.
fn effort_submenu(open_files: &Arc<StepFn>, dock: Option<f32>) -> Vec<Step> {
    let open_files = open_files.clone();
    let mut steps = vec![step(move |ws, window, cx| open_files(ws, window, cx))];
    if dock.is_some() {
        steps.extend(agent_scene());
    }
    steps.push(step(move |ws, window, cx| {
        match dock {
            Some(width) => ws.set_dock_size(Dock::Right, width, cx),
            None => ws.open_agent_chat(window, cx),
        }
        for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
            let view = item.read(cx).tool().clone();
            view.update(cx, |view, cx| {
                view.set_preferences(
                    &glint_agent_ui::agent::ChatPreferences {
                        model: "claude-opus-5-6".into(),
                        effort: Some("xhigh".into()),
                        ..Default::default()
                    },
                    cx,
                );
            });
        }
    }));
    steps.push(click_on(if dock.is_some() {
        "agent-model"
    } else {
        "agent-card-model-claude"
    }));
    steps.push(step(|_, window, cx| {
        use gpui_kit::test::TestQueryExt as _;
        use gpui_kit::{Modifiers, MouseMoveEvent, PlatformInput};
        let Some(row) = window.try_find_by_label("Effort: Extra") else {
            return;
        };
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: row.bounds().center(),
                pressed_button: None,
                modifiers: Modifiers::default(),
            }),
            cx,
        );
    }));
    steps
}

/// The scenes of the agents a person adds: every agent's card, the Agents picker, an added agent's
/// chat and its menus, what it lacks, its download and signing in.
fn acp_agent_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    let files = || {
        let f = open_files.clone();
        step(move |ws, window, cx| f(ws, window, cx))
    };
    let pump = || {
        step(|ws, _, cx| {
            std::thread::sleep(std::time::Duration::from_millis(350));
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| {
                    view.pump(cx);
                    view.pump_sign_in(cx);
                });
            }
        })
    };
    let lacking = |id: &'static str, missing: fn() -> glint_agent::acp::launch::Missing| {
        vec![
            files(),
            step(move |ws, window, cx| {
                shot_agents_running(ws, &[(id, None)], cx);
                ws.open_agent_chat(window, cx);
                if let Some(agent) = glint_tools::agents::find(id, cx) {
                    for view in shot_chats(ws, cx) {
                        view.update(cx, |view, cx| view.set_agent(agent, window, cx));
                    }
                }
            }),
            pump(),
            step(move |ws, _, cx| {
                for view in shot_chats(ws, cx) {
                    view.update(cx, |view, cx| view.show_lacking(missing(), cx));
                }
            }),
        ]
    };
    let uv = || lacking("fast-agent", || glint_agent::acp::launch::Missing::Uv);
    vec![
        // Five agents' cards side by side, then Add Agent.
        scene(
            "agent-cards-many",
            vec![
                files(),
                step(|ws, window, cx| {
                    shot_agents(ws, None, cx);
                    ws.open_agent_chat(window, cx);
                }),
                step(|ws, _, cx| ws.set_dock_size(Dock::Right, 760., cx)),
                pump(),
            ],
        ),
        // The same in the side panel as it opens: the cards stacked.
        scene(
            "agent-cards-many-narrow",
            vec![
                files(),
                step(|ws, window, cx| {
                    shot_agents(ws, None, cx);
                    ws.open_agent_chat(window, cx);
                }),
                pump(),
            ],
        ),
        // The Agents picker, an added agent selected (⌘↵ Remove).
        scene(
            "agent-picker",
            vec![
                files(),
                step(|ws, window, cx| {
                    shot_agents(ws, None, cx);
                    ws.open_agents_picker(glint_pickers::agents_picker::AgentsTab::Agents, window, cx);
                    if let Some(picker) = ws.agents_picker().cloned() {
                        picker.update(cx, |picker, cx| {
                            glint_ui::picker::PickerDelegate::set_selected_index(
                                &mut picker.delegate,
                                3,
                                window,
                                cx,
                            );
                            cx.notify();
                        });
                    }
                }),
            ],
        ),
        // The ACP Registry tab, OpenCode's detail under the list.
        scene(
            "agent-picker-registry",
            vec![
                files(),
                step(|ws, window, cx| {
                    shot_agents(ws, None, cx);
                    ws.open_agents_picker(
                        glint_pickers::agents_picker::AgentsTab::Registry,
                        window,
                        cx,
                    );
                    let Ok(registry) = glint_agent::registry::Registry::parse(include_str!(
                        "../../../glint-agent/tests/fixtures/registry.json"
                    )) else {
                        return;
                    };
                    let Some(picker) = ws.agents_picker().cloned() else {
                        return;
                    };
                    picker.update(cx, |picker, cx| {
                        picker.delegate.set_registry(
                            glint_pickers::agents_picker::RegistryState::Read {
                                agents: glint_pickers::agents_picker::registry_rows(
                                    &registry,
                                    Some("darwin-aarch64"),
                                ),
                                stale: None,
                            },
                        );
                        let at = picker
                            .delegate
                            .row_labels()
                            .iter()
                            .position(|label| label == "OpenCode")
                            .unwrap_or(0);
                        glint_ui::picker::PickerDelegate::set_selected_index(
                            &mut picker.delegate,
                            at,
                            window,
                            cx,
                        );
                        picker.matches_updated(window, cx);
                    });
                }),
            ],
        ),
        scene("agent-acp", {
            let mut steps = vec![files()];
            steps.extend(acp_chat_scene());
            steps
        }),
        // Its own modes, then Run everything.
        scene("agent-acp-mode-menu", {
            let mut steps = vec![files()];
            steps.extend(acp_chat_scene());
            steps.push(click_at(1116., 841.));
            steps
        }),
        scene(
            "agent-runtime-node",
            lacking("github-copilot-cli", || {
                glint_agent::acp::launch::Missing::Node
            }),
        ),
        scene("agent-runtime-uv", uv()),
        on(Platform::Windows, scene("win-agent-runtime-uv", uv())),
        // Gemini CLI picked in a folder the person has not trusted: it does not start, and
        // its card says why, with Trust Folder. The cards stay, to pick
        // Claude Code or Codex.
        scene(
            "agent-untrusted",
            vec![
                files(),
                step(|ws, window, cx| {
                    shot_agents(ws, None, cx);
                    ws.open_agent_chat(window, cx);
                    if let Some(agent) = glint_tools::agents::find("gemini", cx) {
                        for view in shot_chats(ws, cx) {
                            view.update(cx, |view, cx| view.set_agent(agent, window, cx));
                        }
                    }
                }),
                pump(),
                step(|ws, _, cx| {
                    for view in shot_chats(ws, cx) {
                        view.update(cx, |view, cx| view.show_untrusted(cx));
                    }
                }),
            ],
        ),
        // OpenCode's build downloading (from a server here that never
        // finishes).
        scene(
            "agent-download",
            vec![
                files(),
                step(|ws, window, cx| {
                    shot_agents(ws, None, cx);
                    ws.open_agent_chat(window, cx);
                    if let Some(agent) = glint_tools::agents::find("opencode", cx) {
                        for view in shot_chats(ws, cx) {
                            view.update(cx, |view, cx| view.set_agent(agent, window, cx));
                        }
                    }
                }),
                pump(),
                step(|ws, _, cx| {
                    let Some(address) = slow_download() else {
                        return;
                    };
                    for view in shot_chats(ws, cx) {
                        view.update(cx, |view, cx| {
                            view.show_lacking(
                                glint_agent::acp::launch::Missing::Download {
                                    version: "2.4.2".into(),
                                    build: Box::new(glint_agent::registry::Build {
                                        archive: format!("{address}/opencode-darwin-arm64.zip"),
                                        sha256: None,
                                        cmd: "./opencode".into(),
                                        args: vec!["acp".into()],
                                        env: Default::default(),
                                    }),
                                },
                                cx,
                            );
                            view.start_download(cx);
                        });
                    }
                }),
                step(|_, _, _| std::thread::sleep(std::time::Duration::from_millis(600))),
                pump(),
            ],
        ),
        // A real agent from the ACP registry: the one GLINT_LIVE_AGENT names (GitHub Copilot by
        // default), from the real registry, with Glint's own folders. It gets ready (a build is
        // downloaded), takes one short turn and opens again from its session. Like every `-live`
        // scene it runs only when named in full: it needs the network, and an account the agent is
        // signed in to.
        scene(
            "agent-acp-live",
            vec![
                files(),
                step(|ws, window, cx| {
                    let id = std::env::var("GLINT_LIVE_AGENT")
                        .unwrap_or_else(|_| "github-copilot-cli".into());
                    let Some(folders) = glint_app::agents::folders() else {
                        return;
                    };
                    let address = glint_settings::settings::AGENT_REGISTRY;
                    let loaded = glint_agent::registry::load(
                        &folders.cache,
                        address,
                        glint_agent::registry::Read::Asked,
                        std::time::SystemTime::now(),
                    );
                    let registry = loaded.copy.map(|copy| copy.registry);
                    let info = glint_app::agents::info(
                        &id,
                        &glint_settings::settings::AgentServerSettings::default(),
                        registry.as_ref(),
                        Some(&folders.cache),
                    );
                    let agent = info.agent;
                    glint_tools::agents::set_agents(
                        glint_tools::agents::Agents {
                            added: vec![info],
                            folders: Some(folders),
                            registry: address.into(),
                            profiles: Vec::new(),
                        },
                        cx,
                    );
                    ws.open_agent_chat(window, cx);
                    for view in shot_chats(ws, cx) {
                        view.update(cx, |view, cx| {
                            view.set_agent(agent, window, cx);
                            view.get_ready_with_download(cx);
                            view.send(
                                "In two sentences: what does crates/glint-editor/src/caret.rs do? Read it first.",
                                cx,
                            );
                        });
                    }
                }),
            ]
            .into_iter()
            // A build's download and the turn: ten minutes at most, a second
            // a step, so the app runs its own tasks between them (a step
            // holds the main thread). What the chat is doing is printed
            // every five seconds.
            .chain((0..600).map(|second| {
                step(move |ws, _, cx| {
                    let mut waiting = false;
                    for view in shot_chats(ws, cx) {
                        view.update(cx, |view, cx| {
                            view.pump(cx);
                            view.pump_sign_in(cx);
                        });
                        // Done when the turn ended, or it waits for the
                        // person (a permission, a sign-in). Not before:
                        // between the build's download and the turn the
                        // chat is neither waiting nor running.
                        let view = view.read(cx);
                        let thread = view.session().thread();
                        let ended = thread.entries().iter().any(|entry| {
                            matches!(entry.kind, glint_agent::EntryKind::TurnEnd(_))
                        });
                        let asks =
                            !thread.pending_permissions().is_empty() || view.offers_sign_in();
                        waiting |= !ended && !asks;
                        if waiting && second % 5 == 0 {
                            let card = view
                                .ready_card()
                                .map(|card| format!("{} {:?}", card.title, card.lines))
                                .unwrap_or_default();
                            println!(
                                "agent-acp-live {second:>4}s: downloading {}, waiting message {}, can start {}, running {}, {} entries {}",
                                view.is_downloading(),
                                view.waiting_message().is_some(),
                                view.session().can_start(),
                                thread.is_running(),
                                thread.entries().len(),
                                card
                            );
                        }
                    }
                    if waiting {
                        std::thread::sleep(std::time::Duration::from_secs(1));
                    }
                })
            }))
            .chain([
                // The turn ended: the chat opened again from its session,
                // as its row in Chats opens it (`session/load`).
                step(|ws, window, cx| {
                    for view in shot_chats(ws, cx) {
                        let (ended, agent, session) = {
                            let view = view.read(cx);
                            let ended = view.session().thread().entries().iter().any(|entry| {
                                matches!(entry.kind, glint_agent::EntryKind::TurnEnd(_))
                            });
                            let session = view.session().session_id().map(str::to_string);
                            (ended, view.agent(), session)
                        };
                        let (true, Some(session)) = (ended, session) else {
                            continue;
                        };
                        println!("agent-acp-live: the turn ended; opening session {session} again");
                        view.update(cx, |view, cx| {
                            view.start_over(window, cx);
                            view.restore_state(
                                &serde_json::json!({ "agent": agent.as_str(), "session": session }),
                                cx,
                            );
                        });
                    }
                }),
            ])
            .chain((0..120).map(|second| {
                step(move |ws, _, cx| {
                    let mut opening = false;
                    for view in shot_chats(ws, cx) {
                        view.update(cx, |view, cx| view.pump(cx));
                        let view = view.read(cx);
                        let reopened = view.session().session_id().is_some() && !view.is_blank();
                        opening |= !reopened && view.session().thread().entries().is_empty();
                        if second == 0 || (!opening && second % 30 == 0) {
                            println!(
                                "agent-acp-live: reopened {reopened}, {} entries",
                                view.session().thread().entries().len()
                            );
                        }
                    }
                    if opening {
                        std::thread::sleep(std::time::Duration::from_secs(1));
                    }
                })
            }))
            .collect(),
        ),
        scene("agent-sign-in-methods", {
            let mut steps = vec![files()];
            steps.extend(sign_in_scene(false));
            steps
        }),
        scene("agent-sign-in-terminal", {
            let mut steps = vec![files()];
            steps.extend(sign_in_scene(true));
            steps
        }),
    ]
}

/// A chat with Gemini CLI (a stand-in) in the middle of a turn: its own
/// modes and models, a reply and a step.
fn acp_chat_scene() -> Vec<Step> {
    acp_chat_scene_with("gemini")
}

/// [`acp_chat_scene`] with the added agent `id` (one of [`shot_agents_running`]'s).
pub(crate) fn acp_chat_scene_with(id: &'static str) -> Vec<Step> {
    use glint_agent::fake::{self, Step as Say};
    let wait = || {
        step(|ws, _, cx| {
            std::thread::sleep(std::time::Duration::from_millis(350));
            for view in shot_chats(ws, cx) {
                view.update(cx, |view, cx| {
                    view.pump(cx);
                    view.pump_sign_in(cx);
                });
            }
        })
    };
    vec![
        step(move |ws, window, cx| {
            let Some(root) = ws.root(cx) else { return };
            let say = |value: serde_json::Value| Say::Say(value.to_string());
            let update = |update: serde_json::Value| {
                say(
                    serde_json::json!({"jsonrpc": "2.0", "method": "session/update",
                    "params": {"sessionId": "shot-gemini", "update": update}}),
                )
            };
            let chunk = |kind: &str, text: &str| {
                update(serde_json::json!({"sessionUpdate": kind,
                    "content": {"type": "text", "text": text}}))
            };
            let steps = vec![
                Say::Read,
                say(serde_json::json!({"jsonrpc": "2.0", "id": 1, "result": {
                    "protocolVersion": 1,
                    "agentCapabilities": {"loadSession": true,
                        "promptCapabilities": {"image": true}},
                    "authMethods": []}})),
                Say::Read,
                say(serde_json::json!({"jsonrpc": "2.0", "id": 2, "result": {
                    "sessionId": "shot-gemini",
                    "modes": {"currentModeId": "default", "availableModes": [
                        {"id": "default", "name": "Default", "description": "Asks before edits and commands"},
                        {"id": "auto_edit", "name": "Auto Edit", "description": "Edits files without asking"},
                        {"id": "yolo", "name": "YOLO", "description": "Never asks"}]},
                    "configOptions": [
                        {"id": "model", "name": "Model", "category": "model", "type": "select",
                         "currentValue": "gemini-3-pro", "options": [
                            {"value": "gemini-3-pro", "name": "Gemini 3 Pro"},
                            {"value": "gemini-3-flash", "name": "Gemini 3 Flash"}]}]}})),
                Say::Read,
                chunk(
                    "agent_message_chunk",
                    "I'll look at how the caret glides, then make it respect **Reduce Motion**.",
                ),
                update(
                    serde_json::json!({"sessionUpdate": "tool_call", "toolCallId": "search-1",
                    "title": "Search for ease_out_cubic", "kind": "search", "status": "completed",
                    "rawInput": {"pattern": "ease_out_cubic", "path": "crates"}}),
                ),
                chunk(
                    "agent_message_chunk",
                    "`EditorElement::paint_carets` drives the glide. It can jump straight to the target when `reduce_motion` is set.",
                ),
                say(
                    serde_json::json!({"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "end_turn"}}),
                ),
                Say::Read,
            ];
            let Ok(written) = fake::write(&root.join(format!(".glint/fake-{id}")), &steps) else {
                return;
            };
            // Named as the agent's own program, which the sign-in card shows.
            let script = written.with_file_name(id);
            if std::fs::rename(&written, &script).is_err() {
                return;
            }
            shot_agents_running(ws, &[(id, Some(script))], cx);
            ws.open_agent_chat(window, cx);
            let Some(agent) = glint_tools::agents::find(id, cx) else {
                return;
            };
            for view in shot_chats(ws, cx) {
                view.update(cx, |view, cx| {
                    view.set_agent(agent, window, cx);
                    view.send("Make the caret animation respect Reduce Motion.", cx);
                });
            }
        }),
        wait(),
        wait(),
        wait(),
    ]
}

/// A chat with Gemini CLI (a stand-in) that asks to sign in: its two
/// methods; with `terminal`, its terminal sign-in running.
fn sign_in_scene(terminal: bool) -> Vec<Step> {
    use glint_agent::fake::{self, Step as Say};
    let wait = || {
        step(|ws, _, cx| {
            std::thread::sleep(std::time::Duration::from_millis(350));
            for view in shot_chats(ws, cx) {
                view.update(cx, |view, cx| {
                    view.pump(cx);
                    view.pump_sign_in(cx);
                });
            }
        })
    };
    let mut steps = vec![step(|ws, window, cx| {
        let Some(root) = ws.root(cx) else { return };
        let say = |value: serde_json::Value| Say::Say(value.to_string());
        let steps = vec![
            Say::Read,
            say(serde_json::json!({"jsonrpc": "2.0", "id": 1, "result": {
                "protocolVersion": 1,
                "agentCapabilities": {"loadSession": true, "promptCapabilities": {}},
                "authMethods": [
                    {"id": "oauth-personal", "name": "Log in with Google",
                     "description": "Opens Google's sign-in page in your browser"},
                    {"id": "gemini-api-key", "name": "Use a Gemini API key",
                     "description": "Asks for the key in a terminal", "type": "terminal",
                     "args": ["--login"]}]}})),
            Say::Read,
            say(serde_json::json!({"jsonrpc": "2.0", "id": 2,
                "error": {"code": -32000, "message": "Authentication required"}})),
            Say::Read,
        ];
        let Ok(written) = fake::write(&root.join(".glint/fake-gemini-sign-in"), &steps) else {
            return;
        };
        // Named as the agent's own program, which the sign-in card shows.
        let script = written.with_file_name("gemini");
        if std::fs::rename(&written, &script).is_err() {
            return;
        }
        shot_agents(ws, Some(script), cx);
        ws.open_agent_chat(window, cx);
        let Some(agent) = glint_tools::agents::find("gemini", cx) else {
            return;
        };
        for view in shot_chats(ws, cx) {
            view.update(cx, |view, cx| {
                view.set_agent(agent, window, cx);
                view.send("Make the caret animation respect Reduce Motion.", cx);
            });
        }
    })];
    steps.extend([wait(), wait()]);
    if terminal {
        steps.push(step(|ws, _, cx| {
            for view in shot_chats(ws, cx) {
                let Some(method) = view.read(cx).sign_in_methods().into_iter().nth(1) else {
                    continue;
                };
                view.update(cx, |view, cx| view.sign_in_with(&method, cx));
            }
        }));
        steps.push(wait());
    }
    steps
}

/// A server on 127.0.0.1 that starts a 37 MB download and then stalls, so
/// the download card shows its progress. Its address.
fn slow_download() -> Option<String> {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
    let address = format!("http://{}", listener.local_addr().ok()?);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut request = [0u8; 4096];
                if stream.read(&mut request).is_err() {
                    return;
                }
                let total = 37 * 1024 * 1024 + 300 * 1024;
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
                )
                .ok();
                let chunk = vec![0u8; 1024 * 1024];
                for _ in 0..12 {
                    if stream.write_all(&chunk).is_err() {
                        return;
                    }
                }
                std::thread::sleep(std::time::Duration::from_secs(600));
            });
        }
    });
    Some(address)
}
