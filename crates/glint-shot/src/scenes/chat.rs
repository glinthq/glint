//! A chat with an agent: its messages, cards, input and terminal chats.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use glint_app::workspace::IslandRef;
use glint_app::workspace::pane::DropTarget;
use glint_base::tools::Dock;
use gpui_kit::px;

use crate::demo::Demo;
use crate::scene::{Scene, Step, click_at, click_on, files, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "agent-slash-skills",
    "agent-cards-wide",
    "agent-empty",
    "agent-chat",
    // A chat with the window to itself.
    "agent-chat-wide",
    "agent-reply-wide",
    // The questions one at a time.
    "agent-question",
    "agent-question-second",
    // Following the agent, terminal chats.
    "agent-follow-off",
    "agent-follow-on",
    "agent-follow-stopped",
    "agent-terminal-menu",
    "agent-terminal-working",
    "agent-terminal-waiting",
    "agent-reply-pictures",
    "agent-reply-pictures-address",
    "agent-long-message",
    "agent-long-message-open",
];

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let open_files = &demo.open_files;
    vec![
        scene(
            "agent-empty",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.open_agent_chat(window, cx)),
            ],
        ),
        // A blank chat in a wide panel: the agent cards in a row.
        scene(
            "agent-cards-wide",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.open_agent_chat(window, cx)),
                // A wide right panel: the cards side by side.
                step(|ws, _, cx| ws.set_dock_size(Dock::Right, 760., cx)),
                step(|_, _, _| {}),
            ],
        ),
        scene(
            "agent-mode-menu",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.open_agent_chat(window, cx)),
                // The mode button under the field, left of the microphone.
                click_at(1060., 841.),
            ],
        ),
        scene(
            "agent-model-menu",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.open_agent_chat(window, cx)),
                // The model select on Claude's card.
                click_on("agent-card-model-claude"),
            ],
        ),
        scene("agent-chat-hover", {
            // The steps opened, the pointer over a change's file header: it lights
            // up and shows that it opens the file.
            let mut steps = vec![files(open_files)];
            steps.extend(agent_scene());
            steps.push(step(|ws, _, cx| {
                for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                    let view = item.read(cx).tool().clone();
                    view.update(cx, |view, cx| view.set_steps_open("t1", true, cx));
                }
            }));
            steps.push(step(|_, _, _| {}));
            steps.push(step(|_, window, cx| {
                use gpui_kit::{Modifiers, MouseMoveEvent, PlatformInput, point};
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: point(px(1150.), px(166.)),
                        pressed_button: None,
                        modifiers: Modifiers::default(),
                    }),
                    cx,
                );
            }));
            steps
        }),
        // A permission request for a long script: the command in a box that
        // scrolls, the answer's buttons in sight.
        scene("agent-long-command", {
            use glint_agent::fake::{self, Step as Say};
            let mut steps = vec![files(open_files)];
            steps.push(step(|ws, window, cx| {
                let Some(root) = ws.root(cx) else { return };
                let command = std::iter::once("python3 - <<'EOF'".to_string())
                    .chain(["import io", "", "def edit(path, pairs):"].map(String::from))
                    .chain((1..90).map(|n| {
                        format!("    src = src.replace(old_{n}, new_{n})  # step {n} of the rewrite")
                    }))
                    .chain(std::iter::once("EOF".to_string()))
                    .collect::<Vec<_>>()
                    .join("\n");
                let script = fake::write(
                    &root.join(".glint/fake-agent-long"),
                    &[
                        Say::Read,
                        fake::initialized(),
                        fake::session_started("shot-long"),
                        Say::Read,
                        Say::Say(
                            serde_json::json!({"type": "assistant", "message": {"id": "m1", "content": [
                                {"type": "text", "text": "I'll shorten the comments with a script."}]}})
                            .to_string(),
                        ),
                        Say::Say(
                            serde_json::json!({"type": "assistant", "message": {"id": "m1", "content": [
                                {"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": command}}]}})
                            .to_string(),
                        ),
                        Say::Say(
                            serde_json::json!({"type": "control_request", "request_id": "p1", "request": {
                                "subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": "t1",
                                "input": {"command": command}}})
                            .to_string(),
                        ),
                        Say::Read,
                    ],
                );
                let Ok(script) = script else { return };
                ws.open_agent_chat(window, cx);
                for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                    let view = item.read(cx).tool().clone();
                    view.update(cx, |view, cx| {
                        view.set_program(&script.display().to_string(), window, cx);
                        view.send("Shorten the comments in the proofs block", cx);
                    });
                }
            }));
            for _ in 0..3 {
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
        scene("agent-chat", {
            let mut steps = vec![files(open_files)];
            steps.extend(agent_scene());
            steps
        }),
        // The chat alone in the window: a column in the middle, its steps, its permission card and
        // its field in it.
        scene("agent-chat-wide", {
            let mut steps = agent_scene();
            steps.extend(alone());
            steps
        }),
        // The same with long lines to read, in the bubble and in the reply.
        scene("agent-reply-wide", {
            let mut steps = long_reply_scene();
            steps.extend(alone());
            steps
        }),
        // Pictures in a reply are links: badges, one with a long description, one among words, and
        // two in a table that have no description.
        scene("agent-reply-pictures", {
            let mut steps = vec![files(open_files)];
            steps.extend(reply_pictures_scene());
            steps
        }),
        // The pointer resting on the long one: a tooltip says where it goes.
        scene("agent-reply-pictures-address", {
            let mut steps = vec![files(open_files)];
            steps.extend(reply_pictures_scene());
            steps.push(step(|_, window, cx| {
                use gpui_kit::{Modifiers, MouseMoveEvent, PlatformInput, point};
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: point(px(LONG_PICTURE_LINK.0), px(LONG_PICTURE_LINK.1)),
                        pressed_button: None,
                        modifiers: Modifiers::default(),
                    }),
                    cx,
                );
            }));
            steps.extend([step(|_, _, _| {}), step(|_, _, _| {})]);
            steps
        }),
        // Terminal chats. The Terminal list under a blank chat's cards; a terminal chat whose
        // program prints; one that rang its bell out of sight, in Chats.
        scene(
            "agent-terminal-menu",
            terminal_scene(files(open_files), TerminalShot::Menu),
        ),
        scene(
            "agent-terminal-working",
            terminal_scene(files(open_files), TerminalShot::Working),
        ),
        scene(
            "agent-terminal-waiting",
            terminal_scene(files(open_files), TerminalShot::Waiting),
        ),
        // The crosshair under the field, off and on (the files the agent read and edited opened as
        // it went, the last one in front), and the info bar's line once the person's own move
        // stopped it.
        scene("agent-follow-off", {
            let mut steps = vec![files(open_files)];
            steps.extend(agent_scene());
            steps
        }),
        scene("agent-follow-on", follow_scene(files(open_files), false)),
        scene(
            "agent-follow-stopped",
            follow_scene(files(open_files), true),
        ),
        // The field's slash list: Claude Code's commands (a stand-in's
        // handshake), then the chat's own.
        scene("agent-slash", {
            let mut steps = vec![files(open_files)];
            steps.extend(slash_scene("/"));
            steps
        }),
        // The project's skills between the agent's commands and the chat's: a Codex chat, which has
        // no commands of its own.
        Scene {
            fresh: true,
            ..scene("agent-slash-skills", {
                let mut steps = vec![files(open_files)];
                steps.extend(skills_scene());
                steps
            })
        },
        // "/model ": the model menu's models, the chosen one ticked.
        scene("agent-slash-model", {
            let mut steps = vec![files(open_files)];
            steps.extend(slash_scene("/model "));
            steps
        }),
        scene("agent-dictation", {
            // Dictating: the words in the field as they come, the waveform, the
            // time, the language, Cancel and Done.
            use glint_agent_ui::agent::Recorder;
            use glint_media::dictation::{Language, Phase, Snapshot};
            use std::sync::{Arc, Mutex};
            struct Shot(Arc<Mutex<Snapshot>>);
            impl Recorder for Shot {
                fn snapshot(&self) -> Snapshot {
                    self.0.lock().map(|s| s.clone()).unwrap_or(Snapshot {
                        phase: Phase::Done,
                        text: String::new(),
                        level: 0.,
                    })
                }
                fn finish(&self) {}
                fn cancel(&self) {}
            }
            let mic = Arc::new(Mutex::new(Snapshot {
                phase: Phase::Listening,
                text: "Почему каретка дёргается, когда я быстро печатаю в длинной строке".into(),
                level: 0.,
            }));
            let mut steps = vec![files(open_files)];
            steps.extend(agent_scene());
            steps.push(step(move |ws, window, cx| {
                for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                    let view = item.read(cx).tool().clone();
                    let mic = mic.clone();
                    view.update(cx, |view, cx| {
                        view.set_dictation_languages(vec![
                            Language {
                                id: "ru-RU".into(),
                                name: "Russian".into(),
                                short: "RU".into(),
                            },
                            Language {
                                id: "en-US".into(),
                                name: "English".into(),
                                short: "EN".into(),
                            },
                        ]);
                        let recorder_mic = mic.clone();
                        view.set_recorder(std::rc::Rc::new(move |_: &str, _| {
                            Box::new(Shot(recorder_mic.clone())) as Box<dyn Recorder>
                        }));
                        view.start_dictation(window, cx);
                        // A few seconds of speech: the waveform fills.
                        for step in 0..28 {
                            let level = 0.25 + 0.6 * ((step as f32 * 0.9).sin().abs());
                            if let Ok(mut snapshot) = mic.lock() {
                                snapshot.level = level;
                            }
                            view.pump_dictation(window, cx);
                        }
                    });
                }
            }));
            steps.push(step(|_, _, _| {}));
            steps
        }),
        scene("agent-code-blocks", {
            // A reply with code: in the editor's colors, ▶ and Copy in the corner.
            use glint_agent::fake::{self, Step as Say};
            let mut steps = vec![files(open_files)];
            steps.push(step(|ws, window, cx| {
                let Some(root) = ws.root(cx) else { return };
                let reply = serde_json::json!({"type": "assistant", "message": {"id": "m1", "content": [{"type": "text", "text":
                    "Start it from the repository root:\n\n```bash\n# a release build opens faster\ncargo run --release -p glint-app -- .\n```\n\nThe glide is skipped here:\n\n```rust\nlet glide = if self.style.reduce_motion { 1.0 } else { caret.animation.progress() };\n```\n"}]}});
                let script = fake::write(
                    &root.join(".glint/fake-agent-blocks"),
                    &[
                        Say::Read,
                        fake::initialized(),
                        fake::session_started("shot-blocks"),
                        Say::Read,
                        Say::Say(reply.to_string()),
                        Say::Say(r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":2100,"total_cost_usd":0.02}"#.into()),
                    ],
                );
                let Ok(script) = script else { return };
                ws.open_agent_chat(window, cx);
                for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                    let view = item.read(cx).tool().clone();
                    view.update(cx, |view, cx| {
                        view.set_program(&script.display().to_string(), window, cx);
                        view.send("How do I start Glint?", cx);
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
        // The agent asks two things: the first is in sight.
        scene("agent-question", question_steps()),
        // The first is answered, and the second is in sight: Previous and Submit.
        scene("agent-question-second", {
            let mut steps = question_steps();
            steps.extend([click_at(1030., 615.), click_on("questionnaire-next")]);
            steps.push(click_at(1030., 640.));
            steps
        }),
        scene("agent-next-step", {
            // A chat the Claude app recorded: its next-step box as a card after
            // the reply, its answers as buttons.
            let mut steps = vec![files(open_files)];
            steps.push(step(|ws, window, cx| {
                let Some(root) = ws.root(cx) else { return };
                let path = root.join(".glint/app-session.jsonl");
                let lines = [
                    serde_json::json!({"type": "user", "sessionId": "app-shot", "message": {"role": "user", "content": "Glint crashes at launch"}}),
                    serde_json::json!({"type": "assistant", "sessionId": "app-shot", "message": {"id": "m1", "role": "assistant", "content": [
                        {"type": "tool_use", "id": "w1", "name": "mcp__ccd_turn__wrap_up", "input": {
                            "recap": "Fixed the crash at launch: the embedded Info.plist no longer names a bundle identifier. Committed, the release is rebuilt.",
                            "ask": "Run Glint again?",
                            "actions": [{"label": "I will"}, {"label": "Later"}]}}]}}),
                    serde_json::json!({"type": "assistant", "sessionId": "app-shot", "message": {"id": "m2", "role": "assistant", "content": [
                        {"type": "text", "text": "The crash came from the **Info.plist** the build embeds: GPUI took its bundle identifier for an app bundle and opened the notification center. It names none now."}]}}),
                ];
                let text = lines.iter().map(|line| line.to_string()).collect::<Vec<_>>().join("\n");
                if std::fs::write(&path, text).is_err() {
                    return;
                }
                ws.open_agent_chat(window, cx);
                for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                    let view = item.read(cx).tool().clone();
                    view.update(cx, |view, cx| {
                        view.open_session(
                            &glint_agent::history::SessionSummary {
                                id: "app-shot".into(),
                                title: "Glint crashes at launch".into(),
                                modified: std::time::SystemTime::now(),
                                path: path.clone(),
                                agent: glint_agent::Agent::Claude,
                                folder: std::path::PathBuf::new(),
                                branch: None,
                                profile: None,
                                machine: None,
                            },
                            cx,
                        )
                    });
                }
            }));
            steps
        }),
        scene("agent-tabs", {
            // Two chats side by side: the first goes on working in its tab, a
            // new one in front, each tab named by its chat.
            let mut steps = vec![files(open_files)];
            steps.extend(agent_scene());
            steps.push(step(|ws, window, cx| {
                for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                    let view = item.read(cx).tool().clone();
                    view.update(cx, |view, cx| view.new_chat(window, cx));
                }
            }));
            steps.push(step(|_, _, _| {}));
            steps
        }),
        scene("agent-chat-steps", {
            // The run of steps opened: every step, the change with its diff, the
            // command as a terminal shows it.
            let mut steps = vec![files(open_files)];
            steps.extend(agent_scene());
            steps.push(step(|ws, _, cx| {
                for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                    let view = item.read(cx).tool().clone();
                    view.update(cx, |view, cx| {
                        view.set_steps_open("t1", true, cx);
                        view.toggle_tool("t4", cx);
                    });
                }
            }));
            steps.push(step(|_, _, _| {}));
            steps
        }),
        scene("agent-attachments", {
            // A message sent with a picture and a file, and more waiting in the field.
            use glint_agent::fake::{self, Step as Say};
            let mut steps = vec![files(open_files)];
            steps.push(step(|ws, window, cx| {
                let Some(root) = ws.root(cx) else { return };
                let brand = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/brand");
                std::fs::create_dir_all(root.join("assets")).ok();
                let shot = root.join("assets/caret-glide.png");
                let icon = root.join("assets/app-icon.png");
                std::fs::copy(brand.join("png/app-icon-256.png"), &shot).ok();
                std::fs::copy(brand.join("png/app-icon-64.png"), &icon).ok();
                let script = fake::write(
                    &root.join(".glint/fake-agent-attachments"),
                    &[
                        Say::Read,
                        fake::initialized(),
                        fake::session_started("shot-attachments"),
                        Say::Read,
                        Say::Say(r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"The screenshot shows the caret mid-glide between two columns. That is the 70ms ease-out in `EditorElement::paint_carets`; `caret.rs` only stores the two ends."}]}}"#.into()),
                        Say::Say(r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":4200,"total_cost_usd":0.03}"#.into()),
                    ],
                );
                let Ok(script) = script else { return };
                ws.open_agent_chat(window, cx);
                for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                    let view = item.read(cx).tool().clone();
                    view.update(cx, |view, cx| {
                        view.set_program(&script.display().to_string(), window, cx);
                        view.attach_paths(
                            [
                                shot.clone(),
                                root.join("crates/glint-editor/src/caret.rs"),
                            ],
                            cx,
                        );
                        view.send("Why does the caret look blurry here?", cx);
                        view.attach_paths(
                            [icon.clone(), root.join("crates"), root.join("Cargo.toml")],
                            cx,
                        );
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
        // A pasted CI log: the message folds at twelve lines, fading out, with
        // Show more under it.
        scene("agent-long-message", {
            let mut steps = vec![files(open_files)];
            steps.extend(long_message_scene(false));
            steps
        }),
        // The same message opened: all of it, with Show less.
        scene("agent-long-message-open", {
            let mut steps = vec![files(open_files)];
            steps.extend(long_message_scene(true));
            steps
        }),
        scene("agent-drop", {
            // Files dragged from Finder over the chat: where they will land.
            let mut steps = vec![
                files(open_files),
                step(|ws, window, cx| ws.open_agent_chat(window, cx)),
            ];
            steps.push(step(|ws, window, cx| {
                use gpui_kit::{ExternalPaths, FileDropEvent, PlatformInput, point};
                let Some(root) = ws.root(cx) else { return };
                let position = point(px(1180.), px(420.));
                window.dispatch_event(
                    PlatformInput::FileDrop(FileDropEvent::Entered {
                        position,
                        paths: ExternalPaths(vec![root.join("Cargo.toml")].into()),
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::FileDrop(FileDropEvent::Pending { position }),
                    cx,
                );
            }));
            steps
        }),
    ]
}

/// The agent chat in the middle of a turn, driven by a scripted stand-in for the
/// Claude Code CLI: thinking, a reply, tool steps (one opened), a to-do list and
/// a permission request waiting for an answer.
/// A blank chat whose field holds `text`, its agent a stand-in Claude Code
/// that lists commands as Claude Code's handshake does.
fn slash_scene(text: &'static str) -> Vec<Step> {
    use glint_agent::fake::{self, Step as Say};
    vec![
        step(|ws, window, cx| ws.open_agent_chat(window, cx)),
        step(move |ws, window, cx| {
            let Some(root) = ws.root(cx) else { return };
            let commands: Vec<serde_json::Value> = [
                ("add-dir", "Add a working directory", "<path>"),
                ("agents", "Manage the agents' configurations", ""),
                ("compact", "Clear the history, keeping a summary", "[instructions]"),
                ("context", "Show how much context is used", ""),
                ("cost", "Show the session's cost and duration", ""),
                ("init", "Write a CLAUDE.md for the codebase", ""),
                ("pr-comments", "Get a pull request's comments", ""),
                ("review", "Review a pull request", "[number]"),
                ("security-review", "Review the branch's changes for security", ""),
            ]
            .iter()
            .map(|(name, description, hint)| {
                serde_json::json!({"name": name, "description": description, "argumentHint": hint})
            })
            .collect();
            let handshake = serde_json::json!({"type": "control_response", "response": {
            "subtype": "success", "request_id": "glint_1", "response": {
                "commands": commands,
                "models": [
                    {"value": "default", "displayName": "Default", "description": "Opus"},
                    {"value": "sonnet", "displayName": "Sonnet", "description": "Everyday work"},
                ]}}});
            let Ok(script) = fake::write(
                &root.join(".glint/fake-slash-agent"),
                &[Say::Read, Say::Say(handshake.to_string()), Say::Read],
            ) else {
                return;
            };
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| {
                    view.set_program(&script.display().to_string(), window, cx);
                    view.insert_into_prompt(text, window, cx);
                });
            }
        }),
        step(|ws, _, cx| {
            std::thread::sleep(std::time::Duration::from_millis(400));
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| view.pump(cx));
            }
        }),
    ]
}

/// A blank Codex chat with "/" in its field, in a project with skills.
fn skills_scene() -> Vec<Step> {
    vec![
        step(|ws, window, cx| ws.open_agent_chat(window, cx)),
        step(|ws, window, cx| {
            let Some(root) = ws.root(cx) else { return };
            for (name, description, hint) in [
                ("implement", "Takes one approved spec to done", "<spec>"),
                ("lesson", "Turns a mistake into a better harness", ""),
                ("spec", "Writes a spec with checkable criteria", "<feature>"),
            ] {
                let folder = root.join(".agents/skills").join(name);
                let text = format!(
                    "---\ndescription: {description}\nargument-hint: \"{hint}\"\n---\n$ARGUMENTS\n"
                );
                if std::fs::create_dir_all(&folder).is_err()
                    || std::fs::write(folder.join("SKILL.md"), text).is_err()
                {
                    return;
                }
            }
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| {
                    view.set_agent(glint_agent::Agent::Codex, window, cx);
                    view.insert_into_prompt("/", window, cx);
                });
            }
        }),
        step(|_, _, _| std::thread::sleep(std::time::Duration::from_millis(400))),
    ]
}

/// A chat whose message is a pasted CI log, answered by a stand-in agent; `open` opens
/// the message with Show more.
fn long_message_scene(open: bool) -> Vec<Step> {
    use glint_agent::fake::{self, Step as Say};
    let mut steps = vec![step(|ws, window, cx| {
        let Some(root) = ws.root(cx) else { return };
        let script = fake::write(
            &root.join(".glint/fake-agent-long-message"),
            &[
                Say::Read,
                fake::initialized(),
                fake::session_started("shot-long-message"),
                Say::Read,
                Say::Say(r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"`caret::tests::reduced_motion_jumps` expects the caret at its target on the first frame, but `paint_carets` still eases it for 70ms when a glide starts mid-animation. I'll look at `Caret::progress` first."}]}}"#.into()),
                Say::Say(r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":3100,"total_cost_usd":0.02}"#.into()),
            ],
        );
        let Ok(script) = script else { return };
        let mut log = vec![
            "CI fails on main since this morning, only on the macOS runner. The log:".to_string(),
            String::new(),
            "Run cargo test --workspace --locked".to_string(),
        ];
        for krate in [
            "glint-text",
            "glint-syntax",
            "glint-project",
            "glint-settings",
            "glint-theme",
            "glint-editor",
        ] {
            log.push(format!(
                "   Compiling {krate} v0.7.0 (/Users/runner/work/glint/glint/crates/{krate})"
            ));
        }
        log.push("    Finished `test` profile [optimized + debuginfo] target(s) in 3m 12s".into());
        log.push(
            "     Running unittests src/lib.rs (target/debug/deps/glint_editor-4f2a9c1d)".into(),
        );
        log.push(String::new());
        log.push("running 214 tests".into());
        for test in [
            "buffer::tests::insert_at_end",
            "buffer::tests::undo_groups_typing",
            "caret::tests::glide_reaches_target",
            "caret::tests::reduced_motion_jumps",
            "caret::tests::blink_pauses_while_typing",
            "element::tests::gutter_width_fits_line_numbers",
            "element::tests::soft_wrap_keeps_indent",
            "folding::tests::fold_all_keeps_caret_visible",
            "selection::tests::expand_to_word",
            "selection::tests::column_select_across_tabs",
        ] {
            let result = if test.ends_with("reduced_motion_jumps") {
                "FAILED"
            } else {
                "ok"
            };
            log.push(format!("test {test} ... {result}"));
        }
        log.extend(
            [
                "",
                "failures:",
                "",
                "---- caret::tests::reduced_motion_jumps stdout ----",
                "thread 'caret::tests::reduced_motion_jumps' panicked at crates/glint-editor/src/caret.rs:212:9:",
                "assertion `left == right` failed: the caret is at its target on the first frame",
                "  left: Point { x: 412.5, y: 96.0 }",
                " right: Point { x: 440.0, y: 96.0 }",
                "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace",
                "",
                "failures:",
                "    caret::tests::reduced_motion_jumps",
                "",
                "test result: FAILED. 213 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 4.81s",
                "",
                "error: test failed, to rerun pass `-p glint-editor --lib`",
                "Error: Process completed with exit code 101.",
            ]
            .map(String::from),
        );
        let message = log.join("\n");
        ws.open_agent_chat(window, cx);
        for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
            let view = item.read(cx).tool().clone();
            view.update(cx, |view, cx| {
                view.set_program(&script.display().to_string(), window, cx);
                view.send(&message, cx);
            });
        }
    })];
    for _ in 0..2 {
        steps.push(step(|ws, _, cx| {
            std::thread::sleep(std::time::Duration::from_millis(350));
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| view.pump(cx));
            }
        }));
    }
    if open {
        steps.push(step(|ws, _, cx| {
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| {
                    let message = view.session().thread().entries().iter().find_map(|entry| {
                        matches!(entry.kind, glint_agent::EntryKind::User { .. })
                            .then_some(entry.id)
                    });
                    if let Some(id) = message {
                        view.set_message_open(id, true, cx);
                    }
                });
            }
        }));
    }
    // The fold is measured as the message is drawn; the frame after it has the button.
    steps.push(step(|_, _, _| {}));
    steps
}

