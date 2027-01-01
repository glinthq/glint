//! The window itself: its docks, tabs, title bar on each system, notifications and settings.

use std::time::Duration;

use glint_agent_ui::agent::pins;
use glint_app::workspace::Overlay;
use glint_app::workspace::split::Direction;
use glint_base::item::OpenMode;
use glint_base::notifications::Notification;
use glint_base::tools::{Dock, ToolId};
use glint_pickers::popup::PopupMode;
use glint_theme::Platform;
use glint_ui::WindowChrome;
use gpui_kit::px;

use super::chat::{agent_scene, shot_transcript};
use super::editor::editor_menu_step;
use crate::demo::Demo;
use crate::scene::{Scene, Step, click_at, files, focus_editor, on, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "workspace",
    "crash-notice",
    "notification-center-buttons",
    "all-panels",
    "popup-actions",
    "one-window-chats",
    "one-window-chats-pinned",
    "one-window-guest",
    "one-window-no-folder",
    "settings",
    "settings-json",
    "format-tooltip",
];

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let open_files = &demo.open_files;
    let mut scenes = vec![
        scene(
            "workspace",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    ws.toggle_dock(Dock::Bottom, window, cx);
                    focus_editor(ws, window, cx);
                }),
            ],
        ),
        // ⌘+ once: the whole window at 120%, the level in the info bar.
        scene(
            "zoomed",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    ws.toggle_dock(Dock::Bottom, window, cx);
                    glint_app::zoom::step(1., cx);
                    focus_editor(ws, window, cx);
                }),
            ],
        ),
        scene(
            "all-panels",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    ws.toggle_dock(Dock::Bottom, window, cx);
                    ws.toggle_dock(Dock::Right, window, cx);
                    ws.split(Direction::Right, window, cx);
                    let root = ws.root(cx).unwrap_or_default();
                    ws.open_path(
                        &root.join("crates/glint-editor/src/lib.rs"),
                        OpenMode::Permanent,
                        None,
                        window,
                        cx,
                    );
                    // Focus in the terminal: the editor's active tab turns neutral.
                    ws.focus_tool(ToolId::Terminal, window, cx);
                }),
            ],
        ),
        scene("notifications", vec![files(open_files), three_toasts()]),
        // The stack of toasts under the pointer: open, each toast in full.
        scene(
            "notifications-stack-open",
            vec![
                files(open_files),
                three_toasts(),
                step(|_, window, cx| {
                    use gpui_kit::{Modifiers, MouseMoveEvent, PlatformInput, point};
                    let position = point(window.viewport_size().width - px(100.), px(70.));
                    window.dispatch_event(
                        PlatformInput::MouseMove(MouseMoveEvent {
                            position,
                            pressed_button: None,
                            modifiers: Modifiers::default(),
                        }),
                        cx,
                    );
                }),
                // The stack opens in 400 ms.
                step(|_, _, _| {}),
            ],
        ),
        scene(
            "notification-center",
            vec![
                files(open_files),
                step(|ws, _, cx| {
                    ws.notify(Notification::info("Indexed 18 files"), cx);
                    ws.notify(Notification::success("Switched to main"), cx);
                    ws.notify(
                        Notification::warning("keymap.json has warnings")
                            .message("#2: unknown command \"foo.bar\""),
                        cx,
                    );
                    ws.toggle_overlay(Overlay::Notifications, cx);
                }),
            ],
        ),
        // The same list where the toasts had buttons, in English and Russian: under the words.
        scene(
            "notification-center-buttons",
            vec![
                files(open_files),
                step(|_, _, _| {}),
                notices_with_buttons(),
            ],
        ),
        Scene {
            locale: glint_l10n::Locale::Ru,
            ..scene(
                "notification-center-buttons-ru",
                vec![
                    files(open_files),
                    step(|_, _, _| {}),
                    notices_with_buttons(),
                ],
            )
        },
        // The notice on the start after a crash, in English and Russian.
        scene("crash-notice", vec![files(open_files), crash_notice()]),
        Scene {
            locale: glint_l10n::Locale::Ru,
            ..scene("crash-notice-ru", vec![files(open_files), crash_notice()])
        },
        // Chats on the left of every window, a chat in front as a tab.
        scene("one-window-chats", one_window_chats(files(open_files))),
        // Pinned chats above the others (the owner, 2026-12-29: as in Claude), one of them
        // open.
        scene("one-window-chats-pinned", {
            let mut steps = one_window_chats(files(open_files));
            steps.push(step(|_, _, _| {}));
            steps.push(step(|ws, _, cx| {
                let Some(root) = ws.root(cx) else { return };
                let past = glint_agent::history::list(&root, 10);
                for id in ["past-3", "past-2"] {
                    if let Some(summary) = past.iter().find(|summary| summary.id == id) {
                        pins::pin(summary, &root, None, cx);
                    }
                }
                let Some(list) = ws.chats_lists(cx).into_iter().next() else {
                    return;
                };
                cx.defer(move |cx| {
                    list.update(cx, |list, cx| {
                        let row = list
                            .rows(cx)
                            .iter()
                            .position(|row| row.session.as_deref() == Some("past-2"));
                        if let Some(row) = row {
                            list.select_row(row, cx);
                        }
                    });
                });
            }));
            steps.push(step(|_, _, _| {}));
            steps
        }),
        on(
            Platform::Windows,
            scene("win-one-window-chats", one_window_chats(files(open_files))),
        ),
        on(
            Platform::Linux,
            scene(
                "linux-one-window-chats",
                one_window_chats(files(open_files)),
            ),
        ),
        // A chat of another folder in front: the tools show that folder, the title names it,
        // muted, with the window's own after it.
        scene("one-window-guest", {
            let mut steps = vec![files(open_files)];
            steps.push(step(|ws, window, cx| {
                let guest = std::env::temp_dir()
                    .join("glint-shot-guest")
                    .join("glint-site");
                std::fs::create_dir_all(guest.join("src")).ok();
                std::fs::write(guest.join("index.html"), "<!doctype html>\n").ok();
                std::fs::write(guest.join("src/main.js"), "export {};\n").ok();
                // A chat of the guest folder with a conversation, continued here as Chats opens a
                // past chat (scene round 4).
                let Some(dir) = glint_agent::history::project_dir(&guest) else {
                    ws.new_chat_in(Some(guest), window, cx);
                    return;
                };
                std::fs::create_dir_all(&dir).ok();
                shot_transcript(
                    &dir,
                    "guest-1",
                    &[
                        "Add a dark theme toggle to the site's header",
                        "The header now has a toggle that switches the site between light and \
                         dark, and remembers the choice in localStorage.",
                    ],
                    Duration::from_secs(20 * 60),
                );
                match glint_agent::history::list(&guest, 10).into_iter().next() {
                    Some(summary) => ws.open_past_chat(&summary, &guest, None, window, cx),
                    None => {
                        ws.new_chat_in(Some(guest), window, cx);
                    }
                }
            }));
            steps.push(step(|_, _, _| {
                std::thread::sleep(std::time::Duration::from_millis(300))
            }));
            steps
        }),
        // A window with no folder and no tab: New Chat's agent cards with the project picker.
        Scene {
            project: false,
            ..scene(
                "one-window-no-folder",
                vec![step(|ws, window, cx| {
                    ws.new_chat_in_front(window, cx);
                })],
            )
        },
        scene(
            "settings-menu",
            vec![
                files(open_files),
                step(|ws, _, cx| ws.toggle_overlay(Overlay::SettingsMenu, cx)),
            ],
        ),
        scene(
            "tab-menu",
            vec![
                files(open_files),
                step(|ws, _, cx| {
                    let pane = ws.active_pane().clone();
                    let item = pane.read(cx).tabs().get(1).map(|t| t.item.item_id());
                    if let Some(item) = item {
                        pane.update(cx, |pane, cx| {
                            pane.open_context_menu(item, gpui_kit::point(px(470.), px(52.)), cx)
                        });
                    }
                }),
            ],
        ),
        scene(
            "maximized",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    focus_editor(ws, window, cx);
                    ws.toggle_maximize(window, cx);
                }),
            ],
        ),
        Scene {
            name: "small-window",
            width: 960.,
            height: 600.,
            project: true,
            platform: Platform::Mac,
            chrome: None,
            fresh: false,
            locale: glint_l10n::Locale::En,
            signed_in: false,
            steps: vec![
                files(open_files),
                step(|ws, window, cx| {
                    ws.toggle_dock(Dock::Bottom, window, cx);
                    ws.toggle_dock(Dock::Right, window, cx);
                    focus_editor(ws, window, cx);
                }),
            ],
        },
        // ⌘,: the settings editor generated from the schema.
        scene(
            "settings",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.open_settings(window, cx)),
            ],
        ),
        // A JSON file (property keys, strings, numbers).
        scene(
            "settings-json",
            vec![step(|ws, window, cx| {
                let root = ws.root(cx).unwrap_or_default();
                ws.open_path(
                    &root.join(".glint/settings.json"),
                    OpenMode::Permanent,
                    None,
                    window,
                    cx,
                );
            })],
        ),
    ];

    // Windows and Linux: the title bar with the window's own buttons, the menus
    // behind ☰, and keys written as those systems write them.
    for (platform, tag) in [(Platform::Windows, "win"), (Platform::Linux, "linux")] {
        let name =
            |what: &str| -> &'static str { Box::leak(format!("{tag}-{what}").into_boxed_str()) };
        scenes.push(on(
            platform,
            scene(
                name("workspace"),
                vec![
                    files(open_files),
                    step(|ws, window, cx| {
                        ws.toggle_dock(Dock::Bottom, window, cx);
                        focus_editor(ws, window, cx);
                    }),
                ],
            ),
        ));
        scenes.push(on(
            platform,
            scene(
                name("app-menu"),
                vec![
                    files(open_files),
                    step(|ws, _, cx| ws.toggle_overlay(Overlay::AppMenu, cx)),
                    // File, the first name: its entries are in a submenu.
                    click_at(60., 60.),
                ],
            ),
        ));
        scenes.push(on(
            platform,
            scene(
                name("popup-actions"),
                vec![
                    files(open_files),
                    step(|ws, window, cx| ws.toggle_popup(PopupMode::Actions, "", window, cx)),
                ],
            ),
        ));
        scenes.push(on(
            platform,
            Scene {
                project: false,
                ..scene(name("welcome"), Vec::new())
            },
        ));
        scenes.push(on(
            platform,
            scene(
                name("editor-context-menu"),
                vec![files(open_files), editor_menu_step()],
            ),
        ));
    }
    // A maximized Windows window (the middle button restores), and a Linux window
    // whose window manager kept its own title bar: no buttons of ours.
    scenes.push(Scene {
        chrome: Some(WindowChrome::Windows {
            maximized: true,
            fullscreen: false,
        }),
        ..on(
            Platform::Windows,
            scene("win-titlebar-maximized", vec![files(open_files)]),
        )
    });
    scenes.push(Scene {
        chrome: Some(WindowChrome::Linux {
            controls: None,
            maximized: false,
        }),
        ..on(
            Platform::Linux,
            scene("linux-titlebar-server", vec![files(open_files)]),
        )
    });
    scenes.push(format_tooltip_scene());
    scenes
}

