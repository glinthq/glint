//! What is done with a chat: searching it, Find Issues, rewinding, forking and the queue.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use glint_base::item::OpenMode;
use glint_base::tools::{Dock, ToolId};
use glint_tabs::items::tools::DiffItem;
use glint_theme::Platform;
use gpui_kit::test::TestWindowExt as _;

use super::chat::{agent_scene, shot_script};
use crate::demo::{Demo, element_worktree};
use crate::scene::{Scene, Step, StepFn, click_on, on, scene, shot_chats, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "agent-find",
    "agent-find-none",
    "agent-message-actions",
    "agent-message-edit",
    "agent-rewind-card",
    "agent-fork",
    "agent-continue-menu",
    "agent-continue-card",
    "agent-continued-line",
    "agent-queue",
    "agent-steered",
    "agent-reply-denies",
    "agent-findings",
    "diff-findings",
    "changes-finding-issues",
];

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let open_files = &demo.open_files;
    let mut scenes = Vec::new();
    scenes.extend(chat_search_scenes(open_files));
    scenes.extend(find_issues_scenes(open_files));
    scenes.extend(rewind_scenes(open_files));
    scenes.extend(queue_scenes(open_files));
    scenes
}

/// The scenes of searching chats: a chat's find bar with its matches painted, the current one
/// stronger (`agent-find`; `narrow-agent-find` is its narrow copy); with no results; on Windows,
/// with its keys in a tooltip; in the Agents window; the Agents window's list with chats found by
/// what they say.
fn chat_search_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    let files = || {
        let f = open_files.clone();
        step(move |ws, window, cx| f(ws, window, cx))
    };
    // The chat of `agent-chat`, its bar open on `query`, the first match current.
    let found = |query: &'static str| {
        let mut steps = vec![files()];
        steps.extend(agent_scene());
        steps.push(step(move |ws, window, cx| {
            for view in shot_chats(ws, cx) {
                view.update(cx, |view, cx| view.open_find_at_first(query, window, cx));
            }
        }));
        steps
    };
    // Enter in the bar: the next match current (the action reaches the bar once the step has
    // let go of the window).
    let next = || {
        step(|_, window, cx| {
            window.dispatch_action(Box::new(glint_agent_ui::agent::FindNextInChat), cx)
        })
    };
    // The pointer on the bar's button `id`, until its tooltip shows.
    let hover = |id: &'static str| {
        step(move |_, window, cx| {
            use gpui_kit::{Modifiers, MouseMoveEvent, PlatformInput};
            let Some(button) = window.try_find(id) else {
                println!("hover: nothing observed is drawn with the id {id:?}");
                return;
            };
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: button.bounds().center(),
                    pressed_button: None,
                    modifiers: Modifiers::default(),
                }),
                cx,
            );
        })
    };
    vec![
        // "caret": four matches (the person's message, the first reply, two in the second);
        // the second current.
        scene("agent-find", {
            let mut steps = found("caret");
            steps.push(next());
            steps
        }),
        scene("agent-find-none", found("blink rate")),
        // ↑'s tooltip with Windows' keys: "Previous Match (Shift+Enter)".
        on(
            Platform::Windows,
            scene("win-agent-find", {
                let mut steps = found("caret");
                steps.extend([
                    hover("agent-find-previous"),
                    step(|_, _, _| std::thread::sleep(Duration::from_millis(600))),
                    step(|_, _, _| {}),
                    step(|_, _, _| {}),
                ]);
                steps
            }),
        ),
    ]
}

/// A finding of the demo project as a reply's block writes it, and as it sits in the
/// changes: on `file`'s `line` (1-based), whose text is `quoted`.
fn shot_finding(
    index: usize,
    file: &str,
    line: u32,
    severity: glint_git_ui::diff::findings::Severity,
    title: &str,
    detail: &str,
    quoted: &str,
) -> glint_git_ui::diff::findings::Placed {
    glint_git_ui::diff::findings::Placed {
        written: glint_git_ui::diff::findings::Written {
            index,
            file: PathBuf::from(file),
            line,
            severity,
            title: title.into(),
            detail: detail.into(),
        },
        quoted: Some(quoted.into()),
    }
}