pub(crate) fn agent_scene() -> Vec<Step> {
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
            let say = |line: String| Say::Say(line);
            let tool = |id: &str, name: &str, input: serde_json::Value| {
                Say::Say(
                    serde_json::json!({"type": "assistant", "message": {"id": "m1", "content": [
                        {"type": "tool_use", "id": id, "name": name, "input": input}]}})
                    .to_string(),
                )
            };
            let result = |id: &str, text: &str, structured: serde_json::Value| {
                Say::Say(
                    serde_json::json!({"type": "user", "message": {"role": "user", "content": [
                        {"type": "tool_result", "tool_use_id": id, "content": text}]},
                        "tool_use_result": structured})
                    .to_string(),
                )
            };
            let text = |text: &str| {
                Say::Say(
                    serde_json::json!({"type": "assistant", "message": {"id": "m1", "content": [
                        {"type": "text", "text": text}]}})
                    .to_string(),
                )
            };
            let steps = vec![
                Say::Read,
                fake::initialized(),
                fake::session_started("shot-1"),
                Say::Read,
                say(serde_json::json!({"type": "assistant", "message": {"id": "m1", "content": [
                    {"type": "thinking", "thinking": "The caret glide should respect reduced motion. Find where the animation is driven first."}]}}).to_string()),
                text("I'll look at how the caret animation is driven, then make it respect **Reduce Motion**."),
                tool("t1", "Grep", serde_json::json!({"pattern": "ease_out_cubic"})),
                result("t1", "crates/glint-editor/src/caret.rs\ncrates/glint-editor/src/element.rs", serde_json::json!({"numFiles": 2})),
                tool("t2", "Read", serde_json::json!({"file_path": file("crates/glint-editor/src/caret.rs")})),
                result("t2", "pub struct Caret { .. }", serde_json::Value::Null),
                tool("t3", "Edit", serde_json::json!({"file_path": file("crates/glint-editor/src/element.rs"), "old_string": "x", "new_string": "y"})),
                result("t3", "The file has been updated.", serde_json::json!({"structuredPatch": [{"oldStart": 26, "oldLines": 3, "newStart": 26, "newLines": 7, "lines": [
                    "         for caret in &layout.carets {",
                    "-            let glide = caret.animation.progress(); // 70ms ease-out",
                    "+            let glide = if self.style.reduce_motion {",
                    "+                1.0",
                    "+            } else {",
                    "+                caret.animation.progress() // 70ms ease-out",
                    "+            };",
                    "             let origin = caret.from.lerp(caret.to, ease_out_cubic(glide));"]}]})),
                tool("t4", "Bash", serde_json::json!({"command": "cargo test -p glint-editor caret 2>&1 | grep -E \"^test |test result\"", "description": "Run the caret tests"})),
                result("t4", "ok", serde_json::json!({"stdout": "running 6 tests\ntest caret::tests::glide_reaches_target ... ok\ntest caret::tests::reduced_motion_jumps ... ok\n\ntest result: ok. 6 passed; 0 failed", "stderr": ""})),
                tool("t5", "TodoWrite", serde_json::json!({"todos": [
                    {"content": "Find where the caret animation is driven", "status": "completed"},
                    {"content": "Skip the glide when Reduce Motion is on", "status": "completed"},
                    {"content": "Run the whole workspace's tests", "status": "in_progress"}]})),
                result("t5", "ok", serde_json::Value::Null),
                text("The caret now jumps straight to its target when `reduce_motion` is set:\n\n- `EditorElement::paint_carets` skips the glide\n- a new test covers it\n\nLast step: the full test run."),
                tool("t6", "Bash", serde_json::json!({"command": "cargo test --workspace", "description": "Run the whole workspace's tests"})),
                say(serde_json::json!({"type": "control_request", "request_id": "perm-1", "request": {
                    "subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": "t6",
                    "input": {"command": "cargo test --workspace"},
                    "permission_suggestions": [{"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "cargo test:*"}], "behavior": "allow", "destination": "localSettings"}]}}).to_string()),
            ];
            let Ok(script) = fake::write(&root.join(".glint/fake-agent"), &steps) else {
                return;
            };
            ws.open_agent_chat(window, cx);
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| {
                    view.set_program(&script.display().to_string(), window, cx);
                    view.send("Make the caret animation respect Reduce Motion.", cx);
                });
            }
        }),
        wait(),
        wait(),
        wait(),
    ]
}

/// Gives the window to the first chat: it moves to the middle, and that island is maximized.
fn alone() -> [Step; 2] {
    [
        step(|ws, window, cx| {
            let chats = ws.items_of::<glint_tabs::items::tools::AgentItem>(cx);
            let Some(chat) = chats.first().map(|chat| chat.entity_id()) else {
                println!("alone: no chat is open");
                return;
            };
            let in_front = ws.all_panes().into_iter().find_map(|(_, pane)| {
                let pane = pane.read(cx);
                let front = pane.active_item()?.item_id();
                (front == chat).then(|| pane.id())
            });
            let Some(from) = in_front else {
                println!("alone: the chat is behind another tab");
                return;
            };
            let middle = IslandRef::Editor(ws.active_pane().read(cx).id());
            ws.move_item(chat, from, middle, DropTarget::Center, window, cx);
            ws.toggle_maximize(window, cx);
        }),
        step(|_, _, _| {}),
    ]
}

/// A chat with a question of two lines and an answer in paragraphs, a list and code.
fn long_reply_scene() -> Vec<Step> {
    use glint_agent::fake::{self, Step as Say};
    let question = "The caret still glides for a moment when Reduce Motion is on, but only if I \
                    click somewhere else while it is moving. Can you find out why, and tell me \
                    what you would change before you touch anything?";
    let reply = "The setting is read once, when a glide starts. `Caret::move_to` asks \
                 `reduce_motion` and picks the length of the animation, 0 or 70 ms. A click while \
                 the caret is moving does not start a new glide: it only changes the target of the \
                 one that runs, so the length it was given stays, and so does the motion.\n\n\
                 There are two ways to fix it:\n\n\
                 - **Ask at every frame.** `progress()` returns 1 while Reduce Motion is on. It is \
                 one line, and it also covers a person who turns the setting on in the middle of a \
                 glide.\n\
                 - **Start a new glide at every click.** It is closer to what the code says it \
                 does, but the caret then slows down and speeds up again when you click twice in a \
                 row.\n\n\
                 I would take the first one:\n\n\
                 ```rust\n\
                 pub fn progress(&self, now: Instant) -> f32 {\n\
                 \x20   if self.reduce_motion {\n\
                 \x20       return 1.0;\n\
                 \x20   }\n\
                 \x20   ease_out_cubic((now - self.started).as_secs_f32() / GLIDE.as_secs_f32())\n\
                 }\n\
                 ```\n\n\
                 Nothing else reads the length of the animation, so no other test should change. \
                 Shall I go on?";
    let mut steps = vec![step(move |ws, window, cx| {
        let Some(root) = ws.root(cx) else { return };
        let says = serde_json::json!({"type": "assistant", "message": {"id": "m1",
            "content": [{"type": "text", "text": reply}]}});
        let end = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":14200,"total_cost_usd":0.03}"#;
        let script = fake::write(
            &root.join(".glint/fake-agent-long-reply"),
            &[
                Say::Read,
                fake::initialized(),
                fake::session_started("shot-long-reply"),
                Say::Read,
                Say::Say(says.to_string()),
                Say::Say(end.into()),
            ],
        );
        let Ok(script) = script else { return };
        ws.open_agent_chat(window, cx);
        for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
            let view = item.read(cx).tool().clone();
            view.update(cx, |view, cx| {
                view.set_program(&script.display().to_string(), window, cx);
                view.send(question, cx);
            });
        }
    })];
    for _ in 0..2 {
        steps.push(step(|ws, _, cx| {
            std::thread::sleep(Duration::from_millis(350));
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| view.pump(cx));
            }
        }));
    }
    steps
}

