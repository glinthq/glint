//! Scenes shown another way: narrow windows, Russian, another interface font, and the website's scenes as Windows and Linux show them.

use std::sync::Arc;

use glint_base::tools::{Dock, ToolId};
use glint_pickers::popup::PopupMode;
use glint_tabs::items::release_notes::NotesPage;
use glint_theme::Platform;

use super::agents::{WorkflowShot, acp_chat_scene_with, ultracode_scene, workflow_scene};
use super::updates::shot_notes;
use crate::demo::Demo;
use crate::scene::{
    Scene, Step, StepFn, click_on, right_click_at, scene, shot_agents, shot_agents_running,
    shot_chats, step,
};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "main-chat-ru",
    "main-chat-ru-row-menu",
    "main-chat-ru-waiting",
    "extensions-view-ru",
];

/// The scenes the website (tryglint.dev) shows. Each is also rendered as Windows and Linux show it,
/// so every visitor sees their own system.
const SITE_SCENES: &[&str] = &[
    "agent-chat",
    "first-run",
    "git",
    "git-side-by-side",
    "lsp-completion",
    "lsp-hover",
    "lsp-quick-fix",
    "lsp-references",
    "lsp-rename",
    "popup-goto",
    "popup-search",
    "problems",
    "update-ready",
];

/// The scenes of narrow panels: what the agent chat, Release Notes and the Agents picker look like
/// when their island is narrow (the right panel at its 240px minimum and a little wider, the editor
/// at its 360px minimum).
fn narrow_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    let files = || {
        let f = open_files.clone();
        step(move |ws, window, cx| f(ws, window, cx))
    };
    // The agent chat open, every agent's card in sight, the right panel
    // `width` wide (set after the chat opened, which widens a narrow panel).
    let cards = |width: f32, added: bool| {
        vec![
            files(),
            step(move |ws, window, cx| {
                if added {
                    shot_agents(ws, None, cx);
                }
                ws.open_agent_chat(window, cx);
            }),
            step(move |ws, _, cx| ws.set_dock_size(Dock::Right, width, cx)),
            step(|_, _, _| {}),
        ]
    };
    // Release Notes in an editor island `editor` wide in the 1440px window:
    // the left panel 300 wide, the right panel taking the rest.
    let notes = |editor: f32, ready: bool| {
        vec![
            files(),
            step(move |ws, window, cx| {
                let (notes, newest, older) = shot_notes();
                let page = if ready {
                    let running = older.unwrap_or_else(|| newest.clone());
                    glint_base::updater::preview_with(
                        running.clone(),
                        glint_base::updater::Status::Ready {
                            version: newest.clone(),
                        },
                        cx,
                    );
                    NotesPage::new(notes, running, Some(newest.clone()), None, newest)
                } else {
                    NotesPage::new(notes, newest.clone(), None, older, newest)
                };
                ws.open_release_notes(page, window, cx);
                if !ws.panel_geometry()[Dock::Right.index()].open {
                    ws.toggle_dock(Dock::Right, window, cx);
                }
                let left = if editor < 400. { 400. } else { 300. };
                ws.set_dock_size(Dock::Left, left, cx);
                ws.set_dock_size(Dock::Right, 1440. - 4. * 8. - left - editor, cx);
            }),
            step(|_, _, _| {}),
        ]
    };
    vec![
        scene("narrow-agent-cards-240", cards(240., false)),
        scene("narrow-agent-cards-300", cards(300., false)),
        scene("narrow-agent-cards-380", cards(380., false)),
        scene("narrow-agent-cards-440", cards(440., false)),
        scene("narrow-agent-cards-many-240", cards(240., true)),
        scene("narrow-agent-sign-in-240", {
            let mut steps = cards(240., false);
            steps.push(step(|ws, _, cx| {
                for view in shot_chats(ws, cx) {
                    view.update(cx, |view, cx| view.show_signed_out(cx));
                }
            }));
            steps.push(step(|_, _, _| {}));
            steps
        }),
        // The model select on Claude's card, opened: its menu keeps clear
        // of the panel's right edge.
        scene("narrow-agent-model-menu-240", {
            let mut steps = cards(240., false);
            steps.push(click_on("agent-card-model-claude"));
            steps
        }),
        scene("narrow-agent-model-menu-440", {
            let mut steps = cards(440., false);
            steps.push(click_on("agent-card-model-claude"));
            steps
        }),
        // The ACP Registry tab at its top, Auggie CLI selected: names as
        // long as Auggie's beside a description that does not fit.
        scene(
            "narrow-agent-picker-registry-top",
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
                            .position(|label| label == "Auggie CLI")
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
        // A chat with Auggie CLI in a narrow panel: its name under the field
        // in its brand's green.
        scene("narrow-agent-composer-auggie", {
            let mut steps = vec![files()];
            steps.extend(acp_chat_scene_with("auggie"));
            steps.push(step(|ws, _, cx| ws.set_dock_size(Dock::Right, 300., cx)));
            steps.push(step(|_, _, _| {}));
            steps
        }),
        // Ultracode at 300px: the button's icons, and a running workflow's block.
        scene("narrow-agent-ultracode", {
            let mut steps = vec![files()];
            steps.extend(ultracode_scene(true));
            steps.insert(
                steps.len() - 1,
                step(|ws, _, cx| ws.set_dock_size(Dock::Right, 300., cx)),
            );
            steps
        }),
        scene("narrow-agent-workflow-running", {
            let mut steps = vec![files()];
            steps.extend(workflow_scene(WorkflowShot::Running));
            steps.push(step(|ws, _, cx| ws.set_dock_size(Dock::Right, 300., cx)));
            steps.push(step(|_, _, _| {}));
            steps
        }),
        // Added agents in their brands' colours: Auggie's green, Kilo's
        // yellow, Mistral's orange, OpenCode black and white.
        scene(
            "narrow-agent-brands",
            vec![
                files(),
                step(|ws, window, cx| {
                    shot_agents_running(
                        ws,
                        &[("auggie", None), ("kilo", None), ("mistral-vibe", None)],
                        cx,
                    );
                    ws.open_agent_chat(window, cx);
                }),
                step(|ws, _, cx| ws.set_dock_size(Dock::Right, 440., cx)),
                step(|_, _, _| {}),
            ],
        ),
        scene("narrow-release-notes-600", notes(600., false)),
        scene("narrow-release-notes-360", notes(360., false)),
        scene("narrow-release-notes-ready-360", notes(360., true)),
    ]
}