/// The demo project's findings on element.rs's changed lines: the new field (line 9) and the
/// row count (line 21).
fn shot_element_findings() -> Vec<glint_git_ui::diff::findings::Placed> {
    use glint_git_ui::diff::findings::Severity;
    let lines: Vec<String> = element_worktree().lines().map(str::to_string).collect();
    let line = |n: usize| lines.get(n - 1).cloned().unwrap_or_default();
    vec![
        shot_finding(
            0,
            "crates/glint-editor/src/element.rs",
            9,
            Severity::Risk,
            "The glide field is never read",
            "paint_carets still asks caret.animation for its progress, so the field does \
             nothing yet.",
            &line(9),
        ),
        shot_finding(
            1,
            "crates/glint-editor/src/element.rs",
            21,
            Severity::Bug,
            "One more row than the view can show",
            "`+ 1` already covered the partly shown last row; `+ 2` lays out one that is never \
             drawn.",
            &line(21),
        ),
    ]
}

/// The scenes of Find Issues: a chat's Issues card in place of its reply's findings block
/// (`agent-findings`); the findings under their lines in the Git tool's diff, after a comment, the
/// first one current as ⌥F8 leaves it (`diff-findings`); and a Changes tab while its chat finds
/// issues, the findings of an earlier request still in it (`changes-finding-issues`). Each on a
/// fresh copy of the project: a folder's findings stay with it.
fn find_issues_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    use glint_agent::fake::{self, Step as Say};
    let files = || {
        let f = open_files.clone();
        step(move |ws, window, cx| f(ws, window, cx))
    };
    let pump = || {
        step(|ws, _, cx| {
            std::thread::sleep(Duration::from_millis(350));
            for view in shot_chats(ws, cx) {
                view.update(cx, |view, cx| view.pump(cx));
            }
        })
    };
    // A chat of the window's, talking to a stand-in Claude Code that reads the request and
    // then does `turn`.
    let chat_with = |name: &'static str, turn: fn() -> Vec<Say>| {
        step(move |ws, window, cx| {
            let Some(root) = ws.root(cx) else { return };
            glint_app::app::track_workspace(&cx.entity(), window, cx);
            let mut steps = vec![
                Say::Read,
                fake::initialized(),
                fake::session_started(name),
                Say::Read,
            ];
            steps.extend(turn());
            steps.push(Say::Read);
            // Beside the project, not in it: the scenes show its changes, and the stand-in's
            // files would be counted among them.
            let Ok(script) = fake::write(&root.with_file_name(name), &steps) else {
                return;
            };
            ws.open_agent_chat(window, cx);
            for view in shot_chats(ws, cx) {
                view.update(cx, |view, cx| {
                    view.set_program(&script.display().to_string(), window, cx);
                    view.find_issues(cx);
                });
            }
        })
    };
    // The reply: what the agent read, then three findings in two files and a line that is
    // not one.
    let reply = || {
        let block = [
            r#"{"file": "crates/glint-editor/src/element.rs", "line": 9, "severity": "risk", "title": "The glide field is never read", "detail": "paint_carets still asks caret.animation for its progress."}"#,
            r#"{"file": "crates/glint-editor/src/element.rs", "line": 21, "severity": "bug", "title": "One more row than the view can show", "detail": "`+ 1` already covered the partly shown last row."}"#,
            r#"{"file": "Cargo.toml", "line": 11, "severity": "nit", "title": "Line tables only, for every crate", "detail": "Say why in a comment: backtraces lose their variables."}"#,
            r#"{"file": "crates/glint-editor/src/element.rs", "line": "nine"}"#,
        ];
        let text = format!(
            "I read `git diff HEAD`: `element.rs` and `Cargo.toml` changed. Three things stand \
             out.\n\n```glint-findings\n{}\n```",
            block.join("\n")
        );
        vec![
            Say::Say(
                serde_json::json!({"type": "assistant", "message": {"id": "m1", "content": [
                    {"type": "text", "text": text}]}})
                .to_string(),
            ),
            Say::Say(
                r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":9000,"total_cost_usd":0.04}"#
                    .into(),
            ),
        ]
    };
    let mut scenes = Vec::new();

    // The Issues card, one finding already sent.
    scenes.push(Scene {
        fresh: true,
        height: 1000.,
        ..scene(
            "agent-findings",
            vec![
                files(),
                chat_with("shot-findings", reply),
                pump(),
                pump(),
                pump(),
                step(|ws, _, cx| {
                    let Some(root) = ws.root(cx) else { return };
                    let store = glint_git_ui::diff::findings::findings_of(&root, cx);
                    let sent: Vec<u64> = store
                        .read(cx)
                        .open()
                        .into_iter()
                        .filter(|finding| finding.path.ends_with("Cargo.toml"))
                        .map(|finding| finding.id)
                        .collect();
                    store.update(cx, |store, cx| {
                        store.mark(&sent, glint_git_ui::diff::findings::State::Sent, cx)
                    });
                }),
                pump(),
            ],
        )
    });

    // The Git tool's diff of element.rs: a comment, then a finding, under line 9; another
    // finding under line 21; the first current.
    scenes.push(Scene {
        fresh: true,
        ..scene(
            "diff-findings",
            vec![
                files(),
                step(|ws, window, cx| {
                    use glint_git_ui::diff::comments::{Side, comments_of};
                    let Some(root) = ws.root(cx) else { return };
                    glint_app::app::track_workspace(&cx.entity(), window, cx);
                    ws.open_agent_chat(window, cx);
                    ws.toggle_dock(Dock::Right, window, cx);
                    let element = Path::new("crates/glint-editor/src/element.rs");
                    let quoted: Vec<String> = element_worktree()
                        .lines()
                        .nth(8)
                        .map(str::to_string)
                        .into_iter()
                        .collect();
                    comments_of(&root, cx).update(cx, |store, cx| {
                        store.clear(cx);
                        store.add(
                            element,
                            Side::New,
                            8,
                            8,
                            quoted,
                            "Is Glide needed here? The caret keeps its own animation.",
                            cx,
                        );
                    });
                    glint_git_ui::diff::findings::findings_of(&root, cx).update(cx, |store, cx| {
                        store.replace(
                            "shot-findings",
                            "claude",
                            Some(1),
                            shot_element_findings(),
                            0,
                            cx,
                        );
                    });
                }),
                step(|ws, window, cx| ws.focus_tool(ToolId::Git, window, cx)),
                step(|ws, window, cx| {
                    let Some(root) = ws.root(cx) else { return };
                    ws.open_diff(
                        &root.join("crates/glint-editor/src/element.rs"),
                        false,
                        OpenMode::Permanent,
                        window,
                        cx,
                    );
                    for diff in ws.items_of::<DiffItem>(cx) {
                        diff.update(cx, |d, cx| d.set_side_by_side(false, cx));
                    }
                }),
                step(|_, _, _| std::thread::sleep(Duration::from_millis(300))),
                // ⌥F8: the first finding current.
                step(|ws, _, cx| {
                    for diff in ws.items_of::<DiffItem>(cx) {
                        let view = diff.read(cx).view().clone();
                        view.update(cx, |view, cx| {
                            view.go_to_finding(true, cx);
                        });
                    }
                }),
            ],
        )
    });

    // A Changes tab while its chat finds issues: the button dimmed, "Finding issues…"; the
    // findings of an earlier request still counted and under their lines.
    scenes.push(Scene {
        fresh: true,
        height: 1150.,
        ..scene(
            "changes-finding-issues",
            vec![
                files(),
                step(|ws, _, cx| {
                    let Some(root) = ws.root(cx) else { return };
                    glint_git_ui::diff::findings::findings_of(&root, cx).update(cx, |store, cx| {
                        store.replace(
                            "shot-earlier",
                            "claude",
                            Some(1),
                            shot_element_findings(),
                            0,
                            cx,
                        );
                    });
                }),
                // The turn waits at a gate no one opens: the request is still out.
                chat_with("shot-finding", || vec![Say::Wait("never".into())]),
                pump(),
                step(|ws, window, cx| ws.new_tool(ToolId::Changes, Some(Dock::Right), window, cx)),
                step(|_, _, _| std::thread::sleep(Duration::from_millis(600))),
                // element.rs picked in the list.
                step(|ws, _, cx| {
                    for item in ws.items_of::<glint_tabs::items::tools::ChangesItem>(cx) {
                        let tool = item.read(cx).tool().clone();
                        let at = tool.read(cx).comparison().and_then(|comparison| {
                            comparison
                                .files
                                .iter()
                                .position(|file| file.path.ends_with("element.rs"))
                        });
                        if let Some(at) = at {
                            tool.update(cx, |tool, cx| tool.select(at, cx));
                        }
                    }
                }),
                step(|_, _, _| std::thread::sleep(Duration::from_millis(300))),
            ],
        )
    });
    scenes
}

