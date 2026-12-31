//! Chats in worktrees of their own, and their pull requests.

use std::path::Path;

use glint_base::item::OpenMode;
use glint_base::tools::Dock;
use gpui_kit::Window;

use super::github::github_server;
use crate::demo::{Demo, git, write};
use crate::scene::{Scene, Step, chat_view, click_at, click_on, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "agent-worktree-menu",
    "agent-worktree-note",
    "agent-worktree-chat",
    "agent-worktree-merge",
    "agent-worktree-merge-message",
    "agent-worktree-other-branch",
    "agent-worktree-local-changes",
    "agent-worktree-conflict",
    "agent-worktree-merge-anyway",
    "agent-worktree-remove",
    "agent-worktree-setup-running",
    "agent-worktree-setup-failed",
    "agent-worktree-setup-untrusted",
    "agent-worktree-setup-done",
    "agent-worktree-setup-orca",
    "agent-worktree-cleanup-failed",
    "agent-runs-line",
    "agent-runs-strip",
    "agent-runs-compare",
    "agent-runs-merged",
    "agent-worktree-removed",
    "agent-worktree-changes",
    "agent-worktree-editor",
    "agent-worktree-pull-request",
    "agent-worktree-pull-request-writing",
    "agent-worktree-pr-open",
    "agent-worktree-pr-merged",
    "agent-worktree-pr-checks",
    "agent-worktree-pr-merge",
    "agent-worktree-pr-merge-methods",
    "agent-worktree-pr-auto-merge",
];

/// The scenes of this file.
pub(crate) fn scenes(_demo: &Demo) -> Vec<Scene> {
    worktree_scenes()
}

/// A Claude Code stand-in's turn that edits `rel` in the worktree at `worktree`: the
/// step the trace shows, and the file changed on disk.
pub(super) fn worktree_edit(
    worktree: &Path,
    rel: &str,
    text: &str,
) -> Vec<glint_agent::fake::Step> {
    use glint_agent::fake::Step as Say;
    let file = worktree.join(rel).display().to_string();
    vec![
        Say::Say(
            serde_json::json!({"type": "assistant", "message": {"id": "m1", "content": [
                {"type": "text", "text": "I'll keep the caret solid while you type, and blink only after a pause."}]}})
            .to_string(),
        ),
        Say::Say(
            serde_json::json!({"type": "assistant", "message": {"id": "m2", "content": [
                {"type": "tool_use", "id": "t1", "name": "Edit", "input": {"file_path": file, "old_string": "x", "new_string": "y"}}]}})
            .to_string(),
        ),
        Say::Write {
            path: rel.into(),
            text: text.into(),
        },
        Say::Say(
            serde_json::json!({"type": "user", "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "t1", "content": "The file has been updated."}]},
                "tool_use_result": {"structuredPatch": [{"oldStart": 40, "oldLines": 2, "newStart": 40, "newLines": 6, "lines": [
                    "     fn blink(&mut self, now: Instant) {",
                    "+        if now - self.last_typed < TYPING_PAUSE {",
                    "+            self.visible = true;",
                    "+            return;",
                    "+        }",
                    "         self.visible = !self.visible;"]}]}})
            .to_string(),
        ),
    ]
}

/// Which file a setup scene's project carries.
#[derive(Clone, Copy)]
enum SetupFile {
    /// Grok Build's `.cursor/worktrees.json`.
    Cursor,
    /// Orca's `orca.yaml`, with a cleanup too.
    Orca,
}

/// How a worktree scene's chat goes: its first message's turn, and whether the turn is
/// still running when the picture is taken.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Turn {
    /// The agent is still at work.
    Running,
    /// The turn ended; the work is left uncommitted.
    Done,
    /// The turn ended and the agent committed its work.
    Committed,
}