/// Where a narrow copy of a scene squeezes it: the right panel, the left
/// panel or the editor island at its minimum width.
#[derive(Clone, Copy)]
enum Squeeze {
    Right,
    Left,
    Editor,
}

/// `narrow-<scene>` copies of scenes that draw a panel or a tab, ending with their island at its
/// minimum width (the sweep of narrow panels).
fn narrow_copies(scenes: &[Scene]) -> Vec<Scene> {
    use Squeeze::*;
    let squeezed: &[(&str, Squeeze)] = &[
        ("agent-chat", Right),
        ("agent-install", Right),
        ("agent-cursor-install", Right),
        ("agent-sign-in", Right),
        ("agent-long-command", Right),
        ("agent-code-blocks", Right),
        ("agent-question", Right),
        ("agent-chat-steps", Right),
        ("agent-next-step", Right),
        ("agent-attachments", Right),
        ("agent-tabs", Right),
        ("agent-acp", Right),
        ("agent-runtime-node", Right),
        ("agent-runtime-uv", Right),
        ("agent-download", Right),
        ("agent-sign-in-methods", Right),
        ("agent-sign-in-terminal", Right),
        ("agent-worktree-chat", Right),
        ("agent-worktree-merge", Right),
        ("agent-worktree-conflict", Right),
        ("agent-worktree-other-branch", Right),
        ("agent-worktree-remove", Right),
        ("agent-find", Right),
        ("agent-rewind-card", Right),
        ("child-chats-told", Right),
        ("child-chats-held", Right),
        ("main-chat-working", Left),
        ("main-chat-waiting", Left),
        ("structure", Right),
        ("git", Left),
        ("git-graph", Left),
        ("search-tool", Left),
        ("branches", Left),
        ("settings", Editor),
        ("md-preview-tab", Editor),
        ("image-viewer", Editor),
        ("audio-player", Editor),
        ("video-player", Editor),
        ("release-notes-ready", Editor),
        ("extensions-window-installed", Editor),
        ("git-side-by-side", Editor),
        ("conflict", Editor),
        ("onboarding", Editor),
        ("agent-worktree-changes", Editor),
    ];
    let mut copies: Vec<Scene> = squeezed
        .iter()
        .filter_map(|(name, squeeze)| {
            let base = scenes.iter().find(|s| s.name == *name)?;
            let mut copy = base.clone();
            copy.name = Box::leak(format!("narrow-{name}").into_boxed_str());
            let squeeze = *squeeze;
            copy.steps.push(step(move |ws, window, cx| match squeeze {
                Squeeze::Right => ws.set_dock_size(Dock::Right, 240., cx),
                Squeeze::Left => ws.set_dock_size(Dock::Left, 200., cx),
                Squeeze::Editor => {
                    if !ws.panel_geometry()[Dock::Right.index()].open {
                        ws.toggle_dock(Dock::Right, window, cx);
                    }
                    if !ws.panel_geometry()[Dock::Left.index()].open {
                        ws.toggle_dock(Dock::Left, window, cx);
                    }
                    ws.set_dock_size(Dock::Left, 400., cx);
                    ws.set_dock_size(Dock::Right, 1440. - 4. * 8. - 400. - 360., cx);
                }
            }));
            copy.steps.push(step(|_, _, _| {}));
            Some(copy)
        })
        .collect();
    // The chat at 240px in a window tall enough to show its folded line
    // ("Edited element.rs, ran …  5 steps") above the cards under the field.
    if let Some(base) = scenes.iter().find(|s| s.name == "agent-chat") {
        let mut tall = base.clone();
        tall.name = "narrow-agent-chat-tall";
        tall.height = 1400.;
        tall.steps
            .push(step(|ws, _, cx| ws.set_dock_size(Dock::Right, 240., cx)));
        tall.steps.push(step(|_, _, _| {}));
        copies.push(tall);
    }
    // The field and the bars on it at the widths they have to fit: the row under the field stays
    // one line, the changes bar narrows to "+8 −0", icons, then "…".
    for name in ["agent-chat", "agent-worktree-chat", "agent-worktree-merge"] {
        let Some(base) = scenes.iter().find(|s| s.name == name) else {
            continue;
        };
        for width in [320., 390., 720.] {
            let mut copy = base.clone();
            copy.name = Box::leak(format!("fit-{width}-{name}").into_boxed_str());
            copy.steps.push(step(move |ws, _, cx| {
                ws.set_dock_size(Dock::Right, width, cx)
            }));
            copy.steps.push(step(|_, _, _| {}));
            copies.push(copy);
        }
    }
    copies
}