/// A chat whose reply names pictures in the ways agents write them.
fn reply_pictures_scene() -> Vec<Step> {
    use glint_agent::fake::{self, Step as Say};
    let reply = "The queue tries a failed request again now, three times at most.\n\n\
        [![build passing](https://ci.example/badge.svg)](https://ci.example/runs/214) \
        ![coverage 91%](https://ci.example/coverage.svg)\n\n\
        ![The path of one request through the gateway, the queue and the worker, with the time \
        each of them takes](https://docs.example/request-path.png)\n\n\
        How long a request waited before and after is in ![the chart](out/latency.png), which \
        `scripts/latency.py` draws.\n\n\
        | Before | After |\n| --- | --- |\n\
        | ![](https://docs.example/before.png) | ![](https://docs.example/after.png) |";
    let mut steps = vec![step(move |ws, window, cx| {
        let Some(root) = ws.root(cx) else { return };
        let script = fake::write(
            &root.join(".glint/fake-agent-pictures"),
            &[
                Say::Read,
                fake::initialized(),
                fake::session_started("shot-pictures"),
                Say::Read,
                Say::Say(
                    serde_json::json!({"type": "assistant", "message": {"id": "m1", "content": [
                        {"type": "text", "text": reply}]}})
                    .to_string(),
                ),
                Say::Say(
                    r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":4200}"#
                        .into(),
                ),
            ],
        );
        let Ok(script) = script else { return };
        ws.open_agent_chat(window, cx);
        for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
            let view = item.read(cx).tool().clone();
            view.update(cx, |view, cx| {
                view.set_program(&script.display().to_string(), window, cx);
                view.send("Retry failed requests, and show me the difference.", cx);
            });
        }
    })];
    for _ in 0..3 {
        steps.push(step(|ws, _, cx| {
            std::thread::sleep(std::time::Duration::from_millis(350));
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| view.pump(cx));
            }
        }));
    }
    steps
}

