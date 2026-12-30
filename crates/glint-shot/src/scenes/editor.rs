//! What the editor draws over and beside the text: blame, layers, problems at a line's end, links.

use std::sync::Arc;
use std::time::Duration;

use glint_app::workspace::Workspace;
use glint_base::item::OpenMode;
use glint_theme::Platform;
use gpui_kit::{App, Window, px};

use crate::demo::Demo;
use crate::scene::{Scene, Step, StepFn, files, on, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "editor-inline-diagnostics",
    "editor-inline-diagnostics-wrap",
    "editor-blame-line",
    "editor-blame-hover",
    "editor-blame-info-bar",
    // The display layers in both themes.
    "editor-inlay",
    "editor-line-note",
    "editor-block",
    "editor-layers-wrap",
    "links-cmd-hover",
    "links-css",
    "links-card",
];

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let open_files = &demo.open_files;
    let mut scenes = Vec::new();
    // The editor's context menu over a selection.
    scenes.push(scene(
        "editor-context-menu",
        vec![files(open_files), editor_menu_step()],
    ));
    // Git blame: the note after the caret's line, its card, the info bar item.
    scenes.extend(blame_scenes(open_files));
    // Display layers: an inlay hint, a line-end note, a block between lines.
    scenes.extend(layer_scenes(open_files));
    // A line's problem at its end, soft wrap off and on.
    scenes.extend(inline_diagnostics_scenes(open_files));
    scenes.extend(link_scenes());
    scenes
}

/// Selects the active editor's lines 4–6 and opens its context menu over them
/// (scenes of the editor's context menu).
pub(crate) fn editor_menu_step() -> Step {
    step(|ws, window, cx| {
        let Some(item) = ws.active_editor(cx) else {
            return;
        };
        let editor = item.read(cx).editor().clone();
        editor.update(cx, |editor, cx| {
            use glint_text::RopeExt as _;
            let rope = editor.document().read(cx).text().clone();
            let (start, end) = (rope.line_start(3), rope.line_start(6));
            editor.select_range(start..end, cx);
        });
        ws.open_editor_menu(
            item.entity_id(),
            gpui_kit::point(px(760.), px(232.)),
            window,
            cx,
        );
    })
}

