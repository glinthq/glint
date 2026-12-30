//! The Search, Structure, Problems and Terminal tools, and find in the editor.

use std::time::Duration;

use glint_base::tools::{Dock, ToolId};
use glint_pickers::popup::PopupMode;
use glint_tabs::items::tools::{ProblemsItem, SearchItem};
use gpui_kit::px;

use crate::demo::{Demo, demo_diagnostics};
use crate::scene::{Scene, click_at, files, focus_editor, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &["search-tool", "problems", "find-bar"];

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let open_files = &demo.open_files;
    vec![
        // Project search in the Search tool, with Aa on.
        scene(
            "search-tool",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    ws.search_in_tool("caret", window, cx);
                    for search in ws.items_of::<SearchItem>(cx) {
                        search.update(cx, |s, cx| {
                            s.tool().update(cx, |t, cx| {
                                t.set_options(
                                    glint_tools::search::SearchOptions {
                                        case_sensitive: true,
                                        ..Default::default()
                                    },
                                    cx,
                                )
                            })
                        });
                    }
                }),
            ],
        ),
        // Structure of the active editor, following the caret.
        scene(
            "structure",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    ws.toggle_dock(Dock::Right, window, cx);
                    focus_editor(ws, window, cx);
                }),
            ],
        ),
        // Problems: diagnostics in the tool, the editor's squiggles and chip.
        scene(
            "problems",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    let root = ws.root(cx).unwrap_or_default();
                    let element = root.join("crates/glint-editor/src/element.rs");
                    let editor = root.join("crates/glint-editor/src/editor.rs");
                    ws.focus_tool(ToolId::Problems, window, cx);
                    for problems in ws.items_of::<ProblemsItem>(cx) {
                        let diagnostics = demo_diagnostics(&element, &editor);
                        problems.update(cx, |p, cx| {
                            p.tool()
                                .update(cx, |t, cx| t.set_diagnostics(diagnostics, cx))
                        });
                    }
                    if let Some(doc) = ws.document(&element) {
                        doc.update(cx, |doc, cx| {
                            let text = doc.text().to_string();
                            let at = |needle: &str| {
                                let start = text.find(needle).unwrap_or(0);
                                start..start + needle.len()
                            };
                            doc.set_diagnostics(
                                vec![
                                    glint_editor::Diagnostic::new(
                                        at("EditorStyle::from_theme"),
                                        glint_editor::Severity::Error,
                                        "cannot find type `EditorStyle` in this scope",
                                    ),
                                    glint_editor::Diagnostic::new(
                                        at("glide"),
                                        glint_editor::Severity::Warning,
                                        "unused variable: `glide`",
                                    ),
                                ],
                                cx,
                            )
                        });
                    }
                }),
            ],
        ),
        // The editor's find bar (⌘F) with a query and a toggle on.
        scene(
            "find-bar",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    focus_editor(ws, window, cx);
                    if let Some(item) = ws.active_editor(cx) {
                        let editor = item.read(cx).editor().clone();
                        editor.update(cx, |e, cx| {
                            e.show_find(true, window, cx);
                            e.set_find_query("caret", window, cx);
                        });
                    }
                }),
            ],
        ),
        // The shells a new terminal can run, in the Tools popup.
        scene(
            "terminal-profiles",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.focus_tool(ToolId::Terminal, window, cx)),
                // Terminal: New Terminal With Profile.
                step(|ws, window, cx| ws.toggle_popup(PopupMode::Tools, "Terminal: ", window, cx)),
            ],
        ),
        // The terminal island's "+" and caret, at rest and under the pointer.
        scene(
            "terminal-plus",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.focus_tool(ToolId::Terminal, window, cx)),
                step(|_, _, _| {}),
            ],
        ),
        scene(
            "terminal-plus-hover",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.focus_tool(ToolId::Terminal, window, cx)),
                step(|_, _, _| {}),
                step(|_, window, cx| {
                    use gpui_kit::{Modifiers, MouseMoveEvent, PlatformInput, point};
                    window.dispatch_event(
                        PlatformInput::MouseMove(MouseMoveEvent {
                            position: point(px(608.5), px(631.)),
                            pressed_button: None,
                            modifiers: Modifiers::default(),
                        }),
                        cx,
                    );
                }),
                // The caret's tooltip comes after a moment.
                step(|_, _, _| std::thread::sleep(Duration::from_millis(600))),
                step(|_, _, _| {}),
                step(|_, _, _| {}),
            ],
        ),
        // The caret beside the terminal island's "+": the shells a new terminal
        // can run.
        scene(
            "terminal-menu",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.focus_tool(ToolId::Terminal, window, cx)),
                step(|_, _, _| {}),
                click_at(608.5, 631.),
            ],
        ),
    ]
}