/// The scenes of chats in worktrees, each in a fresh copy of the demo project.
fn worktree_scenes() -> Vec<Scene> {
    const MESSAGE: &str = "Fix the caret blink while typing";
    const NAME: &str = "fix-the-caret-blink";
    fn fresh(name: &'static str, steps: Vec<Step>) -> Scene {
        Scene {
            fresh: true,
            ..scene(name, steps)
        }
    }
    let pump = || {
        step(|ws, _, cx| {
            std::thread::sleep(std::time::Duration::from_millis(350));
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| view.pump(cx));
            }
        })
    };
    // The project's own files open, and (`clean`) its work in progress committed, so a
    // merge has nothing of the project's in its way.
    let open = |clean: bool| {
        step(move |ws, window, cx| {
            let Some(root) = ws.root(cx) else { return };
            if clean {
                git(&root, &["add", "-A"]).ok();
                git(&root, &["commit", "-q", "-m", "Work in progress"]).ok();
            }
            for rel in [
                "crates/glint-editor/src/editor.rs",
                "crates/glint-editor/src/element.rs",
                "crates/glint-editor/src/caret.rs",
            ] {
                ws.open_path(&root.join(rel), OpenMode::Permanent, None, window, cx);
            }
        })
    };
    // A Worktree chat whose first message makes its worktree; the stand-in edits
    // caret.rs there, then takes `more` (the turns of the messages after the first).
    let chat_then = |turn: Turn, more: Vec<glint_agent::fake::Step>| {
        step(move |ws, window, cx| {
            use glint_agent::fake::{self, Step as Say};
            let Some(root) = ws.root(cx) else { return };
            let worktree = root.join(".glint/worktrees").join(NAME);
            let mut steps = vec![
                Say::Read,
                fake::initialized(),
                fake::session_started("shot-worktree"),
                Say::Read,
            ];
            steps.extend(worktree_edit(
                &worktree,
                "crates/glint-editor/src/caret.rs",
                "pub struct Caret; // solid while typing",
            ));
            if turn == Turn::Committed {
                steps.push(Say::Shell(
                    "GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 git -c user.name=Agent -c user.email=agent@example.invalid commit -qam 'Keep the caret solid while typing'"
                        .into(),
                ));
            }
            if turn != Turn::Running {
                steps.push(Say::Say(
                    serde_json::json!({"type": "assistant", "message": {"id": "m3", "content": [
                        {"type": "text", "text": "The caret stays solid while you type and blinks again after 500 ms."}]}})
                    .to_string(),
                ));
                steps.push(Say::Say(
                    r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":48000}"#
                        .into(),
                ));
            }
            steps.extend(more.iter().cloned());
            let Ok(script) = fake::write(&root.join(".glint/fake-worktree-agent"), &steps) else {
                return;
            };
            ws.open_agent_chat(window, cx);
            if let Some(view) = chat_view(ws, cx) {
                view.update(cx, |view, cx| {
                    view.set_program(&script.display().to_string(), window, cx);
                    view.start_in(glint_agent_ui::agent::Place::Worktree, cx);
                    view.send(MESSAGE, cx);
                });
            }
        })
    };
    let chat = |turn: Turn| chat_then(turn, Vec::new());
    // The project's setup for a new worktree, and how the stand-in `npm` acts.
    let setup_files = |file: SetupFile, mode: &'static str| {
        step(move |ws, _, cx| {
            let Some(root) = ws.root(cx) else { return };
            write(&root, ".glint/npm-mode", mode).ok();
            write(
                &root,
                ".env",
                "DATABASE_URL=postgres://localhost/glint_demo\n",
            )
            .ok();
            match file {
                SetupFile::Cursor => {
                    write(
                        &root,
                        ".cursor/worktrees.json",
                        "{\n  \"setup-worktree\": [\n    \"npm ci\",\n    \"cp \\\"$ROOT_WORKTREE_PATH/.env\\\" .env\"\n  ]\n}\n",
                    ).ok();
                }
                SetupFile::Orca => {
                    write(
                        &root,
                        "orca.yaml",
                        "scripts:\n  setup: |\n    npm ci\n    npm run build\n  archive: npm run db:drop\n",
                    ).ok();
                }
            }
        })
    };
    // A blank chat whose CLI is a stand-in (no install card under the cards).
    let blank_chat = || {
        step(|ws, window, cx| {
            use glint_agent::fake::{self, Step as Say};
            let Some(root) = ws.root(cx) else { return };
            let Ok(script) = fake::write(
                &root.join(".glint/fake-worktree-blank"),
                &[Say::Read, fake::initialized()],
            ) else {
                return;
            };
            ws.open_agent_chat(window, cx);
            if let Some(view) = chat_view(ws, cx) {
                view.update(cx, |view, cx| {
                    view.set_program(&script.display().to_string(), window, cx)
                });
            }
        })
    };
    let with_view = |f: fn(
        &mut glint_agent_ui::agent::AgentView,
        &mut Window,
        &mut gpui_kit::Context<glint_agent_ui::agent::AgentView>,
    )| {
        step(move |ws, window, cx| {
            if let Some(view) = chat_view(ws, cx) {
                view.update(cx, |view, cx| f(view, window, cx));
            }
        })
    };
    let at_work = |turn: Turn, clean: bool| {
        let mut steps = vec![open(clean), chat(turn)];
        steps.extend((0..4).map(|_| pump()));
        steps
    };
    let merge_card = |turn: Turn, clean: bool, before: Option<Step>| {
        let mut steps = at_work(turn, clean);
        steps.extend(before);
        steps.push(with_view(|view, window, cx| {
            view.open_merge_card(window, cx)
        }));
        steps.extend((0..2).map(|_| pump()));
        steps
    };
    // main changes caret.rs too, after the chat began.
    let main_moves_on = || {
        step(|ws, _, cx| {
            let Some(root) = ws.root(cx) else { return };
            write(
                &root,
                "crates/glint-editor/src/caret.rs",
                "pub struct Caret; // main's own\n",
            )
            .ok();
            git(&root, &["commit", "-qam", "Caret: main's change"]).ok();
        })
    };
    let conflict = || {
        let mut steps = merge_card(Turn::Committed, true, Some(main_moves_on()));
        steps.push(with_view(|view, _, cx| view.merge_worktree(cx)));
        steps.extend((0..2).map(|_| pump()));
        steps
    };
    // Three Claude Code runs of one request, sent from a blank chat with the project's work
    // committed. Each run's stand-in edits caret.rs in its own worktree; `mixed`: the second run's
    // agent stops before it answers and the third is still at work when the picture is taken.
    let runs_sent = |mixed: bool| {
        let mut steps = vec![
            open(true),
            step(move |ws, window, cx| {
                use glint_agent::fake::{self, Step as Say};
                let Some(root) = ws.root(cx) else { return };
                let worktree = root.join(".glint/worktrees").join(format!("{NAME}-claude"));
                let mut steps = vec![
                    Say::Read,
                    fake::initialized(),
                    fake::session_started("shot-runs"),
                    Say::Read,
                ];
                if mixed {
                    steps.push(Say::Shell(
                        "case \"$PWD\" in *-claude-2) kill $$ ;; esac".into(),
                    ));
                }
                steps.extend(worktree_edit(
                    &worktree,
                    "crates/glint-editor/src/caret.rs",
                    "pub struct Caret; // solid while typing",
                ));
                if mixed {
                    steps.push(Say::Shell(
                        "case \"$PWD\" in *-claude-3) sleep 30 ;; esac".into(),
                    ));
                }
                steps.push(Say::Say(
                    serde_json::json!({"type": "assistant", "message": {"id": "m3", "content": [
                        {"type": "text", "text": "The caret stays solid while you type and blinks again after 500 ms."}]}})
                    .to_string(),
                ));
                steps.push(Say::Say(
                    r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":48000,"total_cost_usd":0.42}"#
                        .into(),
                ));
                let Ok(script) = fake::write(&root.join(".glint/fake-runs-agent"), &steps) else {
                    return;
                };
                let program = script.display().to_string();
                // The runs after the first start Claude Code as the settings name it.
                glint_base::config::set_user_settings_text(
                    &serde_json::json!({"glint.agent.claudePath": program}).to_string(),
                    cx,
                );
                ws.open_agent_chat(window, cx);
                if let Some(view) = chat_view(ws, cx) {
                    view.update(cx, |view, cx| {
                        view.set_program(&program, window, cx);
                        view.start_in(glint_agent_ui::agent::Place::Several, cx);
                        for model in ["sonnet", "haiku"] {
                            view.add_run(
                                glint_agent_ui::agent::RunPick {
                                    agent: glint_agent::Agent::Claude,
                                    model: model.into(),
                                },
                                cx,
                            );
                        }
                        // The run offered first (the next agent of the list) goes.
                        view.drop_run(1, cx);
                    });
                }
            }),
            pump(),
            pump(),
            with_view(|view, _, cx| view.send(MESSAGE, cx)),
        ];
        steps.extend((0..6).map(|_| pump()));
        // No setting is left for the scenes after this one.
        steps.push(step(|_, _, cx| {
            glint_base::config::set_user_settings_text("{}", cx)
        }));
        steps.push(pump());
        steps
    };
    vec![
        // A blank chat's Local / Worktree menu, open.
        fresh(
            "agent-worktree-menu",
            vec![
                open(false),
                blank_chat(),
                pump(),
                click_at(WHERE_MENU.0, WHERE_MENU.1),
            ],
        ),
        // Worktree picked: where it will start, under the field.
        fresh(
            "agent-worktree-note",
            vec![
                open(false),
                blank_chat(),
                step(|ws, window, cx| {
                    if let Some(view) = chat_view(ws, cx) {
                        view.update(cx, |view, cx| {
                            view.start_in(glint_agent_ui::agent::Place::Worktree, cx);
                            view.insert_into_prompt(MESSAGE, window, cx);
                        });
                    }
                }),
                pump(),
                pump(),
            ],
        ),
        fresh("agent-worktree-chat", at_work(Turn::Running, false)),
        fresh(
            "agent-worktree-merge",
            merge_card(Turn::Committed, true, None),
        ),
        fresh(
            "agent-worktree-merge-message",
            merge_card(Turn::Done, true, None),
        ),
        fresh(
            "agent-worktree-other-branch",
            merge_card(
                Turn::Done,
                true,
                Some(step(|ws, _, cx| {
                    let Some(root) = ws.root(cx) else { return };
                    git(&root, &["switch", "-q", "feature/islands"]).ok();
                })),
            ),
        ),
        fresh(
            "agent-worktree-local-changes",
            merge_card(
                Turn::Done,
                true,
                Some(step(|ws, _, cx| {
                    let Some(root) = ws.root(cx) else { return };
                    write(
                        &root,
                        "crates/glint-editor/src/caret.rs",
                        "pub struct Caret; // mine\n",
                    )
                    .ok();
                })),
            ),
        ),
        fresh("agent-worktree-conflict", conflict()),
        fresh("agent-worktree-merge-anyway", {
            let mut steps = conflict();
            steps.push(with_view(|view, _, cx| view.merge_anyway(cx)));
            steps.extend((0..2).map(|_| pump()));
            steps
        }),
        // A new worktree's setup: running, failed, not run, done and opened, from Orca's file;
        // Remove Worktree's cleanup failed.
        fresh("agent-worktree-setup-running", {
            let mut steps = vec![setup_files(SetupFile::Cursor, "hold")];
            steps.extend(at_work(Turn::Running, false));
            steps
        }),
        fresh("agent-worktree-setup-failed", {
            let mut steps = vec![setup_files(SetupFile::Cursor, "fail")];
            steps.extend(at_work(Turn::Running, false));
            steps
        }),
        fresh("agent-worktree-setup-untrusted", {
            let mut steps = vec![setup_files(SetupFile::Cursor, "hold")];
            steps.extend(at_work(Turn::Running, false));
            steps.push(with_view(|view, _, cx| view.show_setup_untrusted(cx)));
            steps.push(pump());
            steps
        }),
        fresh("agent-worktree-setup-done", {
            let mut steps = vec![setup_files(SetupFile::Cursor, "ok")];
            steps.extend(at_work(Turn::Done, false));
            steps.extend((0..2).map(|_| pump()));
            steps.push(with_view(|view, _, cx| view.toggle_setup_step(cx)));
            steps.push(pump());
            steps
        }),
        fresh("agent-worktree-setup-orca", {
            let mut steps = vec![setup_files(SetupFile::Orca, "ok")];
            steps.extend(at_work(Turn::Done, false));
            steps.extend((0..2).map(|_| pump()));
            steps.push(with_view(|view, _, cx| view.toggle_setup_step(cx)));
            steps.push(pump());
            steps
        }),
        fresh("agent-worktree-cleanup-failed", {
            let mut steps = vec![setup_files(SetupFile::Orca, "ok")];
            steps.extend(at_work(Turn::Done, false));
            steps.extend((0..2).map(|_| pump()));
            steps.push(with_view(|view, _, cx| view.ask_remove_worktree(cx)));
            steps.extend((0..2).map(|_| pump()));
            // Remove runs orca.yaml's archive script first; the stand-in `npm run db:drop`
            // fails, and the card asks what to do.
            steps.push(with_view(|view, _, cx| view.remove_worktree(cx)));
            steps.extend((0..6).map(|_| pump()));
            steps
        }),
        fresh("agent-worktree-remove", {
            let mut steps = at_work(Turn::Done, false);
            steps.push(with_view(|view, _, cx| view.ask_remove_worktree(cx)));
            steps.extend((0..2).map(|_| pump()));
            steps
        }),
        fresh("agent-worktree-removed", {
            let mut steps = at_work(Turn::Done, false);
            steps.push(with_view(|view, _, cx| view.ask_remove_worktree(cx)));
            steps.extend((0..2).map(|_| pump()));
            steps.push(with_view(|view, _, cx| view.remove_worktree(cx)));
            steps.extend((0..2).map(|_| pump()));
            steps
        }),
        fresh("agent-worktree-changes", {
            let mut steps = at_work(Turn::Done, false);
            steps.push(with_view(|view, _, cx| view.review_worktree(cx)));
            steps.extend((0..3).map(|_| pump()));
            steps
        }),
        // The real agents, signed in (run only when named in full): two Claude Code chats in
        // worktrees change the same function at once; the first merges, the second through Resolve
        // in Chat; a Codex chat completes a turn and merges. The picture is the second chat at the
        // end; Progress records the run.
        fresh("agent-worktree-live", {
            let mut steps = vec![open(true)];
            steps.push(step(|ws, window, cx| {
                for (agent, message) in [
                    (glint_agent::Agent::Claude, "Rename fn blink in crates/glint-editor/src/caret.rs to toggle_blink, and update its callers."),
                    (glint_agent::Agent::Claude, "Add a doc comment to fn blink in crates/glint-editor/src/caret.rs that says when the caret blinks."),
                    (glint_agent::Agent::Codex, "Add a one-line comment at the top of crates/glint-editor/src/editor.rs naming the file's job."),
                ] {
                    ws.open_agent_chat_beside(None, None, Some(agent), Some(glint_agent_ui::agent::Place::Worktree), window, cx);
                    if let Some(item) = ws.items_of::<glint_tabs::items::tools::AgentItem>(cx).last() {
                        let view = item.read(cx).tool().clone();
                        view.update(cx, |view, cx| {
                            view.set_preferences(&glint_agent_ui::agent::ChatPreferences { mode: glint_agent::PermissionMode::Bypass, ..view.preferences() }, cx);
                            view.send(message, cx);
                        });
                    }
                }
            }));
            // Each step waits a little, so the app's own tasks run between them.
            let settle_turns = || {
                step(|ws, _, cx| {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                        let view = item.read(cx).tool().clone();
                        view.update(cx, |view, cx| view.pump(cx));
                    }
                })
            };
            steps.extend((0..360).map(|_| settle_turns()));
            // Merge each chat in turn; the second one finds conflicts and resolves them.
            let merge_chat = |index: usize| {
                step(move |ws, window, cx| {
                    let chats = ws.items_of::<glint_tabs::items::tools::AgentItem>(cx);
                    if let Some(item) = chats.get(index) {
                        let view = item.read(cx).tool().clone();
                        view.update(cx, |view, cx| view.open_merge_card(window, cx));
                    }
                })
            };
            let confirm = |index: usize| {
                step(move |ws, _, cx| {
                    let chats = ws.items_of::<glint_tabs::items::tools::AgentItem>(cx);
                    if let Some(item) = chats.get(index) {
                        let view = item.read(cx).tool().clone();
                        view.update(cx, |view, cx| {
                            match view
                                .worktree_card(cx)
                                .and_then(|card| card.buttons.first().cloned())
                                .as_deref()
                            {
                                Some("Merge") => view.merge_worktree(cx),
                                Some("Resolve in Chat") => view.resolve_in_chat(cx),
                                _ => {}
                            }
                        });
                    }
                })
            };
            for index in [0, 1, 2] {
                steps.push(merge_chat(index));
                steps.extend((0..6).map(|_| settle_turns()));
                steps.push(confirm(index));
                steps.extend((0..240).map(|_| settle_turns()));
                steps.push(confirm(index));
                steps.extend((0..6).map(|_| settle_turns()));
            }
            steps
        }),
        fresh("agent-worktree-editor", {
            let mut steps = at_work(Turn::Done, false);
            steps.push(step(|ws, window, cx| {
                let Some(root) = ws.root(cx) else { return };
                let file = root
                    .join(".glint/worktrees")
                    .join(NAME)
                    .join("crates/glint-editor/src/caret.rs");
                ws.open_path(&file, OpenMode::Permanent, None, window, cx);
            }));
            steps.push(pump());
            steps
        }),
        // The pull-request card, filled in by the agent.
        fresh(
            "agent-worktree-pull-request",
            pull_request_card(&chat_then, &pump, &open, &with_view, true),
        ),
        // The card while the agent writes: the fields shimmer, Create dimmed.
        fresh(
            "agent-worktree-pull-request-writing",
            pull_request_card(&chat_then, &pump, &open, &with_view, false),
        ),
        // The card at 300px: its fields and buttons wrap inside it. The window is taller
        // than the others, so the field under the card and Claude Code's sign-in card
        // above it (the scenes' sandbox has no account) are in sight too.
        Scene {
            height: 1100.,
            ..fresh("narrow-agent-worktree-pull-request", {
                let mut steps = pull_request_card(&chat_then, &pump, &open, &with_view, true);
                steps.push(step(|ws, _, cx| ws.set_dock_size(Dock::Right, 300., cx)));
                steps.push(pump());
                steps
            })
        },
        // The chip with "#42 Open" and the bar with "#42".
        fresh(
            "agent-worktree-pr-open",
            pull_request_followed(&chat, &pump, &open, "open"),
        ),
        // Merged: "#42 Merged", and the bar offers Remove Worktree….
        fresh(
            "agent-worktree-pr-merged",
            pull_request_followed(&chat, &pump, &open, "merged"),
        ),
        // Failed checks, a cross after "#42 Open" on the chip and Fix CI in the bar after "#42".
        fresh(
            "agent-worktree-pr-checks",
            pull_request_checked(
                &chat,
                &pump,
                &open,
                glint_github::fake::answers::CHECK_RUNS,
                glint_github::fake::answers::STATUSES,
            ),
        ),
        // The card that merges #42 when its checks pass, while they run.
        fresh("agent-worktree-pr-merge", {
            let mut steps = pull_request_checked(&chat, &pump, &open, RUNNING_RUNS, NO_STATUSES);
            steps.push(with_view(|view, _, cx| view.open_merge_pull_request(cx)));
            steps.extend((0..3).map(|_| pump()));
            steps
        }),
        // The card's Method open: the three methods the repository allows, in GitHub's order
        // and words, the one the setting names ticked.
        fresh("agent-worktree-pr-merge-methods", {
            let mut steps = pull_request_checked(&chat, &pump, &open, RUNNING_RUNS, NO_STATUSES);
            steps.push(with_view(|view, _, cx| view.open_merge_pull_request(cx)));
            steps.extend((0..3).map(|_| pump()));
            steps.push(click_on("agent-merge-method"));
            steps.extend((0..2).map(|_| pump()));
            steps
        }),
        // A merge when ready waits: "Auto-merge" after the running checks on the chip, and
        // the thread's line.
        fresh("agent-worktree-pr-auto-merge", {
            let mut steps = pull_request_checked(&chat, &pump, &open, RUNNING_RUNS, NO_STATUSES);
            steps.push(with_view(|view, _, cx| view.open_merge_pull_request(cx)));
            steps.extend((0..3).map(|_| pump()));
            steps.push(with_view(|view, _, cx| view.merge_when_ready(cx)));
            steps.extend((0..2).map(|_| pump()));
            steps
        }),
        // The merge card at 300px, as a narrow panel lays a card out.
        Scene {
            height: 1100.,
            ..fresh("narrow-agent-worktree-pr-merge", {
                let mut steps =
                    pull_request_checked(&chat, &pump, &open, RUNNING_RUNS, NO_STATUSES);
                steps.push(with_view(|view, _, cx| view.open_merge_pull_request(cx)));
                steps.extend((0..3).map(|_| pump()));
                steps.push(step(|ws, _, cx| ws.set_dock_size(Dock::Right, 300., cx)));
                steps.push(pump());
                steps
            })
        },
        // Several agents for one request: the runs line with three runs picked; the strip with a
        // run done, one failed and one at work; the Compare tab; the card after one run is merged.
        fresh(
            "agent-runs-line",
            vec![
                open(false),
                blank_chat(),
                pump(),
                with_view(|view, window, cx| {
                    view.start_in(glint_agent_ui::agent::Place::Several, cx);
                    // Codex is not installed on the scenes' machine: the runs are Claude
                    // Code's models.
                    for model in ["sonnet", "haiku"] {
                        view.add_run(
                            glint_agent_ui::agent::RunPick {
                                agent: glint_agent::Agent::Claude,
                                model: model.into(),
                            },
                            cx,
                        );
                    }
                    view.drop_run(1, cx);
                    view.insert_into_prompt(MESSAGE, window, cx);
                }),
                pump(),
                pump(),
            ],
        ),
        fresh("agent-runs-strip", runs_sent(true)),
        fresh("agent-runs-compare", {
            let mut steps = runs_sent(true);
            steps.push(with_view(|view, _, cx| view.compare_runs(cx)));
            steps.extend((0..3).map(|_| pump()));
            steps
        }),
        fresh("agent-runs-merged", {
            let mut steps = runs_sent(false);
            steps.push(with_view(|view, window, cx| {
                view.open_merge_card(window, cx)
            }));
            steps.extend((0..2).map(|_| pump()));
            steps.push(with_view(|view, _, cx| view.merge_worktree(cx)));
            steps.extend((0..4).map(|_| pump()));
            steps
        }),
    ]
}