/// Three toasts, one of each kind that has no button.
fn three_toasts() -> Step {
    step(|ws, _, cx| {
        ws.notify(Notification::success("Switched to main"), cx);
        ws.notify(
            Notification::warning("settings.json has warnings")
                .message("3:5: unknown setting \"editor.fontSize2\""),
            cx,
        );
        ws.notify(
            Notification::error("Cannot check out feature/islands")
                .message("Your local changes would be overwritten."),
            cx,
        );
    })
}

/// The crash notice, about a report that need not exist: the notice does not read it.
fn crash_notice() -> Step {
    step(|ws, _, cx| {
        let report = std::path::Path::new("2026-12-17T09-30-12.345Z-1a2b3c.txt");
        ws.notify(
            glint_app::crash_notice::notification(report, glint_ui::locale(cx)),
            cx,
        );
    })
}

/// The bell's list open over notifications that had buttons in their toasts.
fn notices_with_buttons() -> Step {
    step(|ws, _, cx| {
        glint_base::extensions::set_glint_extensions(Vec::new(), Default::default(), cx);
        ws.notify(Notification::success("Switched to main"), cx);
        ws.notify(
            glint_app::crash_notice::notification(
                std::path::Path::new("2026-12-17T09-30-12.345Z-1a2b3c.txt"),
                glint_ui::locale(cx),
            ),
            cx,
        );
        ws.offer_extension("typescript", cx);
        ws.toggle_overlay(Overlay::Notifications, cx);
    })
}