/// The interface in the system's own, proportional font with the code in JetBrains Mono, in English
/// and Russian, and with a font this machine does not have.
fn ui_font_scenes(scenes: &[Scene]) -> Vec<Scene> {
    use glint_l10n::Locale;
    const SYSTEM: &str = "system-ui";
    const MISSING: &str = "No Such Font";
    [
        ("workspace", "ui-font-workspace", SYSTEM, Locale::En),
        ("popup-goto", "ui-font-picker", SYSTEM, Locale::En),
        ("popup-search", "ui-font-search", SYSTEM, Locale::En),
        ("popup-actions", "ui-font-actions-ru", SYSTEM, Locale::Ru),
        ("workspace", "ui-font-workspace-ru", SYSTEM, Locale::Ru),
        ("workspace", "ui-font-missing", MISSING, Locale::En),
        ("lsp-completion", "ui-font-completion", SYSTEM, Locale::En),
        ("ts-errors-hover", "ui-font-problem", SYSTEM, Locale::En),
        ("diff-findings", "ui-font-findings", SYSTEM, Locale::En),
    ]
    .into_iter()
    .filter_map(|(base, name, family, locale)| {
        let mut scene = scenes.iter().find(|scene| scene.name == base)?.clone();
        scene.name = name;
        scene.locale = locale;
        scene.steps.insert(
            0,
            step(move |_, _, cx| {
                // The settings build the theme anew: they name the look the scene is in.
                let theme = glint_theme::theme(cx).name.clone();
                let settings = serde_json::json!({
                    "glint.ui.fontFamily": family,
                    "workbench.colorTheme": theme.as_ref(),
                });
                glint_base::config::set_user_settings_text(&settings.to_string(), cx)
            }),
        );
        Some(scene)
    })
    .collect()
}