/// Check runs of the pull request's head while CI runs: one job running, one passed.
const RUNNING_RUNS: &str = r#"{"total_count":2,"check_runs":[{"id":70001,"name":"fmt + clippy","status":"completed","conclusion":"success","html_url":"https://github.com/glinthq/glint/actions/runs/9001/job/70001","details_url":"https://github.com/glinthq/glint/actions/runs/9001/job/70001","app":{"slug":"github-actions"}},{"id":70002,"name":"test (macos-latest)","status":"in_progress","conclusion":null,"html_url":"https://github.com/glinthq/glint/actions/runs/9001/job/70002","details_url":"https://github.com/glinthq/glint/actions/runs/9001/job/70002","app":{"slug":"github-actions"}}]}"#;

/// A commit without statuses.
const NO_STATUSES: &str = r#"{"state":"pending","statuses":[],"sha":"a1b2c3d4e5f60718293a4b5c6d7e8f9012345678","total_count":0}"#;

/// [`pull_request_followed`] with the pull request open and its head commit's checks as `runs`
/// (check runs) and `statuses` say; GitHub can merge it.
fn pull_request_checked(
    chat: &dyn Fn(Turn) -> Step,
    pump: &dyn Fn() -> Step,
    open: &dyn Fn(bool) -> Step,
    runs: &'static str,
    statuses: &'static str,
) -> Vec<Step> {
    let mut steps = pull_request_followed(chat, pump, open, "open");
    // After GitHub is set up, before the chat starts: its first read finds them.
    steps.insert(
        3,
        step(move |_, _, _| {
            use glint_github::fake::{Reply, answers};
            let server = github_server();
            server.route(
                &answers::check_runs_path(answers::HEAD_SHA),
                Reply::json(200, runs),
            );
            server.route(
                &answers::status_path(answers::HEAD_SHA),
                Reply::json(200, statuses),
            );
            server.route(
                &answers::pull_path(42),
                Reply::json(
                    200,
                    &answers::pull_read(
                        42,
                        PR_BRANCH,
                        "Keep the caret solid while typing",
                        "open",
                        Some(true),
                        "unstable",
                    ),
                ),
            );
        }),
    );
    steps
}