/// Display layers: `editor-inlay`, type and parameter hints in element.rs; `editor-line-note`, a
/// note after a line; `editor-block`, a block between two lines; `editor-layers-wrap`, all three
/// with soft wrap at 44 columns.
fn layer_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    use glint_editor::{BlockPlacement, BlockProps, Inlay, InlayKind, InlaySide, LineAnnotation};
    use gpui_kit::{IntoElement as _, ParentElement as _, Styled as _, div, px};

    let files = || {
        let f = open_files.clone();
        step(move |ws, window, cx| f(ws, window, cx))
    };
    let wrap_on = || {
        step(|_, _, cx| {
            glint_base::config::set_user_settings_text(
                r#"{ "editor.wordWrap": "wordWrapColumn", "editor.wordWrapColumn": 44 }"#,
                cx,
            )
        })
    };
    let rest = || step(|_, _, _| {});
    // The editor view of element.rs and its text.
    fn with_editor(
        ws: &Workspace,
        cx: &mut gpui_kit::Context<Workspace>,
        f: impl FnOnce(&mut glint_editor::Editor, &str, &mut gpui_kit::Context<glint_editor::Editor>),
    ) {
        let Some(item) = ws.active_editor(cx) else {
            eprintln!("layer scenes: no editor");
            return;
        };
        let editor = item.read(cx).editor().clone();
        let rope = editor.read(cx).document().read(cx).text().clone();
        let text = glint_text::RopeExt::text_in(&rope, 0..rope.len());
        editor.update(cx, |e, cx| f(e, &text, cx));
    }
    fn after(text: &str, needle: &str) -> Option<usize> {
        text.find(needle).map(|i| i + needle.len())
    }
    let hints = || {
        step(|ws, _, cx| {
            with_editor(ws, cx, |e, text, cx| {
                let mut inlays = Vec::new();
                for (name, ty) in [
                    ("let line_height", ": f32"),
                    ("let first", ": usize"),
                    ("let count", ": usize"),
                    ("let glide", ": f32"),
                    ("let origin", ": Point<Pixels>"),
                ] {
                    if let Some(at) = after(text, name) {
                        inlays.push(Inlay::hint(at, InlaySide::After, ty));
                    }
                }
                if let Some(at) = after(text, "ease_out_cubic(") {
                    inlays.push(Inlay::hint(at, InlaySide::Before, "t: "));
                }
                e.replace_inlays(InlayKind("hint"), inlays, cx);
            })
        })
    };
    let note = || {
        step(|ws, _, cx| {
            with_editor(ws, cx, |e, text, cx| {
                let row = text[..after(text, "let glide").unwrap_or(0)]
                    .matches('\n')
                    .count();
                // The second note is long enough to be cut at the view's edge with "…".
                let long_row = text[..after(text, "let line_height").unwrap_or(0)]
                    .matches('\n')
                    .count();
                e.set_line_annotations(
                    vec![
                        LineAnnotation::new(
                            long_row,
                            "Grace Hopper, 2 weeks ago • Editor: rows in view come from the \
                             scroll offset and the line height, rounded down for the first \
                             and up for the count, with one spare row below",
                        ),
                        LineAnnotation::new(
                            row,
                            "Ada Lovelace, 3 days ago • Editor: the caret glides",
                        ),
                    ],
                    cx,
                );
            })
        })
    };
    // A block under the line that has `needle` (on screen in every scene).
    let block = |needle: &'static str| {
        step(move |ws, _, cx| {
            with_editor(ws, cx, |e, text, cx| {
                let row = text[..after(text, needle).unwrap_or(0)]
                    .matches('\n')
                    .count();
                e.insert_block(
                    BlockProps {
                        row,
                        placement: BlockPlacement::Below,
                        height: 2,
                        render: std::rc::Rc::new(|_, cx| {
                            let theme = glint_theme::theme(cx);
                            div()
                                .size_full()
                                .py(px(3.))
                                .pr(px(16.))
                                .child(
                                    div()
                                        .h_full()
                                        .px(px(10.))
                                        .flex()
                                        .items_center()
                                        .rounded(px(6.))
                                        .border_1()
                                        .border_color(theme.border.strong)
                                        .bg(theme.surface.selected)
                                        .text_color(theme.text.muted)
                                        .text_sm()
                                        .child(
                                            "Agent: the eased origin is the same for every caret \
                                             of one frame; compute it once.",
                                        ),
                                )
                                .into_any_element()
                        }),
                    },
                    cx,
                );
            })
        })
    };
    let caret = || {
        step(|ws, window, cx| {
            if let Some(editor) = ws.active_editor(cx) {
                let editor = editor.read(cx).editor().clone();
                editor.update(cx, |e, cx| e.go_to(18, 25, cx));
            }
            ws.focus_editor(window, cx);
        })
    };
    vec![
        scene(
            "editor-inlay",
            vec![files(), caret(), hints(), rest(), rest()],
        ),
        scene(
            "editor-line-note",
            vec![files(), caret(), note(), rest(), rest()],
        ),
        scene(
            "editor-block",
            vec![files(), caret(), block("let origin"), rest(), rest()],
        ),
        scene(
            "editor-layers-wrap",
            vec![
                wrap_on(),
                files(),
                caret(),
                rest(),
                rest(),
                // After the wrap setting has settled, so the editor it reaches is the one
                // drawn.
                hints(),
                note(),
                block("let count"),
                rest(),
                rest(),
            ],
        ),
    ]
}

