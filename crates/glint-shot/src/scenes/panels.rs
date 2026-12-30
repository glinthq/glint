//! The tools side by side, for one look at what they share: the top with its search, the rows and
//! the headings. Each is a scene of its tool, also in Russian, at 240 px and in an imported theme.

use glint_base::tools::Dock;
use glint_tabs::items::tools::ProblemsItem;

use super::popups::imported_theme;
use crate::demo::demo_diagnostics;
use crate::scene::{Scene, step};

/// The scene, the one it repeats, and the panel its tool stands in.
const PANELS: &[(&str, &str, Dock)] = &[
    ("panels-work", "work-tool-queue", Dock::Left),
    ("panels-chats", "one-window-chats-pinned", Dock::Left),
    ("panels-extensions", "extensions-view-store", Dock::Left),
    ("panels-git", "git", Dock::Left),
    ("panels-search", "search-tool", Dock::Left),
    ("panels-structure", "structure", Dock::Right),
    ("panels-problems", "problems", Dock::Bottom),
    ("panels-actions", "github-actions", Dock::Left),
];

/// The panels of `scenes`, which hold the scenes they repeat.
pub(crate) fn scenes(scenes: &[Scene]) -> Vec<Scene> {
    let mut panels = Vec::new();
    for (name, base, dock) in PANELS {
        let Some(base) = scenes.iter().find(|scene| scene.name == *base) else {
            continue;
        };
        let mut base = base.clone();
        if *dock == Dock::Bottom {
            // What the linters found in the open files came after the scene's own list.
            base.steps.push(step(|ws, _, cx| {
                let root = ws.root(cx).unwrap_or_default();
                let of = |file: &str| root.join("crates/glint-editor/src").join(file);
                let listed = demo_diagnostics(&of("element.rs"), &of("editor.rs"));
                for problems in ws.items_of::<ProblemsItem>(cx) {
                    let tool = problems.read(cx).tool().clone();
                    tool.update(cx, |tool, cx| tool.set_diagnostics(listed.clone(), cx));
                }
            }));
        }
        let named = |tag: &str| Scene {
            name: Box::leak(format!("{tag}{name}").into_boxed_str()),
            ..base.clone()
        };
        panels.push(named(""));

        let mut russian = named("ru-");
        russian.locale = glint_l10n::Locale::Ru;
        panels.push(russian);

        let mut narrow = named("narrow-");
        let dock = *dock;
        if dock == Dock::Bottom {
            // The panel under the editor is as wide as the window leaves it.
            narrow.width = 900.;
        }
        narrow.steps.push(step(move |ws, window, cx| {
            if dock == Dock::Bottom {
                for side in [Dock::Left, Dock::Right] {
                    if !ws.panel_geometry()[side.index()].open {
                        ws.toggle_dock(side, window, cx);
                    }
                    ws.set_dock_size(side, 300., cx);
                }
            } else {
                ws.set_dock_size(dock, 240., cx);
            }
        }));
        narrow.steps.push(step(|_, _, _| {}));
        panels.push(narrow);

        let mut imported = named("imported-");
        imported.steps.push(step(|_, _, cx| imported_theme(cx)));
        imported.steps.push(step(|_, _, _| {}));
        panels.push(imported);
    }
    panels
}
