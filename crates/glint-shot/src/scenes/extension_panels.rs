//! The SDK example linked just as an extension author would link it. Its
//! only inputs are the demo project's tasks and a stand-in agent's questions.

use crate::demo::Demo;
use crate::scene::{Scene, Step, click_on, on, scene, step};
use glint_base::tools::Dock;
use glint_l10n::Locale;
use glint_tabs::items::extension_panel::PanelItem;
use glint_theme::Platform;
use glint_work::host::work_asks::WorkRunner as _;
use std::time::Duration;

pub(crate) const LIGHT: &[&str] = &[
    "extension-panel",
    "extension-panel-access",
    "extension-panel-question",
    "extension-panel-empty",
    "extension-panel-loading",
    "extension-panel-error",
    "extension-panel-partial",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Access,
    Loading,
    Empty,
    Error,
    Partial,
    List,
    Question,
}

fn install(page: Page) -> Step {
    step(move |ws, window, cx| {
        glint_app::app::track_workspace(&cx.entity(), window, cx);
        let Some(root) = ws.root(cx) else { return };
        ws.pause_runner();
        ws.trust_workspace(cx);
        let Some(folder) = root.parent() else { return };
        let dir = folder.join("panel-example");
        let source = dir.join("source");
        let store = dir.join("installed");
        let manifest = include_str!(
            "../../../../infra/extensions-registry/examples/panel/glint-extension.json"
        )
        .replace(">=0.12.0", concat!(">=", env!("CARGO_PKG_VERSION")));
        let made = std::fs::create_dir_all(&source)
            .and_then(|()| std::fs::write(source.join("glint-extension.json"), manifest))
            .and_then(|()| {
                std::fs::write(
                    source.join("extension.wasm"),
                    include_bytes!(
                        "../../../glint-extension-host/tests/fixtures/example-panel.wasm"
                    ),
                )
            });
        if let Err(err) = made {
            eprintln!("panel sample: {err}");
            return;
        }
        if let Err(err) =
            glint_extensions::glint::link_folder(&source, &store, &glint_base::extensions::host())
        {
            eprintln!("panel install: {err}");
            return;
        }
        glint_base::extensions::set_glint_extensions_dir(store, cx);
        if page == Page::Empty {
            ws.notifications_mut().clear();
            return;
        }
        for (n, stage, title) in [
            (1, "in-progress", "Open a file beside its diff"),
            (2, "plan", "Remember the last search"),
            (3, "inbox", "Show the active branch"),
        ] {
            let dir = root.join(".glint/tasks").join(format!("{n:03}-example"));
            if let Err(error) = std::fs::create_dir_all(&dir) {
                eprintln!("panel demo folder: {error}");
                return;
            }
            let text = format!("---\nstage: {stage}\nautostart: false\n---\n# {title}");
            if let Err(err) = glint_tasks::json::create(&dir, n, &text, None) {
                eprintln!("panel demo task: {err}");
            }
        }
        ws.follow_own_work(cx);
        ws.notifications_mut().clear();
    })
}

fn wait(steps: &mut Vec<Step>) {
    // The component answers between frames on the extension thread.
    steps.extend((0..20).map(|_| step(|_, _, _| std::thread::sleep(Duration::from_millis(15)))));
}

pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let panel = |name, page: Page, width: f32| {
        let files = demo.open_files.clone();
        let mut steps = vec![step(move |ws, w, cx| files(ws, w, cx)), install(page)];
        if page == Page::Question {
            steps.extend(super::chat::question_steps());
        }
        wait(&mut steps);
        steps.push(step(move |ws, window, cx| {
            ws.notifications_mut().clear();
            ws.set_dock_size(Dock::Right, width, cx);
            ws.run_command("panel.show", window, cx);
        }));
        if !matches!(page, Page::Access | Page::Loading | Page::Error) {
            steps.push(click_on("extension-panel-grant"));
            wait(&mut steps);
            if page == Page::Question {
                steps.push(step(|ws, window, cx| {
                    for tab in ws.items_of::<PanelItem>(cx) {
                        let Some(view) = tab.read(cx).view(cx) else {
                            continue;
                        };
                        if let Some(row) = view
                            .sections
                            .iter()
                            .flat_map(|s| &s.rows)
                            .find(|row| row.reply.is_some())
                        {
                            tab.update(cx, |tab, cx| tab.reveal(row.id.clone(), window, cx));
                        }
                    }
                }));
                wait(&mut steps);
            }
        }
        // Hold the transient states still for one frame. The other scenes
        // exercise the installed example, including its native reply form.
        if matches!(page, Page::Loading | Page::Error | Page::Partial) {
            steps.push(step(move |ws, _, cx| {
                for tab in ws.items_of::<PanelItem>(cx) {
                    let data = tab.read(cx).content().clone();
                    data.update(cx, |data, cx| {
                        data.permissions.clear();
                        data.error = match page {
                            Page::Error => {
                                Some("The panel could not load. Try refreshing it.".into())
                            }
                            Page::Partial => Some("Some sources are unavailable.".into()),
                            _ => None,
                        };
                        cx.notify();
                    });
                }
            }));
        }
        Scene {
            fresh: true,
            signed_in: true,
            ..scene(name, steps)
        }
    };
    vec![
        panel("extension-panel-access", Page::Access, 360.),
        panel("extension-panel", Page::List, 360.),
        panel("extension-panel-question", Page::Question, 400.),
        panel("extension-panel-empty", Page::Empty, 360.),
        panel("extension-panel-loading", Page::Loading, 360.),
        panel("extension-panel-error", Page::Error, 360.),
        panel("extension-panel-partial", Page::Partial, 360.),
        Scene {
            locale: Locale::Ru,
            ..panel("ru-extension-panel", Page::List, 360.)
        },
        Scene {
            locale: Locale::Ru,
            ..panel("narrow-extension-panel", Page::Question, 240.)
        },
        on(
            Platform::Windows,
            panel("win-extension-panel", Page::List, 360.),
        ),
        on(
            Platform::Linux,
            panel("linux-extension-panel", Page::List, 360.),
        ),
    ]
}