/// A line's problem at its end: `editor-inline-diagnostics` has an error, a warning, and a long
/// message cut at the editor's edge; `-wrap` the same with soft wrap on.
fn inline_diagnostics_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    let files = || {
        let f = open_files.clone();
        step(move |ws, window, cx| f(ws, window, cx))
    };
    let settings = |text: &'static str| {
        step(move |_, _, cx| glint_base::config::set_user_settings_text(text, cx))
    };
    let problems = || {
        step(|ws, window, cx| {
            let Some(item) = ws.active_editor(cx) else {
                eprintln!("inline diagnostics scenes: no editor");
                return;
            };
            let editor = item.read(cx).editor().clone();
            let doc = editor.read(cx).document().clone();
            doc.update(cx, |doc, cx| {
                use glint_text::RopeExt as _;
                let rope = doc.text().clone();
                // A word in the middle of `row`.
                let on = |row: usize| {
                    let start = rope.first_non_whitespace(row.min(rope.line_count() - 1));
                    start..(start + 4).min(rope.line_end(row.min(rope.line_count() - 1)))
                };
                let said = |range, severity, message: &str, source: &str, code: &str| {
                    glint_editor::Diagnostic::new(
                        range,
                        severity,
                        format!("{message} {source}({code})"),
                    )
                    .with_detail(
                        glint_editor::DiagnosticDetail::plain(message)
                            .source(source.to_string())
                            .code(code.to_string()),
                    )
                };
                doc.set_diagnostics(
                    vec![
                        said(
                            on(6),
                            glint_editor::Severity::Error,
                            "mismatched types: expected `Pixels`, found `f32`",
                            "rustc",
                            "E0308",
                        ),
                        said(
                            on(9),
                            glint_editor::Severity::Warning,
                            "unused variable: `glide`",
                            "rustc",
                            "unused_variables",
                        ),
                        said(
                            on(12),
                            glint_editor::Severity::Info,
                            "this function has too many arguments (9/7): consider grouping \
                             the ones that travel together into a struct, or splitting the \
                             function so that each part takes only what it needs to do its \
                             job, which also makes it easier to test",
                            "clippy",
                            "too_many_arguments",
                        ),
                    ],
                    cx,
                )
            });
            editor.update(cx, |e, cx| e.go_to(1, 1, cx));
            ws.focus_editor(window, cx);
        })
    };
    let rest = || step(|_, _, _| {});
    vec![
        scene(
            "editor-inline-diagnostics",
            vec![
                settings(r#"{ "errorLens.enabled": true }"#),
                files(),
                problems(),
                rest(),
                rest(),
            ],
        ),
        scene(
            "editor-inline-diagnostics-wrap",
            vec![
                // Wrapped at a narrow column, so the problem rows wrap: the note follows
                // a wrapped line's last screen row.
                settings(
                    r#"{ "errorLens.enabled": true, "editor.wordWrap": "wordWrapColumn",
                         "editor.wordWrapColumn": 24 }"#,
                ),
                files(),
                problems(),
                rest(),
                rest(),
            ],
        ),
    ]
}

/// Git blame: `editor-blame-line`, the note after the caret's line; `editor-blame-hover`, its card
/// under the pointer; `editor-blame-info-bar`, the info bar's item (on by default) with its card.
fn blame_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    let files = || {
        let f = open_files.clone();
        step(move |ws, window, cx| f(ws, window, cx))
    };
    let note_on = || {
        step(|_, _, cx| {
            glint_base::config::set_user_settings_text(
                r#"{ "git.blame.editorDecoration.enabled": true }"#,
                cx,
            )
        })
    };
    // The caret on a committed line of element.rs, at rest.
    let caret = || {
        step(|ws, window, cx| {
            if let Some(editor) = ws.active_editor(cx) {
                let editor = editor.read(cx).editor().clone();
                editor.update(cx, |e, cx| e.go_to(12, 5, cx));
            }
            ws.focus_editor(window, cx);
        })
    };
    let rest = || step(|_, _, _| {});
    // Git answers on a real thread, which the scene's clock does not move: wait for it.
    let wait_for_git = || {
        step(|_, _, _| {
            std::thread::sleep(std::time::Duration::from_millis(400));
        })
    };
    let point_at =
        |find: fn(&Workspace, &mut Window, &App) -> Option<gpui_kit::Point<gpui_kit::Pixels>>| {
            step(move |ws, window, cx| {
                use gpui_kit::{Modifiers, MouseMoveEvent, PlatformInput};
                let Some(position) = find(ws, window, cx) else {
                    eprintln!("blame scenes: nothing to point at");
                    return;
                };
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        pressed_button: None,
                        modifiers: Modifiers::default(),
                    }),
                    cx,
                );
            })
        };
    let on_note = |ws: &Workspace, _: &mut Window, cx: &App| {
        let editor = ws.active_editor(cx)?;
        let editor = editor.read(cx).editor().read(cx);
        let (_, bounds) = editor.annotation_bounds().first()?;
        Some(gpui_kit::point(
            bounds.left() + gpui_kit::px(40.),
            bounds.center().y,
        ))
    };
    let on_item = |_: &Workspace, window: &mut Window, _: &App| {
        use gpui_kit::test::TestWindowExt as _;
        Some(window.try_find("info-blame-card")?.bounds().center())
    };
    vec![
        scene(
            "editor-blame-line",
            vec![note_on(), files(), caret(), rest(), rest()],
        ),
        scene(
            "editor-blame-hover",
            vec![
                note_on(),
                files(),
                caret(),
                rest(),
                wait_for_git(),
                wait_for_git(),
                rest(),
                point_at(on_note),
                // The card shows after a moment, then reads the whole message.
                rest(),
                rest(),
                rest(),
            ],
        ),
        scene(
            "editor-blame-info-bar",
            vec![
                files(),
                caret(),
                rest(),
                wait_for_git(),
                wait_for_git(),
                wait_for_git(),
                rest(),
                point_at(on_item),
                rest(),
                rest(),
                rest(),
            ],
        ),
    ]
}