/// The branch of the worktree scenes' chat.
const PR_BRANCH: &str = "glint/fix-the-caret-blink";

/// GitHub for a worktree scene: signed in to the shared stand-in, the project's `origin` on
/// github.com with its pushes going to a bare repository beside the project
/// (`url.<bare>.pushInsteadOf`), `main` pushed, and the branch's pull request as `pull` says
/// (`None`: it has none).
fn pull_request_github(pull: Option<&'static str>) -> Step {
    step(move |ws, _window, cx| {
        use glint_github::fake::{Reply, answers};
        let Some(root) = ws.root(cx) else { return };
        let server = github_server();
        let pulls = match pull {
            Some(state) => format!(
                "[{}]",
                answers::pull(42, PR_BRANCH, "Keep the caret solid while typing", state)
            ),
            None => "[]".to_owned(),
        };
        server.route(
            &answers::branch_pulls_path(PR_BRANCH),
            Reply::json(200, &pulls),
        );
        server.route(
            &answers::repository_path(),
            Reply::json(200, answers::REPOSITORY),
        );
        // No checks on the head commit unless the scene routes some: the server is every scene's.
        server.route(
            &answers::check_runs_path(answers::HEAD_SHA),
            Reply::json(200, answers::NO_CHECK_RUNS),
        );
        server.route(
            &answers::status_path(answers::HEAD_SHA),
            Reply::json(200, &answers::no_statuses(answers::HEAD_SHA)),
        );
        let state = root.join(".glint").join("github-state.json");
        std::fs::create_dir_all(root.join(".glint")).ok();
        std::fs::write(&state, r#"{ "signIn": "token", "login": "octocat" }"#).ok();
        let keychain = glint_base::github::MemoryKeychain::default();
        keychain.insert(
            glint_base::github::KEYCHAIN_URL,
            "octocat",
            b"github_pat_scene",
        );
        glint_base::github::install(
            glint_base::github::GitHubEnv {
                api: server.url().to_string(),
                path: Some(std::ffi::OsString::new()),
                keychain: glint_base::github::Keychain::Memory(keychain),
                state_file: Some(state),
            },
            cx,
        );
        let bare = root.with_extension("remote.git");
        std::fs::remove_dir_all(&bare).ok();
        std::fs::create_dir_all(&bare).ok();
        git(&bare, &["init", "-q", "--bare"]).ok();
        let github = "https://github.com/glinthq/glint.git";
        git(&root, &["remote", "remove", "origin"]).ok();
        git(&root, &["remote", "add", "origin", github]).ok();
        git(
            &root,
            &[
                "config",
                &format!("url.{}.pushInsteadOf", bare.display()),
                github,
            ],
        )
        .ok();
        git(&root, &["push", "-q", "-u", "origin", "main"]).ok();
        if let Some(project) = ws.project().cloned() {
            project.update(cx, |project, cx| project.refresh_git(cx));
        }
        // The account reads its kept sign-in when a window first needs it.
        let account = glint_base::github::account(cx);
        account.update(cx, |account, cx| account.restore(cx));
    })
}

/// A step on the scene's chat view.
type ViewStep = fn(
    &mut glint_agent_ui::agent::AgentView,
    &mut Window,
    &mut gpui_kit::Context<glint_agent_ui::agent::AgentView>,
);

/// The pull-request card of a chat whose work is committed: the agent's reply filled in
/// (`written`), or the agent still writing.
fn pull_request_card(
    chat_then: &dyn Fn(Turn, Vec<glint_agent::fake::Step>) -> Step,
    pump: &dyn Fn() -> Step,
    open: &dyn Fn(bool) -> Step,
    with_view: &dyn Fn(ViewStep) -> Step,
    written: bool,
) -> Vec<Step> {
    use glint_agent::fake::Step as Say;
    // The request is read; the reply comes (or never does: the turn runs on).
    let mut more = vec![Say::Read];
    if written {
        more.push(Say::Say(
            serde_json::json!({"type": "assistant", "message": {"id": "pr", "content": [
                {"type": "text", "text": "Keep the caret solid while typing\n\nThe caret stays solid while you type and blinks again 500 ms after the last key.\n\n- Checked by typing in `caret.rs` and pausing."}]}})
            .to_string(),
        ));
        more.push(Say::Say(
            r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":6000}"#.into(),
        ));
    }
    let mut steps = vec![
        step(|_, window, _| window.activate_window()),
        open(true),
        pull_request_github(None),
        chat_then(Turn::Done, more),
    ];
    steps.extend((0..4).map(|_| pump()));
    steps.push(with_view(|view, window, cx| {
        view.open_pull_request(window, cx)
    }));
    steps.extend((0..4).map(|_| pump()));
    steps
}

/// A chat whose committed work is on GitHub, with its pull request in `state`.
fn pull_request_followed(
    chat: &dyn Fn(Turn) -> Step,
    pump: &dyn Fn() -> Step,
    open: &dyn Fn(bool) -> Step,
    state: &'static str,
) -> Vec<Step> {
    let mut steps = vec![
        // The chat follows its pull request while it is in sight in an active window.
        step(|_, window, _| window.activate_window()),
        open(true),
        pull_request_github(Some(state)),
        chat(Turn::Committed),
    ];
    steps.extend((0..3).map(|_| pump()));
    // The branch pushed, as Create left it: nothing to push.
    steps.push(step(|ws, _, cx| {
        let Some(root) = ws.root(cx) else { return };
        let worktree = root.join(".glint/worktrees").join("fix-the-caret-blink");
        git(&worktree, &["push", "-q", "-u", "origin", PR_BRANCH]).ok();
        if let Some(view) = chat_view(ws, cx) {
            view.update(cx, |view, cx| view.git_changed(cx));
        }
    }));
    steps.extend((0..4).map(|_| pump()));
    steps
}

/// Where a chat's Local / Worktree button is drawn in a 1440×900 window with the chat in the
/// right island (read off a rendered scene).
const WHERE_MENU: (f32, f32) = (1174., 841.);