/// Where the link with the long description is in the 1440-wide window of [`reply_pictures_scene`].
const LONG_PICTURE_LINK: (f32, f32) = (1060., 255.);

/// The demo chat following its agent (`glint.agent.followByDefault` on while the chat is made), and
/// with `stopped`, stopped by the person's own move.
fn follow_scene(open_files: Step, stopped: bool) -> Vec<Step> {
    let mut steps = vec![
        open_files,
        step(|_, _, cx| {
            glint_base::config::set_user_settings_text(
                r#"{ "glint.agent.followByDefault": true }"#,
                cx,
            )
        }),
    ];
    steps.extend(agent_scene());
    // The steps' burst ends: the last file opens.
    steps.push(step(|ws, _, cx| {
        std::thread::sleep(std::time::Duration::from_millis(350));
        for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
            let view = item.read(cx).tool().clone();
            view.update(cx, |view, cx| view.pump(cx));
        }
    }));
    if stopped {
        steps.push(step(|ws, window, cx| ws.stop_following(window, cx)));
    }
    // No setting is left for the scenes after this one.
    steps.push(step(|_, _, cx| {
        glint_base::config::set_user_settings_text("{}", cx)
    }));
    steps
}

/// What a terminal chat scene shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TerminalShot {
    /// A blank chat with its Terminal list open.
    Menu,
    /// Claude Code's own screen as a chat, printing.
    Working,
    /// Chats on the left, a terminal chat behind another that rang its bell.
    Waiting,
}