/// Links in code, found by Glint with no language server. A TypeScript file: ⌘ held over the
/// `@/lib/api` alias, that path in the link colour and underlined, the other imports plain
/// (`links-cmd-hover`); the pointer resting on it, the card naming the file it opens (`links-card`,
/// `win-links-card` with Ctrl). A CSS file whose `@import` and `url()` paths are underlined before
/// ⌘ is held (`links-css`).
fn link_scenes() -> Vec<Scene> {
    const APP: &str = "import { useState } from \"react\";\nimport { fetchItems } from \"@/lib/api\";\nimport { Button } from \"./components/button\";\nimport \"./styles/app.css\";\n\n// Docs: https://tryglint.dev/docs/links\nexport function App() {\n  const [items, setItems] = useState<string[]>([]);\n  fetchItems().then(setItems);\n  return <Button>{items.length}</Button>;\n}\n";
    const CSS: &str = "@import \"./base.css\";\n\n.app {\n  min-height: 100vh;\n  background: url(\"../../assets/grid.svg\");\n  color: var(--foreground);\n}\n";
    /// Writes the little web project and opens `open` in it.
    fn setup(open: &'static str) -> Step {
        step(move |ws, window, cx| {
            let Some(root) = ws.root(cx) else { return };
            let web = root.join("web");
            for (rel, text) in [
                (
                    "tsconfig.json",
                    "{\n  \"compilerOptions\": { \"jsx\": \"react-jsx\", \"paths\": { \"@/*\": [\"./src/*\"] } }\n}\n",
                ),
                ("src/app.tsx", APP),
                (
                    "src/lib/api.ts",
                    "export async function fetchItems(): Promise<string[]> {\n  return [];\n}\n",
                ),
                (
                    "src/components/button.tsx",
                    "export function Button(props: { children: unknown }) {\n  return <button>{props.children}</button>;\n}\n",
                ),
                ("src/styles/app.css", CSS),
                ("src/styles/base.css", ":root { --foreground: #fafafa; }\n"),
                (
                    "assets/grid.svg",
                    "<svg xmlns=\"http://www.w3.org/2000/svg\"/>\n",
                ),
                (
                    "node_modules/react/package.json",
                    "{ \"name\": \"react\", \"types\": \"index.d.ts\" }\n",
                ),
                (
                    "node_modules/react/index.d.ts",
                    "export declare function useState<T>(value: T): [T, (value: T) => void];\n",
                ),
            ] {
                let path = web.join(rel);
                if let Some(folder) = path.parent() {
                    std::fs::create_dir_all(folder).ok();
                }
                std::fs::write(path, text).ok();
            }
            ws.open_path(&web.join(open), OpenMode::Permanent, None, window, cx);
        })
    }
    /// Runs `then` on the active editor with the offset of the middle of `needle`.
    fn at(
        needle: &'static str,
        then: fn(&mut glint_editor::Editor, usize, &mut gpui_kit::Context<glint_editor::Editor>),
    ) -> Step {
        step(move |ws, _, cx| {
            let Some(item) = ws.active_editor(cx) else {
                return;
            };
            let editor = item.read(cx).editor().clone();
            editor.update(cx, |e, cx| {
                let text = e.document().read(cx).text().to_string();
                if let Some(found) = text.find(needle) {
                    then(e, found + needle.len() / 2, cx);
                }
            });
        })
    }
    let wait = |ms: u64| step(move |_, _, _| std::thread::sleep(Duration::from_millis(ms)));
    let card = || {
        vec![
            setup("src/app.tsx"),
            wait(400),
            step(|_, _, _| {}),
            at("@/lib/api", |e, offset, cx| e.hover_at(offset, cx)),
            wait(300),
            step(|_, _, _| {}),
        ]
    };
    vec![
        Scene {
            fresh: true,
            ..scene(
                "links-cmd-hover",
                vec![
                    setup("src/app.tsx"),
                    wait(400),
                    step(|_, _, _| {}),
                    at("@/lib/api", |e, offset, cx| {
                        e.hold_link_modifier_at(offset, cx)
                    }),
                    wait(100),
                    step(|_, _, _| {}),
                ],
            )
        },
        Scene {
            fresh: true,
            ..scene(
                "links-css",
                vec![
                    setup("src/styles/app.css"),
                    wait(400),
                    step(|_, _, _| {}),
                    wait(100),
                    step(|_, _, _| {}),
                ],
            )
        },
        Scene {
            fresh: true,
            ..scene("links-card", card())
        },
        on(
            Platform::Windows,
            Scene {
                fresh: true,
                ..scene("win-links-card", card())
            },
        ),
    ]
}
