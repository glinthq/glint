//! Language servers and linters, at work in an editor.

use std::sync::Arc;
use std::time::Duration;

use glint_base::item::OpenMode;
use glint_base::tools::ToolId;

use crate::demo::Demo;
use crate::scene::{Scene, Step, focus_editor, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "language-pack",
    "language-pack-picker",
    "language-pack-installed",
    "language-pack-installed-ru",
    "lsp-completion",
    "lsp-hover",
    "lsp-references",
    "lsp-rename",
    "lsp-quick-fix",
    // Their stand-ins are shell scripts, so Windows has neither scene.
    #[cfg(unix)]
    "eslint-quick-fix",
    #[cfg(unix)]
    "ts-errors-hover",
];

/// A small pack local to the scene. Exercises the same installation and language
/// selection paths as a pack from the store, without bundling a grammar in Glint.
fn open_routes() -> Step {
    step(|ws, window, cx| {
        let Some(root) = ws.root(cx) else { return };
        let Some(parent) = root.parent() else { return };
        let source = parent.join("routes-pack");
        let store = parent.join("routes-store");
        let file = root.join("catalog.routes");
        let manifest = r#"{
            "id":"routes-syntax","name":"Routes","description":"Highlights route definitions.",
            "version":"1.0.0","publisher":"sample","license":"MIT",
            "repository":"https://example.com/routes","glint":">=0.13.0",
            "contributes":{"grammars":[{"language":"routes","label":"Routes","scopeName":"source.routes",
            "path":"routes.json","extensions":[".routes"]}]}
        }"#.replace(">=0.13.0",concat!(">=",env!("CARGO_PKG_VERSION")));
        let grammar = r##"{"scopeName":"source.routes","patterns":[
            {"name":"comment.line","match":"#.*"},
            {"name":"keyword.control","match":"\\b(GET|POST|PATCH|DELETE)\\b"},
            {"name":"keyword","match":"\\b(group|timeout|cache|handler)\\b"},
            {"name":"string.quoted.double","begin":"\"","end":"\""},
            {"name":"entity.name.function","match":"[A-Za-z]+\\.[A-Za-z]+"},
            {"name":"constant.numeric","match":"\\b\\d+\\b"}
        ]}"##;
        let text = r#"# Public catalog
group "/catalog" {
    GET "/items" {
        handler items.list
        cache 300
    }

    GET "/items/{id}" {
        handler items.fetch
        cache 60
    }
}

# Inventory
group "/stock" {
    PATCH "/items/{id}" {
        handler stock.adjust
        timeout 15
    }
}
"#;
        let setup = std::fs::create_dir_all(&source)
            .and_then(|()| std::fs::write(source.join("glint-extension.json"), manifest))
            .and_then(|()| std::fs::write(source.join("routes.json"), grammar))
            .and_then(|()| std::fs::write(&file, text))
            .and_then(|()| {
                glint_extensions::glint::link_folder(
                    &source,
                    &store,
                    &glint_base::extensions::host(),
                )
                .map_err(std::io::Error::other)
            });
        if let Err(error) = setup {
            eprintln!("language pack: {error}");
            return;
        }
        glint_base::extensions::set_glint_extensions_dir(store, cx);
        ws.open_path(&file, OpenMode::Permanent, None, window, cx);
    })
}