/// What Claude Code's own screen shows in the terminal chat scenes.
const CLAUDE_TUI: &str = "\x1b]0;Fix the login form\x07\
\x1b[38;5;209m╭──────────────────────────────────────────────╮\x1b[0m\r\n\
\x1b[38;5;209m│\x1b[0m \x1b[1m✻ Welcome to Claude Code!\x1b[0m                    \x1b[38;5;209m│\x1b[0m\r\n\
\x1b[38;5;209m╰──────────────────────────────────────────────╯\x1b[0m\r\n\r\n\
\x1b[90m>\x1b[0m Fix the login form: the error shows under the wrong field\r\n\r\n\
\x1b[38;5;209m⏺\x1b[0m I'll look at the form's validation first.\r\n\r\n\
\x1b[38;5;209m⏺\x1b[0m \x1b[1mRead\x1b[0m(src/login/form.tsx)\r\n\
  \x1b[90m⎿  Read 84 lines\x1b[0m\r\n\r\n\
\x1b[38;5;209m✻ Thinking… \x1b[90m(12s · esc to interrupt)\x1b[0m\r\n";

/// A blank chat, then what `shot` shows of terminal chats. The terminals are stand-ins fed
/// with a screen, and the Terminal list is the same on any machine.
fn terminal_scene(open_files: Step, shot: TerminalShot) -> Vec<Step> {
    use glint_agent_ui::agent::terminal_chat::{self, Offer};
    let mut steps = vec![open_files];
    steps.push(step(move |ws, window, cx| {
        let bin = std::path::PathBuf::from("/usr/local/bin");
        terminal_chat::stand_in_offers(Some(vec![
            Offer {
                name: "claude".into(),
                program: Some(bin.join("claude")),
                args: Vec::new(),
                agent: Some(glint_agent::Agent::Claude),
            },
            Offer {
                name: "codex".into(),
                program: Some(bin.join("codex")),
                args: Vec::new(),
                agent: Some(glint_agent::Agent::Codex),
            },
            Offer {
                name: "opencode".into(),
                program: Some(bin.join("opencode")),
                args: Vec::new(),
                agent: None,
            },
            Offer::shell(),
        ]));
        terminal_chat::stand_in_terminals(Some(Arc::new(|_: &terminal_chat::Launch| {
            let mut terminal =
                glint_terminal::Terminal::display_only(glint_terminal::GridSize::new(96, 30), 500);
            terminal.feed(CLAUDE_TUI.as_bytes());
            Ok(terminal)
        })));
        let chat = ws.new_chat_in_front(window, cx);
        chat.update(cx, |chat, cx| chat.set_terminal_list_open(true, cx));
    }));
    if shot == TerminalShot::Menu {
        return steps;
    }
    steps.push(step(|ws, window, cx| {
        let Some(chat) = ws.front_chat(cx) else {
            return;
        };
        let claude = chat
            .update(cx, |chat, cx| chat.terminal_offers(cx))
            .and_then(|offers| offers.into_iter().find(|offer| offer.name == "claude"));
        if let Some(claude) = claude {
            chat.update(cx, |chat, cx| chat.start_terminal(&claude, window, cx));
        }
        // It printed just now: working.
        if let Some(view) = chat.read(cx).terminal_view() {
            view.update(cx, |view, cx| view.feed(b"", cx));
            view.update(cx, |view, cx| view.feed(b"\x1b[0m", cx));
        }
    }));
    if shot == TerminalShot::Waiting {
        steps.push(step(|ws, window, cx| {
            let Some(terminal) = ws.front_chat(cx) else {
                return;
            };
            // Another chat in front, then the terminal chat rings out of sight.
            ws.new_chat_in_front(window, cx);
            ws.show_chats(window, cx);
            if let Some(view) = terminal.read(cx).terminal_view() {
                view.update(cx, |view, cx| view.feed(b"\x07", cx));
            }
        }));
    }
    steps.push(step(|_, _, _| {
        std::thread::sleep(std::time::Duration::from_millis(100))
    }));
    steps
}