/// The demo chat as a tab of the middle island, Chats in front on the left.
fn one_window_chats(open_files: Step) -> Vec<Step> {
    let mut steps = vec![open_files];
    // Past chats of the project, a few days apart, under the open chat (scene round 4).
    steps.push(step(|ws, _, cx| {
        // Pins are the app's: another scene's go.
        for id in ["past-2", "past-3"] {
            pins::unpin(glint_agent::Agent::Claude, id, cx);
        }
        let Some(root) = ws.root(cx) else { return };
        let Some(dir) = glint_agent::history::project_dir(&root) else {
            return;
        };
        std::fs::create_dir_all(&dir).ok();
        let hour = Duration::from_secs(3600);
        let day = 24 * hour;
        for (id, said, age) in [
            (
                "past-1",
                "Make the welcome page's recent list keyboard friendly",
                3 * hour,
            ),
            (
                "past-2",
                "Why does the formatter run twice on save?",
                day + hour,
            ),
            ("past-3", "Split the settings page into sections", 4 * day),
            ("past-4", "Write the release notes for 0.7.5", 9 * day),
        ] {
            shot_transcript(&dir, id, &[said, "Done."], age);
        }
    }));
    steps.push(step(|ws, window, cx| {
        ws.new_chat_in_front(window, cx);
    }));
    steps.extend(agent_scene());
    steps.push(step(|ws, window, cx| {
        let Some(chat) = ws.front_chat(cx) else {
            return;
        };
        ws.show_chats(window, cx);
        ws.show_chat_here(&chat, None, window, cx);
    }));
    steps
}