/// The person's messages of `view`, in order.
fn shot_messages(view: &glint_agent_ui::agent::AgentView) -> Vec<glint_agent::EntryId> {
    view.session()
        .thread()
        .entries()
        .iter()
        .filter(|entry| matches!(entry.kind, glint_agent::EntryKind::User { .. }))
        .map(|entry| entry.id)
        .collect()
}

/// The scenes of rewinding, editing and forking: a message's actions under the pointer, on Rewind
/// with its tooltip (`agent-message-actions`); the message edited in place (`agent-message-edit`);
/// the card that asks what to restore (`agent-rewind-card`); a fork, in its tab beside the chat,
/// its first line naming the chat (`agent-fork`). The chat talks to a stand-in Claude Code: two
/// turns, both ended; going back to the first message asks it what putting the files back would
/// change, and it names three files.
fn rewind_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    use glint_agent::fake::{self, Step as Say};
    let files = || {
        let f = open_files.clone();
        step(move |ws, window, cx| f(ws, window, cx))
    };
    let pump = || {
        step(|ws, _, cx| {
            std::thread::sleep(Duration::from_millis(350));
            for view in shot_chats(ws, cx) {
                view.update(cx, |view, cx| view.pump(cx));
            }
        })
    };
    // The chat and its first message; the stand-in answers both turns, then what going back
    // to the first message would put back.
    let chat = || {
        step(|ws, window, cx| {
            let Some(root) = ws.root(cx) else { return };
            glint_app::app::track_workspace(&cx.entity(), window, cx);
            let file = |rel: &str| root.join(rel).display().to_string();
            let text = |text: &str| {
                Say::Say(
                    serde_json::json!({"type": "assistant", "message": {"id": "m1", "content": [
                        {"type": "text", "text": text}]}})
                    .to_string(),
                )
            };
            let edit = |id: &str, rel: &str| {
                Say::Say(
                    serde_json::json!({"type": "assistant", "message": {"id": "m1", "content": [
                        {"type": "tool_use", "id": id, "name": "Edit",
                         "input": {"file_path": file(rel), "old_string": "x", "new_string": "y"}}]}})
                    .to_string(),
                )
            };
            let edited = |id: &str| {
                Say::Say(
                    serde_json::json!({"type": "user", "message": {"role": "user", "content": [
                        {"type": "tool_result", "tool_use_id": id,
                         "content": "The file has been updated."}]}})
                    .to_string(),
                )
            };
            let end = |ms: u64, cost: f64| {
                Say::Say(
                    serde_json::json!({"type": "result", "subtype": "success", "is_error": false,
                        "duration_ms": ms, "total_cost_usd": cost})
                    .to_string(),
                )
            };
            let steps = vec![
                Say::Read,
                fake::initialized(),
                fake::session_started("shot-rewind"),
                Say::Read,
                text(
                    "I'll make the caret jump straight to its target when **Reduce Motion** is on.",
                ),
                edit("t1", "crates/glint-editor/src/element.rs"),
                edited("t1"),
                edit("t2", "crates/glint-editor/src/caret.rs"),
                edited("t2"),
                text("Done: `paint_carets` skips the glide when `reduce_motion` is set."),
                end(64_000, 0.07),
                Say::Read,
                text("The minimap draws its carets the same way: it skips the glide too now."),
                edit("t3", "crates/glint-editor/src/minimap.rs"),
                edited("t3"),
                end(21_000, 0.10),
                // Going back to the first message: what putting the files back would change.
                Say::ReadFor("rewind_files".into()),
                Say::Say(
                    serde_json::json!({"type": "control_response", "response": {
                        "subtype": "success", "request_id": "{request_id}", "response": {
                            "canRewind": true,
                            "filesChanged": [
                                file("crates/glint-editor/src/element.rs"),
                                file("crates/glint-editor/src/caret.rs"),
                                file("crates/glint-editor/src/minimap.rs")],
                            "insertions": 14, "deletions": 3, "dryRun": true}}})
                    .to_string(),
                ),
                Say::Read,
            ];
            // Beside the project, not in it: its files are not the project's.
            let Ok(script) = fake::write(&root.with_file_name("shot-rewind"), &steps) else {
                return;
            };
            ws.open_agent_chat(window, cx);
            for view in shot_chats(ws, cx) {
                view.update(cx, |view, cx| {
                    view.set_program(&script.display().to_string(), window, cx);
                    view.send("Make the caret animation respect Reduce Motion.", cx);
                });
            }
        })
    };
    // The second message, once the first turn ended.
    let second = || {
        step(|ws, _, cx| {
            for view in shot_chats(ws, cx) {
                view.update(cx, |view, cx| {
                    view.send("Do the same for the minimap's carets.", cx)
                });
            }
        })
    };
    // Both turns, ended.
    let talked = || {
        let mut steps = vec![files(), chat(), pump(), pump(), pump(), second()];
        steps.extend([pump(), pump(), pump()]);
        steps
    };
    // The pointer on the first message's button `name` (`agent-message-rewind`).
    let hover = |name: &'static str| {
        step(move |ws, window, cx| {
            use gpui_kit::{ElementId, Modifiers, MouseMoveEvent, PlatformInput};
            let Some(first) = shot_chats(ws, cx)
                .first()
                .and_then(|view| shot_messages(view.read(cx)).first().copied())
            else {
                return;
            };
            let Some(button) = window.try_find(ElementId::NamedInteger(name.into(), first.0))
            else {
                println!("hover: nothing observed is drawn with the id {name:?}");
                return;
            };
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: button.bounds().center(),
                    pressed_button: None,
                    modifiers: Modifiers::default(),
                }),
                cx,
            );
        })
    };
    vec![
        scene("agent-message-actions", {
            let mut steps = talked();
            steps.extend([
                hover("agent-message-rewind"),
                step(|_, _, _| std::thread::sleep(Duration::from_millis(600))),
                step(|_, _, _| {}),
                step(|_, _, _| {}),
            ]);
            steps
        }),
        scene("agent-message-edit", {
            let mut steps = talked();
            steps.push(step(|ws, window, cx| {
                for view in shot_chats(ws, cx) {
                    let Some(first) = shot_messages(view.read(cx)).first().copied() else {
                        continue;
                    };
                    view.update(cx, |view, cx| view.edit_message(first, window, cx));
                }
            }));
            steps
        }),
        scene("agent-rewind-card", {
            let mut steps = talked();
            steps.push(step(|ws, _, cx| {
                for view in shot_chats(ws, cx) {
                    let Some(first) = shot_messages(view.read(cx)).first().copied() else {
                        continue;
                    };
                    view.update(cx, |view, cx| view.rewind_to(first, cx));
                }
            }));
            steps.extend([pump(), pump(), pump()]);
            steps
        }),
        scene("agent-fork", {
            let mut steps = talked();
            steps.push(step(|ws, _, cx| {
                for view in shot_chats(ws, cx) {
                    let end = view
                        .read(cx)
                        .session()
                        .thread()
                        .entries()
                        .iter()
                        .rev()
                        .find(|entry| matches!(entry.kind, glint_agent::EntryKind::TurnEnd(_)))
                        .map(|entry| entry.id);
                    if let Some(end) = end {
                        view.update(cx, |view, cx| view.fork_from(end, cx));
                    }
                }
            }));
            steps.extend([pump(), pump(), pump()]);
            steps
        }),
        // The agent menu with Continue in… open (`agent-continue-menu`), the new chat's card
        // (`agent-continue-card`) and the old chat's last line (`agent-continued-line`). A stand-in
        // stands for Codex, so that it counts as installed.
        scene("agent-continue-menu", {
            let mut steps = talked();
            steps.extend([codex_found(), pump(), click_on("agent-agent")]);
            steps.push(step(|_, window, cx| {
                use gpui_kit::test::TestQueryExt as _;
                use gpui_kit::{Modifiers, MouseMoveEvent, PlatformInput};
                // The Russian copy's row is in Russian.
                let Some(row) = window
                    .try_find_by_label("Continue in…")
                    .or_else(|| window.try_find_by_label("Продолжить в…"))
                else {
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
            steps.push(step(|_, _, _| {
                std::thread::sleep(Duration::from_millis(300))
            }));
            steps
        }),
        scene("agent-continue-card", {
            let mut steps = talked();
            steps.extend([codex_found(), pump(), continue_in_codex(), pump()]);
            steps
        }),
        scene("agent-continued-line", {
            let mut steps = talked();
            steps.extend([codex_found(), pump(), continue_in_codex(), pump()]);
            // Back to the old chat, by the new one's card.
            steps.push(step(|ws, _, cx| {
                for view in shot_chats(ws, cx) {
                    if view.read(cx).continued_from().is_some() {
                        view.update(cx, |view, cx| view.open_continued_from(cx));
                    }
                }
            }));
            steps.push(pump());
            steps
        }),
    ]
}

/// Codex's CLI found, as a stand-in script that is there (for the scenes of continuing in another
/// agent).
fn codex_found() -> Step {
    step(|ws, window, cx| {
        let Some(root) = ws.root(cx) else { return };
        let Ok(script) = glint_agent::fake::write(
            &root.with_file_name("shot-codex"),
            &[glint_agent::fake::Step::Read],
        ) else {
            return;
        };
        let program = script.display().to_string();
        // The chat that goes on in Codex is a new one, which reads the program from the
        // settings as every new chat does.
        if let Ok(path) = serde_json::to_string(&program) {
            glint_base::config::set_user_settings_text(
                &format!("{{\"glint.agent.codexPath\": {path}}}"),
                cx,
            );
        }
        for view in shot_chats(ws, cx) {
            view.update(cx, |view, cx| view.set_codex_program(&program, window, cx));
        }
    })
}

/// The chat in front goes on in Codex.
fn continue_in_codex() -> Step {
    step(|ws, window, cx| {
        for view in shot_chats(ws, cx) {
            view.update(cx, |view, cx| {
                view.continue_in(glint_agent::Agent::Codex, window, cx)
            });
        }
    })
}

/// Writing while the agent works: two messages queued over the field with the hint under it; a
/// message steered into the running turn; the hint over a permission card.
fn queue_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    use glint_agent::fake::Step as Say;
    let files = || {
        let f = open_files.clone();
        step(move |ws, window, cx| f(ws, window, cx))
    };
    let pump = || {
        step(|ws, _, cx| {
            std::thread::sleep(Duration::from_millis(350));
            for view in shot_chats(ws, cx) {
                view.update(cx, |view, cx| view.pump(cx));
            }
        })
    };
    // A chat whose turn is running, held by the stand-in; `ask`: it waits on a permission.
    let running = |ask: bool| {
        step(move |ws, window, cx| {
            glint_app::app::track_workspace(&cx.entity(), window, cx);
            let mut turn = vec![Say::Say(
                serde_json::json!({"type": "assistant", "message": {"id": "m0", "content": [
                    {"type": "text", "text": "I'll find where the wrap width is measured, then add a test for it."}]}})
                .to_string(),
            )];
            if ask {
                turn.extend([
                    Say::Say(
                        serde_json::json!({"type": "assistant", "message": {"id": "m1", "content": [
                            {"type": "tool_use", "id": "t1", "name": "Bash",
                             "input": {"command": "rm -rf target/wrap-fixtures"}}]}})
                        .to_string(),
                    ),
                    Say::Say(
                        serde_json::json!({"type": "control_request", "request_id": "p1", "request": {
                            "subtype": "can_use_tool", "tool_name": "Bash",
                            "input": {"command": "rm -rf target/wrap-fixtures"}, "tool_use_id": "t1"}})
                        .to_string(),
                    ),
                ]);
            }
            turn.push(Say::Wait("never".into()));
            let Some(root) = ws.root(cx) else { return };
            let Some(script) = shot_script(&root.with_file_name("shot-queue"), "shot-queue", turn)
            else {
                return;
            };
            ws.open_agent_chat(window, cx);
            for view in shot_chats(ws, cx) {
                view.update(cx, |view, cx| {
                    view.set_program(&script.display().to_string(), window, cx);
                    view.send("Add a test for word wrap at the window's edge.", cx);
                });
            }
        })
    };
    // Types `text` into the chat's field and, with `then`, sends it as Enter (`false`) or
    // ⌘Enter (`true`) would.
    let write = |text: &'static str, then: Option<bool>| {
        step(move |ws, window, cx| {
            for view in shot_chats(ws, cx) {
                view.update(cx, |view, cx| {
                    view.insert_into_prompt(text, window, cx);
                    match then {
                        Some(false) => view.submit(window, cx),
                        Some(true) => {
                            view.send_other(window, cx);
                        }
                        None => {}
                    }
                });
            }
        })
    };
    vec![
        scene("agent-queue", {
            vec![
                files(),
                running(false),
                pump(),
                pump(),
                write("Then run the whole editor suite.", Some(false)),
                write(
                    "Also check the soft wrap setting in the minimap, it may measure the same way.",
                    Some(false),
                ),
                write("Update the docs", None),
                pump(),
            ]
        }),
        scene("agent-steered", {
            vec![
                files(),
                running(false),
                pump(),
                pump(),
                write(
                    "Use the existing fixtures in tests/wrap/, not new ones.",
                    Some(true),
                ),
                pump(),
            ]
        }),
        scene("agent-reply-denies", {
            vec![
                files(),
                running(true),
                pump(),
                pump(),
                pump(),
                write("Keep the fixtures, they are checked in", None),
                pump(),
            ]
        }),
    ]
}