/// The scenes of this file.
pub(crate) fn scenes(_demo: &Demo) -> Vec<Scene> {
    let mut scenes = vec![
        scene("language-pack", vec![open_routes(), step(focus_editor)]),
        scene(
            "language-pack-picker",
            vec![
                open_routes(),
                step(|ws, window, cx| {
                    ws.open_language_picker(window, cx);
                    if let Some(picker) = ws.language_picker().cloned() {
                        picker.update(cx, |picker, cx| picker.set_query("routes", window, cx));
                    }
                }),
            ],
        ),
    ];
    for (name, locale) in [
        ("language-pack-installed", glint_l10n::Locale::En),
        ("language-pack-installed-ru", glint_l10n::Locale::Ru),
    ] {
        let mut installed = scene(
            name,
            vec![
                step(|ws, window, cx| {
                    let Some(root) = ws.root(cx) else { return };
                    let file = root.join("catalog.ts");
                    if std::fs::write(&file,"export type Item = { id: number; title: string };\n\nexport function find(items: Item[], id: number) {\n  return items.find(item => item.id === id);\n}\n").is_ok() {
                ws.open_path(&file,OpenMode::Permanent,None,window,cx);
            }
                }),
                step(move |ws, _, cx| {
                    ws.notify(
                        glint_extensions_ui::store_install::language_notice(
                            ".ts",
                            "TypeScript and JavaScript",
                            locale,
                        ),
                        cx,
                    );
                }),
            ],
        );
        installed.locale = locale;
        scenes.push(installed);
    }
    // Linters: a JavaScript file of a project that configures ESLint (a
    // stand-in that answers what ESLint would), linted as it opens. The
    // squiggles, the problems chip, Problems, and in the status bar the
    // linter's name and what it says at the caret. (The stand-in is a shell
    // script: Unix only.)
    #[cfg(unix)]
    scenes.push(scene(
        "lint",
        vec![
            step(|ws, window, cx| {
                use std::os::unix::fs::PermissionsExt as _;
                let Some(root) = ws.root(cx) else { return };
                let app = root.join("web/app.js");
                let bin = root.join("node_modules/.bin");
                std::fs::create_dir_all(&bin).ok();
                std::fs::create_dir_all(root.join("web")).ok();
                std::fs::write(root.join("eslint.config.js"), "export default [];\n").ok();
                std::fs::write(
                    &app,
                    "import { render } from \"./render.js\";\n\nlet count = 0\nexport function tick(state) {\n  var next = state.count + 1;\n  if (next == limit) {\n    debugger;\n  }\n  return render(next)\n}\n",
                ).ok();
                let message = |rule: &str, severity: u8, text: &str, line: u32, from: u32, to: u32| {
                    format!(
                        "{{\"ruleId\":\"{rule}\",\"severity\":{severity},\"message\":\"{text}\",\"line\":{line},\"column\":{from},\"endLine\":{line},\"endColumn\":{to}}}"
                    )
                };
                let messages = [
                    message("no-unused-vars", 1, "'count' is assigned a value but never used.", 3, 5, 10),
                    message("no-var", 2, "Unexpected var, use let or const instead.", 5, 3, 6),
                    message("eqeqeq", 2, "Expected '===' and instead saw '=='.", 6, 12, 14),
                    message("no-undef", 2, "'limit' is not defined.", 6, 15, 20),
                    message("no-debugger", 2, "Unexpected 'debugger' statement.", 7, 5, 14),
                ]
                .join(",");
                let script = format!(
                    "#!/bin/sh\ncat > /dev/null\ncat <<'JSON'\n[{{\"messages\":[{messages}]}}]\nJSON\nexit 1\n"
                );
                let eslint = bin.join("eslint");
                std::fs::write(&eslint, script).ok();
                std::fs::set_permissions(&eslint, std::fs::Permissions::from_mode(0o755)).ok();
                glint_base::persistence::trust_folder(&root).ok();
                ws.lint_unattended(cx);
                ws.open_path(&app, OpenMode::Permanent, Some((5, 16)), window, cx);
            }),
            // ESLint runs as a program: give it a moment, then show Problems.
            step(|_, _, _| std::thread::sleep(std::time::Duration::from_millis(700))),
            step(|_, _, _| std::thread::sleep(std::time::Duration::from_millis(300))),
            step(|ws, window, cx| {
                ws.focus_tool(ToolId::Problems, window, cx);
                focus_editor(ws, window, cx);
            }),
            step(|_, _, _| {}),
        ],
    ));
    // ESLint's quick fixes: ⌘. on a line with a fixable prefer-const problem and
    // typescript-eslint's no-explicit-any, whose suggestions are long. No language server: the rows
    // are ESLint's alone, "Fix this …" first and semibold. (A shell-script stand-in: Unix only.)
    #[cfg(unix)]
    scenes.push(scene(
        "eslint-quick-fix",
        vec![
            step(|ws, window, cx| {
                use std::os::unix::fs::PermissionsExt as _;
                let Some(root) = ws.root(cx) else { return };
                let app = root.join("web/tick.ts");
                let bin = root.join("node_modules/.bin");
                std::fs::create_dir_all(&bin).ok();
                std::fs::create_dir_all(root.join("web")).ok();
                std::fs::write(root.join("eslint.config.js"), "export default [];\n").ok();
                let text = "import { render } from \"./render.js\";\n\nlet count: any = 0;\nexport function tick(state: { count: number }) {\n  return render(state.count + count);\n}\n";
                std::fs::write(&app, text).ok();
                let start = text.find("let count").unwrap_or_default();
                let any = text.find("any").unwrap_or_default();
                let column = start - text[..start].rfind('\n').map_or(0, |nl| nl + 1);
                let declaration = "let count: any = 0;";
                let json = format!(
                    concat!(
                        "{{\"results\":[{{\"messages\":[",
                        "{{\"ruleId\":\"prefer-const\",\"severity\":2,\"message\":\"'count' is never reassigned. Use 'const' instead.\",\"line\":3,\"column\":5,\"endLine\":3,\"endColumn\":10,\"fix\":{{\"range\":[{start},{end}],\"text\":\"const count: any = 0;\"}}}},",
                        "{{\"ruleId\":\"@typescript-eslint/no-explicit-any\",\"severity\":1,\"message\":\"Unexpected any. Specify a different type.\",\"line\":3,\"column\":{any_column},\"endLine\":3,\"endColumn\":{any_end},\"suggestions\":[",
                        "{{\"desc\":\"Use `unknown` instead, this will force you to explicitly, and safely assert the type is correct.\",\"fix\":{{\"range\":[{any},{any_to}],\"text\":\"unknown\"}}}},",
                        "{{\"desc\":\"Use `never` instead, this is useful when instantiating generic type parameters that you don't need to know the type of.\",\"fix\":{{\"range\":[{any},{any_to}],\"text\":\"never\"}}}}]}}",
                        "]}}],\"metadata\":{{\"rulesMeta\":{{",
                        "\"prefer-const\":{{\"docs\":{{\"url\":\"https://eslint.org/docs/latest/rules/prefer-const\"}}}},",
                        "\"@typescript-eslint/no-explicit-any\":{{\"docs\":{{\"url\":\"https://typescript-eslint.io/rules/no-explicit-any\"}}}}}}}}}}"
                    ),
                    start = start,
                    end = start + declaration.len(),
                    any = any,
                    any_to = any + 3,
                    any_column = any - start + column + 1,
                    any_end = any - start + column + 4,
                );
                // Its answer beside it, out of the project's tree.
                std::fs::write(bin.join("eslint-out.json"), json).ok();
                let script =
                    "#!/bin/sh\ncat > /dev/null\ncat \"$(dirname \"$0\")/eslint-out.json\"\nexit 1\n";
                let eslint = bin.join("eslint");
                std::fs::write(&eslint, script).ok();
                std::fs::set_permissions(&eslint, std::fs::Permissions::from_mode(0o755)).ok();
                glint_base::persistence::trust_folder(&root).ok();
                ws.lint_unattended(cx);
                ws.open_path(&app, OpenMode::Permanent, Some((2, 6)), window, cx);
            }),
            // ESLint runs as a program: give it a moment, then ⌘. at `count`.
            step(|_, _, _| std::thread::sleep(std::time::Duration::from_millis(700))),
            step(|_, _, _| std::thread::sleep(std::time::Duration::from_millis(300))),
            step(|ws, window, cx| {
                focus_editor(ws, window, cx);
                window.dispatch_action(Box::new(glint_editor::actions::QuickFix), cx);
            }),
            step(|_, _, _| std::thread::sleep(std::time::Duration::from_millis(400))),
            step(|_, _, _| {}),
        ],
    ));
    // TypeScript's problems in the hover card. A project's own `tsc` (a stand-in that prints what a
    // real tsc 6.0.3 printed, recorded in glint-lint's fixtures) reports a TS2345 chain and a
    // TS2322 about a long type it cut short, and ESLint (a stand-in) an unused name, all at the
    // call's argument; the pointer rests there. The chain is indented, types are code, who says it
    // is muted with the code a link. (The stand-ins are shell scripts: Unix only.)
    #[cfg(unix)]
    scenes.push(scene(
        "ts-errors-hover",
        vec![
            step(|ws, window, cx| {
                use std::os::unix::fs::PermissionsExt as _;
                let Some(root) = ws.root(cx) else { return };
                let project = root.join("types");
                let bin = project.join("node_modules/.bin");
                std::fs::create_dir_all(&bin).ok();
                std::fs::create_dir_all(project.join("src")).ok();
                std::fs::write(project.join("tsconfig.json"), "{ \"include\": [\"src\"] }\n").ok();
                std::fs::write(project.join("eslint.config.js"), "export default [];\n").ok();
                let app = project.join("src/app.ts");
                std::fs::write(
                    &app,
                    "declare function takes(cb: (value: string, index: number) => Promise<void>): void;\n\
                     declare const big: { a1: string; a2: string };\n\
                     \n\
                     takes((value: number) => value);\n\
                     const n: number = big;\n",
                ).ok();
                // tsc's recorded TS2345 and long TS2322, placed on the call's argument.
                let recorded = include_str!("../../../glint-lint/tests/fixtures/typescript/tsc-6.0.3.txt");
                let mut printed = String::new();
                let mut keep = false;
                for line in recorded.lines() {
                    if !line.starts_with(' ') {
                        keep = line.starts_with("src/errors.ts(10,7)")
                            || line.starts_with("src/errors.ts(21,7)");
                        if keep {
                            let message = line.split_once("): ").map_or(line, |(_, rest)| rest);
                            printed.push_str(&format!("src/app.ts(4,7): {message}\n"));
                        }
                    } else if keep {
                        printed.push_str(line);
                        printed.push('\n');
                    }
                }
                let tsc = bin.join("tsc");
                std::fs::write(
                    &tsc,
                    format!("#!/bin/sh\ncat <<'TSC'\n{printed}TSC\nexit 2\n"),
                ).ok();
                let eslint = bin.join("eslint");
                std::fs::write(
                    &eslint,
                    "#!/bin/sh\ncat > /dev/null\ncat <<'JSON'\n[{\"messages\":[{\"ruleId\":\"@typescript-eslint/no-unused-vars\",\"severity\":1,\"message\":\"'value' is defined but never used.\",\"line\":4,\"column\":7,\"endLine\":4,\"endColumn\":8}]}]\nJSON\nexit 1\n",
                ).ok();
                for program in [&tsc, &eslint] {
                    std::fs::set_permissions(program, std::fs::Permissions::from_mode(0o755)).ok();
                }
                glint_base::persistence::trust_folder(&root).ok();
                ws.lint_unattended(cx);
                ws.open_path(&app, OpenMode::Permanent, Some((3, 6)), window, cx);
            }),
            // The linters run as programs: give them a moment.
            step(|_, _, _| std::thread::sleep(Duration::from_millis(700))),
            step(|_, _, _| std::thread::sleep(Duration::from_millis(300))),
            step(|ws, _, cx| {
                let Some(item) = ws.active_editor(cx) else {
                    return;
                };
                let editor = item.read(cx).editor().clone();
                editor.update(cx, |e, cx| {
                    let text = e.document().read(cx).text().to_string();
                    if let Some(at) = text.find("takes((") {
                        e.hover_at(at + "takes(".len(), cx);
                    }
                });
            }),
            step(|_, _, _| {}),
        ],
    ));
    // Language servers: a Rust file served by the in-process stand-in server
    // (glint_lsp::fake), as the FleetEdit mockup draws it. `lsp-completion`:
    // "ea" typed, the list filtered, the selected item's documentation under
    // it. `lsp-hover`: the pointer rested on `ease_out_cubic`. Both show the
    // server's warning on the FIXME line (squiggle, problems chip).
    scenes.push(scene(
        "lsp-completion",
        vec![
            lsp_scene_setup(),
            step(|_, _, _| std::thread::sleep(Duration::from_millis(400))),
            lsp_type("e"),
            step(|_, _, _| std::thread::sleep(Duration::from_millis(150))),
            lsp_type("a"),
            step(|_, _, _| std::thread::sleep(Duration::from_millis(300))),
            step(|_, _, _| std::thread::sleep(Duration::from_millis(200))),
            step(|_, _, _| {}),
        ],
    ));
    scenes.push(scene(
        "lsp-hover",
        vec![
            lsp_scene_setup(),
            step(|_, _, _| std::thread::sleep(Duration::from_millis(400))),
            step(|ws, _, cx| {
                let Some(item) = ws.active_editor(cx) else {
                    return;
                };
                let editor = item.read(cx).editor().clone();
                editor.update(cx, |e, cx| {
                    let text = e.document().read(cx).text().to_string();
                    if let Some(at) = text.find("ease_out_cubic(") {
                        e.hover_at(at + 3, cx);
                    }
                });
            }),
            step(|_, _, _| std::thread::sleep(Duration::from_millis(300))),
            step(|_, _, _| {}),
        ],
    ));
    // The lightbulb on the FIXME line (the caret there), and ⌘. on it: the
    // stand-in server's code actions, the preferred quick fix first.
    for (name, open_list) in [("lsp-lightbulb", false), ("lsp-quick-fix", true)] {
        scenes.push(scene(
            name,
            vec![
                lsp_scene_setup(),
                step(|_, _, _| std::thread::sleep(Duration::from_millis(500))),
                step(move |ws, window, cx| {
                    let Some(item) = ws.active_editor(cx) else {
                        return;
                    };
                    let editor = item.read(cx).editor().clone();
                    editor.update(cx, |e, cx| {
                        let text = e.document().read(cx).text().to_string();
                        if let Some(at) = text.find("FIXME") {
                            e.set_selections(glint_text::SelectionSet::cursor(at + 2), cx);
                            e.focus(window, cx);
                        }
                    });
                    if open_list {
                        window.dispatch_action(Box::new(glint_editor::actions::QuickFix), cx);
                    }
                }),
                step(|_, _, _| std::thread::sleep(Duration::from_millis(400))),
                step(|_, _, _| {}),
            ],
        ));
    }
    // Rename (F2): the box under `Caret`, its name selected.
    scenes.push(scene(
        "lsp-rename",
        vec![
            lsp_scene_setup(),
            step(|_, _, _| std::thread::sleep(Duration::from_millis(400))),
            step(|ws, window, cx| {
                let Some(item) = ws.active_editor(cx) else {
                    return;
                };
                let editor = item.read(cx).editor().clone();
                editor.update(cx, |e, cx| {
                    let text = e.document().read(cx).text().to_string();
                    if let Some(at) = text.find("struct Caret") {
                        let at = at + "struct ".len();
                        e.set_selections(glint_text::SelectionSet::cursor(at + 2), cx);
                        e.show_rename(at..at + "Caret".len(), "Caret", window, cx);
                    }
                });
            }),
            step(|_, _, _| {}),
        ],
    ));
    // References (⇧F12) to `Caret`: by file, the code around the first.
    scenes.push(scene(
        "lsp-references",
        vec![
            lsp_scene_setup(),
            step(|_, _, _| std::thread::sleep(Duration::from_millis(400))),
            step(|ws, window, cx| {
                let Some(item) = ws.active_editor(cx) else {
                    return;
                };
                let editor = item.read(cx).editor().clone();
                editor.update(cx, |e, cx| {
                    let text = e.document().read(cx).text().to_string();
                    if let Some(at) = text.find("impl Caret") {
                        let at = at + "impl ".len() + 1;
                        e.set_selections(glint_text::SelectionSet::cursor(at), cx);
                        e.focus(window, cx);
                    }
                });
                window.dispatch_action(Box::new(glint_editor::actions::GoToReferences), cx);
            }),
            step(|_, _, _| std::thread::sleep(Duration::from_millis(500))),
            step(|_, _, _| {}),
        ],
    ));
    scenes
}