/// A stand-in Claude Code that starts the session `id` and then, for the first message,
/// does `turn`.
pub(crate) fn shot_script(
    dir: &Path,
    id: &str,
    turn: Vec<glint_agent::fake::Step>,
) -> Option<PathBuf> {
    use glint_agent::fake::{self, Step as Say};
    let mut steps = vec![
        Say::Read,
        fake::initialized(),
        fake::session_started(id),
        Say::Read,
    ];
    steps.extend(turn);
    steps.push(Say::Read);
    fake::write(dir, &steps).ok()
}

/// The transcript `<dir>/<id>.jsonl` of a chat that says `said` (the person's messages and the
/// agent's replies, in turn), last touched `age` ago.
pub(crate) fn shot_transcript(dir: &Path, id: &str, said: &[&str], age: Duration) {
    let lines: String = said
        .iter()
        .enumerate()
        .map(|(n, text)| {
            let line = if n % 2 == 0 {
                serde_json::json!({"type": "user", "sessionId": id, "uuid": format!("{id}-{n}"),
                    "message": {"role": "user", "content": text}})
            } else {
                serde_json::json!({"type": "assistant", "sessionId": id,
                    "uuid": format!("{id}-{n}"),
                    "message": {"id": format!("{id}-m{n}"), "role": "assistant",
                        "content": [{"type": "text", "text": text}]}})
            };
            format!("{line}\n")
        })
        .collect();
    let path = dir.join(format!("{id}.jsonl"));
    if std::fs::write(&path, lines).is_ok()
        && let Ok(file) = std::fs::File::options().write(true).open(&path)
    {
        file.set_modified(std::time::SystemTime::now() - age).ok();
    }
}