/// The `ru-` scenes: the stage-1 surfaces (⇧⌘P and every menu) in Russian, for the
/// owner to read, and at the smallest sizes for longer words. Most are copies of
/// English scenes; Windows and Linux ones are named `win-ru-…`, `linux-ru-…`.
fn russian_scenes(scenes: &[Scene], open_files: &Arc<StepFn>) -> Vec<Scene> {
    use glint_l10n::Locale;
    let russian = |mut scene: Scene, name: String| -> Scene {
        scene.name = Box::leak(name.into_boxed_str());
        scene.locale = Locale::Ru;
        scene
    };
    let copy = |base: &str, name: &str| -> Option<Scene> {
        let found = scenes.iter().find(|s| s.name == base)?;
        Some(russian(found.clone(), name.to_string()))
    };
    let mut out: Vec<Scene> = [
        ("popup-actions", "ru-popup-actions"),
        ("popup-all-query", "ru-popup-all-query"),
        ("popup-goto", "ru-popup-goto"),
        ("popup-tools", "ru-popup-tools"),
        ("popup-search", "ru-popup-search"),
        ("popup-elsewhere", "ru-popup-elsewhere"),
        ("settings-menu", "ru-gear-menu"),
        ("tab-menu", "ru-tab-context-menu"),
        ("editor-context-menu", "ru-editor-context-menu"),
        ("changes-menu", "ru-changes-context-menu"),
        ("review-comments", "ru-review-comments"),
        ("agent-findings", "ru-agent-findings"),
        ("agent-rewind-card", "ru-agent-rewind-card"),
        ("agent-fork", "ru-agent-fork"),
        ("agent-queue", "ru-agent-queue"),
        ("child-chats-working", "ru-child-chats-working"),
        ("child-chats-child", "ru-child-chats-child"),
        ("child-chats-held", "ru-child-chats-held"),
        ("narrow-main-chat-working", "main-chat-ru"),
        ("main-chat-row-menu", "main-chat-ru-row-menu"),
        ("narrow-main-chat-waiting", "main-chat-ru-waiting"),
        ("git-more-menu-commit", "ru-git-more-menu"),
        ("image-menu", "ru-image-menu"),
        ("all-panels", "ru-all-panels"),
        ("win-app-menu", "win-ru-app-menu"),
        ("linux-app-menu", "linux-ru-app-menu"),
        ("win-popup-actions", "win-ru-popup-actions"),
        ("agent-untrusted", "ru-agent-untrusted"),
        ("agent-runs-compare", "ru-agent-runs-compare"),
        ("extensions-store-reviews", "ru-extensions-store-reviews"),
        (
            "extensions-store-review-editor",
            "ru-extensions-store-review-editor",
        ),
        // What an extension may do, in Russian, and the new mark.
        ("extensions-store-tools", "ru-extensions-store-tools"),
        (
            "extensions-store-update-permission",
            "ru-extensions-store-update-permission",
        ),
        (
            "extensions-glint-installed",
            "ru-extensions-glint-installed",
        ),
        // The Extensions view.
        ("extensions-view", "extensions-view-ru"),
        // Their longer Russian words in the chat's footer, the Git tool and Chats.
        ("agent-continue-menu", "ru-agent-continue-menu"),
        ("agent-continue-card", "ru-agent-continue-card"),
        ("agent-continued-line", "ru-agent-continued-line"),
        ("agent-follow-on", "ru-agent-follow-on"),
        ("agent-follow-stopped", "ru-agent-follow-stopped"),
        ("git-file-history", "ru-git-file-history"),
        ("git-file-history-renamed", "ru-git-file-history-renamed"),
        ("agent-terminal-menu", "ru-agent-terminal-menu"),
        ("agent-terminal-working", "ru-agent-terminal-working"),
        ("agent-terminal-waiting", "ru-agent-terminal-waiting"),
    ]
    .into_iter()
    .filter_map(|(base, name)| copy(base, name))
    .collect();
    let files = open_files.clone();
    let with_files = move || -> Step {
        let files = files.clone();
        step(move |ws, window, cx| files(ws, window, cx))
    };
    let actions = |name: &str, query: &'static str| {
        russian(
            scene(
                "ru",
                vec![
                    with_files(),
                    step(move |ws, window, cx| {
                        ws.toggle_popup(PopupMode::Actions, query, window, cx)
                    }),
                ],
            ),
            name.to_string(),
        )
    };
    // English words find a Russian row: the matched letters in the English.
    out.push(actions("ru-popup-actions-query", "save"));
    out.push(actions("ru-popup-actions-query-ru", "сохр"));
    out.push(russian(
        scene(
            "ru",
            vec![
                with_files(),
                step(|ws, window, cx| ws.open_locale_picker(window, cx)),
            ],
        ),
        "ru-locale-picker".into(),
    ));
    // The Files tool's menu: a right click on a file of the tree.
    out.push(russian(
        scene(
            "ru",
            vec![
                with_files(),
                step(|ws, window, cx| ws.focus_tool(ToolId::Files, window, cx)),
                right_click_at(120., 130.),
            ],
        ),
        "ru-files-context-menu".into(),
    ));
    // A text field's own menu (the kit's Cut, Copy, Paste, Select All): a right
    // click in ⇧⌘P's field.
    out.push(russian(
        scene(
            "ru",
            vec![
                with_files(),
                step(|ws, window, cx| ws.toggle_popup(PopupMode::Actions, "сохр", window, cx)),
                right_click_at(560., 138.),
            ],
        ),
        "ru-input-menu".into(),
    ));
    // The smallest window Glint opens (960×600): the longest Russian titles whole,
    // the English giving way.
    if let Some(mut small) = copy("popup-actions", "ru-popup-actions-min-window") {
        small.width = 960.;
        small.height = 600.;
        out.push(small);
    }
    if let Some(mut small) = copy("win-app-menu", "win-ru-app-menu-min-window") {
        small.width = 960.;
        small.height = 600.;
        out.push(small);
    }
    // The detail under the list in the smallest window.
    if let Some(mut small) = copy(
        "extensions-store-update-permission",
        "ru-extensions-store-update-permission-min-window",
    ) {
        small.width = 960.;
        small.height = 600.;
        out.push(small);
    }
    // The Files menu from a 200px panel, opened at a row's right end.
    out.push(russian(
        scene(
            "ru",
            vec![
                with_files(),
                step(|ws, window, cx| ws.focus_tool(ToolId::Files, window, cx)),
                step(|ws, _, cx| ws.set_dock_size(Dock::Left, 200., cx)),
                step(|_, _, _| {}),
                right_click_at(190., 130.),
            ],
        ),
        "ru-files-context-menu-200".into(),
    ));
    // Every panel at its minimum width, the tools' tabs in Russian.
    if let Some(mut min) = copy("all-panels", "ru-all-panels-min") {
        min.steps.push(step(|ws, _, cx| {
            ws.set_dock_size(Dock::Left, 200., cx);
            ws.set_dock_size(Dock::Right, 240., cx);
        }));
        min.steps.push(step(|_, _, _| {}));
        out.push(min);
    }
    out
}

/// Adds the copies of `scenes` drawn another way, each after what it copies.
pub(crate) fn add(scenes: &mut Vec<Scene>, demo: &Demo) {
    let open_files = &demo.open_files;
    scenes.extend(narrow_scenes(open_files));
    scenes.extend(narrow_copies(scenes));
    scenes.extend(russian_scenes(scenes, open_files));
    scenes.extend(ui_font_scenes(scenes));

    // The website shows these scenes to every visitor in their own system's title bar and keys, so
    // each gets a `win-` and a `linux-` copy.
    let mut copies = Vec::new();
    for (platform, tag) in [(Platform::Windows, "win"), (Platform::Linux, "linux")] {
        for name in SITE_SCENES {
            let full = format!("{tag}-{name}");
            if scenes.iter().any(|s| s.name == full) {
                continue;
            }
            if let Some(base) = scenes.iter().find(|s| s.name == *name) {
                copies.push(Scene {
                    name: Box::leak(full.into_boxed_str()),
                    platform,
                    ..base.clone()
                });
            }
        }
    }
    scenes.extend(copies);
}