/// The source of the language-server scenes (the FleetEdit mockup's).
const LSP_SOURCE: &str = "use glint_theme::motion::*;\n\npub struct Caret {\n    pub from: Point,\n    pub to: Point,\n    pub started: Instant,\n}\n\nimpl Caret {\n    pub fn position(&self) -> Point {\n        let t = \n        // FIXME: glide again after a resize\n        self.from.lerp(self.to, ease_out_cubic(t))\n    }\n}\n";

/// Writes the language-server scenes' file, trusts the folder, runs the
/// stand-in server for it and opens it with the caret after `let t = `.
fn lsp_scene_setup() -> Step {
    step(|ws, window, cx| {
        use glint_lsp::fake::{FakeCompletion, FakeLauncher, FakeOptions};
        let Some(root) = ws.root(cx) else { return };
        let file = root.join("crates/glint-editor/src/caret.rs");
        std::fs::write(&file, LSP_SOURCE).ok();
        glint_base::persistence::trust_folder(&root).ok();
        let options = FakeOptions {
            name: "rust-analyzer".into(),
            completions: vec![
                FakeCompletion::new("ease_out_cubic", 3, "(t: f32) -> f32", "Smooth deceleration toward the end: a fast start, a soft stop.\n\n`glint_theme::motion`"),
                FakeCompletion::new("ease_in_out", 3, "(t: f32) -> f32", "Slow at both ends, fastest in the middle."),
                FakeCompletion::new("EaseCurve", 22, "glint_theme::motion", "A cubic-bezier easing curve."),
                FakeCompletion::new("EASE_DURATION", 21, "Duration", "How long a caret glide lasts: 60 ms."),
                FakeCompletion::new("elapsed", 2, "fn(&self) -> Duration", "The time since `started`."),
                FakeCompletion::new("else", 14, "", ""),
            ],
            hovers: vec![(
                "ease_out_cubic".into(),
                "```rust\nglint_theme::motion\n\npub fn ease_out_cubic(t: f32) -> f32\n```\n\n---\n\nSmooth deceleration toward the end: a fast start, a soft stop. `t` runs from `0.0` to `1.0`.\n\nUsed by the caret glide and the smooth scroll.".into(),
            )],
            ..FakeOptions::default()
        };
        // FIXME is the stand-in's warning.
        ws.lsp_unattended(Some(Arc::new(FakeLauncher::new(options))), cx);
        ws.open_path(&file, OpenMode::Permanent, Some((10, 16)), window, cx);
    })
}

/// Types `text` in the active editor, as the keyboard would.
fn lsp_type(text: &'static str) -> Step {
    step(move |ws, _, cx| {
        let Some(item) = ws.active_editor(cx) else {
            return;
        };
        let editor = item.read(cx).editor().clone();
        editor.update(cx, |e, cx| e.handle_text_input(text, cx));
    })
}