/// A chat whose agent asks two questions, one at a time.
pub(super) fn question_steps() -> Vec<Step> {
    use glint_agent::fake::{self, Step as Say};
    use serde_json::json;
    let mut steps = vec![step(|ws, window, cx| {
        let Some(root) = ws.root(cx) else { return };
        let option = |label: &str, about: &str| json!({"label": label, "description": about});
        let questions = json!([
            {"question": "Where should the caret stop gliding?", "header": "Caret",
                "multiSelect": false, "options": [
                    option("Only in long lines", "The glide stays everywhere else."),
                    option("Everywhere", "The caret always jumps."),
                    option("As the system says", "Reduce Motion decides.")]},
            {"question": "Add a setting for it?", "header": "Setting", "multiSelect": false,
                "options": [option("Yes", ""), option("No", "")]}
        ]);
        let said = json!({"type": "assistant", "message": {"id": "m1", "content": [
            {"type": "text", "text": "The caret can jump in two places."}]}});
        let asks = json!({"type": "control_request", "request_id": "ask-1", "request": {
            "subtype": "can_use_tool", "tool_name": "AskUserQuestion", "tool_use_id": "q1",
            "input": {"questions": questions}}});
        let script = [
            Say::Read,
            fake::initialized(),
            fake::session_started("shot-question"),
            Say::Read,
            Say::Say(said.to_string()),
            Say::Say(asks.to_string()),
            Say::Read,
        ];
        let Ok(script) = fake::write(&root.join(".glint/fake-agent-question"), &script) else {
            return;
        };
        ws.open_agent_chat(window, cx);
        for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
            let view = item.read(cx).tool().clone();
            view.update(cx, |view, cx| {
                view.set_program(&script.display().to_string(), window, cx);
                view.send("Make the caret respect Reduce Motion.", cx);
            });
        }
    })];
    for _ in 0..4 {
        steps.push(step(|ws, _, cx| {
            std::thread::sleep(std::time::Duration::from_millis(350));
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| view.pump(cx));
            }
        }));
    }
    steps
}