/// The ⚡ button's tooltip names the file's formatter beside its linters. A TypeScript file of a
/// project with Prettier's configuration and a stand-in program that says it is Prettier 3.7.4, the
/// pointer on ⚡.
fn format_tooltip_scene() -> Scene {
    Scene {
        // The stand-in and the file stay out of the other scenes' project.
        fresh: true,
        ..scene(
            "format-tooltip",
            vec![
                step(|ws, window, cx| {
                    let Some(root) = ws.root(cx) else { return };
                    std::fs::write(root.join(".prettierrc"), "{ \"semi\": false }\n").ok();
                    let bin = root.join("node_modules/.bin");
                    std::fs::create_dir_all(&bin).ok();
                    let program = bin.join("prettier");
                    std::fs::write(
                        &program,
                        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 3.7.4; exit 0; fi\ncat\n",
                    ).ok();
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt as _;
                        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
                            .ok();
                    }
                    let file = root.join("site/src/App.tsx");
                    if let Some(folder) = file.parent() {
                        std::fs::create_dir_all(folder).ok();
                    }
                    std::fs::write(
                        &file,
                        "export function App() {\n  return <main className=\"app\">Glint</main>\n}\n",
                    ).ok();
                    glint_base::persistence::trust_folder(&root).ok();
                    ws.format_unattended(cx);
                    ws.open_path(&file, OpenMode::Permanent, None, window, cx);
                }),
                // The lookup, then `prettier --version`, both off the main thread.
                step(|_, _, _| std::thread::sleep(Duration::from_millis(300))),
                step(|_, _, _| std::thread::sleep(Duration::from_millis(300))),
                step(|_, _, _| std::thread::sleep(Duration::from_millis(300))),
                step(|_, window, cx| {
                    use gpui_kit::{Modifiers, MouseMoveEvent, PlatformInput, point};
                    window.dispatch_event(
                        PlatformInput::MouseMove(MouseMoveEvent {
                            position: point(px(FORMAT_TOOLTIP_ZAP.0), px(FORMAT_TOOLTIP_ZAP.1)),
                            pressed_button: None,
                            modifiers: Modifiers::default(),
                        }),
                        cx,
                    );
                }),
                step(|_, _, _| std::thread::sleep(Duration::from_millis(600))),
                step(|_, _, _| {}),
                step(|_, _, _| {}),
            ],
        )
    }
}

/// Where the ⚡ button is in a 1440-wide macOS window's title bar.
const FORMAT_TOOLTIP_ZAP: (f32, f32) = (1320., 18.);
