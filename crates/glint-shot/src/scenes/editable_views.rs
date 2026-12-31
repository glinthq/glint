//! The example board, and a stopped component with the same view contract.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use crate::scene::{Scene, Step, scene, step};
use glint_base::{extensions, item::OpenMode};
use glint_extension_host::{Button, Event, Phase, Pointer};
use glint_l10n::Locale;
use glint_theme::Platform;

pub(crate) const LIGHT: &[&str] = &[
    "editable-view-selected",
    "editable-view-resizing",
    "editable-view-writing",
    "editable-view-stopped",
];

#[derive(Clone, Copy)]
enum State {
    Selected,
    Resizing,
    Writing,
    Stopped,
}

fn link(stopped: bool) -> std::io::Result<PathBuf> {
    static RUN: AtomicU32 = AtomicU32::new(0);
    let dir =
        glint_platform::temp::run_dir(&format!("view-{}", RUN.fetch_add(1, Ordering::Relaxed)));
    let folder = dir.join("board");
    let root = dir.join("extensions");
    std::fs::create_dir_all(&folder)?;
    let (manifest, code): (&str, &[u8]) = if stopped {
        (
            r#"{
            "id":"probe","name":"Board","publisher":"glint","version":"0.1.0",
            "description":"An example board.","license":"MIT",
            "repository":"https://example.org/board","glint":">=0.12.0",
            "code":{"wasm":"extension.wasm","api":"0.3"},
            "contributes":{"views":[{"id":"probe.canvas","title":"Board","files":["*.board"],"edits":true}]}
        }"#,
            include_bytes!("../../../glint-extension-host/tests/fixtures/editing.wasm"),
        )
    } else {
        (
            include_str!(
                "../../../../infra/extensions-registry/examples/board/glint-extension.json"
            ),
            include_bytes!("../../../glint-extension-host/tests/fixtures/example-board.wasm"),
        )
    };
    std::fs::write(
        folder.join("glint-extension.json"),
        manifest.replace(">=0.13.0", ">=0.12.0"),
    )?;
    std::fs::write(folder.join("extension.wasm"), code)?;
    glint_extensions::glint::link_folder(&folder, &root, &extensions::host())
        .map_err(std::io::Error::other)?;
    Ok(root)
}

fn prepare(state: State, ru: bool) -> Step {
    step(move |ws, window, cx| {
        let Some(root) = ws.root(cx) else { return };
        let path = root.join("plan.board");
        let mut text =
            include_str!("../../../../infra/extensions-registry/examples/board/example.board")
                .to_string();
        if ru {
            text = text
                .replace("Design", "Макет")
                .replace("Build", "Сборка")
                .replace("Review", "Проверка");
        }
        if matches!(state, State::Stopped) {
            text = "trap".into();
        }
        match std::fs::write(&path, text).and_then(|()| link(matches!(state, State::Stopped))) {
            Ok(dir) => extensions::set_glint_extensions_dir(dir, cx),
            Err(error) => {
                println!("board: {error}");
                return;
            }
        }
        ws.open_path(&path, OpenMode::Permanent, None, window, cx);
    })
}

fn gesture(state: State) -> Step {
    step(move |ws, _, cx| {
        let Some(tab) = ws.active_file_view(cx) else {
            return;
        };
        tab.update(cx, |tab, cx| {
            if matches!(state, State::Stopped) {
                return;
            }
            let mut pointer = |phase, x, y, clicks| {
                tab.test_event(
                    Event::Pointer(Pointer {
                        phase,
                        x,
                        y,
                        clicks,
                        shift: false,
                        control: false,
                        alt: false,
                        command: false,
                        button: Button::Left,
                        units_per_pixel: 1.,
                    }),
                    cx,
                )
            };
            pointer(Phase::Down, 210., 195., 1);
            pointer(Phase::Up, 210., 195., 1);
            match state {
                State::Resizing => {
                    pointer(Phase::Down, 328., 248., 1);
                    pointer(Phase::Move, 414., 294., 1);
                }
                State::Writing => {
                    pointer(Phase::Down, 210., 195., 2);
                    pointer(Phase::Up, 210., 195., 2);
                }
                _ => {}
            }
        });
    })
}

fn wait() -> Vec<Step> {
    // A screenshot step holds the foreground. Let the worker return
    // between steps, bounded even if the component fails to load.
    (0..60)
        .map(|_| {
            step(|ws, _, cx| {
                if !ws
                    .active_file_view(cx)
                    .is_some_and(|view| view.read(cx).is_settled())
                {
                    std::thread::sleep(Duration::from_millis(15));
                }
            })
        })
        .collect()
}

pub(crate) fn scenes() -> Vec<Scene> {
    let mut out = Vec::new();
    for (state, names) in [
        (
            State::Selected,
            [
                "editable-view-selected",
                "win-editable-view-selected",
                "linux-editable-view-selected",
                "ru-editable-view-selected",
            ],
        ),
        (
            State::Resizing,
            [
                "editable-view-resizing",
                "win-editable-view-resizing",
                "linux-editable-view-resizing",
                "ru-editable-view-resizing",
            ],
        ),
        (
            State::Writing,
            [
                "editable-view-writing",
                "win-editable-view-writing",
                "linux-editable-view-writing",
                "ru-editable-view-writing",
            ],
        ),
        (
            State::Stopped,
            [
                "editable-view-stopped",
                "win-editable-view-stopped",
                "linux-editable-view-stopped",
                "ru-editable-view-stopped",
            ],
        ),
    ] {
        for (name, platform) in names.into_iter().zip([
            Platform::Mac,
            Platform::Windows,
            Platform::Linux,
            Platform::Mac,
        ]) {
            let ru = name.starts_with("ru-");
            let mut steps = [
                vec![prepare(state, ru)],
                wait(),
                vec![gesture(state)],
                wait(),
            ]
            .concat();
            if matches!(state, State::Writing) {
                steps.push(step(move |ws, window, cx| {
                    if let Some(tab) = ws.active_file_view(cx)
                        && let Some(input) = tab.read(cx).field_input()
                    {
                        input.update(cx, |input, cx| {
                            input.focus(window, cx);
                            input.select_all(window, cx);
                            input.replace(
                                if ru {
                                    "Проверить макет"
                                } else {
                                    "Review layout"
                                },
                                window,
                                cx,
                            );
                            input.select_all(window, cx);
                        });
                    }
                }));
            }
            out.push(Scene {
                fresh: true,
                platform,
                locale: if ru { Locale::Ru } else { Locale::En },
                width: 1060.,
                height: 680.,
                ..scene(name, steps)
            });
        }
    }
    out
}
