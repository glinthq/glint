//! Extensions: the view, their pages, Glint's own and the code they run.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use glint_app::workspace::Workspace;
use glint_base::item::OpenMode;
use glint_base::tools::Dock;
use glint_pickers::popup::PopupMode;
use glint_theme::Platform;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, Context, Window};

use crate::demo::Demo;
use crate::scene::{Scene, Step, StepFn, click, files, focus_editor, on, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    // Only on Windows and Linux.
    "extensions-command",
    "extensions-page",
    "extensions-window-openvsx",
    "extensions-window-installed",
    "extensions-view",
    "extensions-view-openvsx",
    "extensions-view-searching",
    "extensions-view-suggestions",
    "extensions-view-narrow",
    "extensions-view-installing",
    "extensions-page-glint",
    "extensions-page-openvsx",
    "extensions-page-installed",
    "extensions-glint-installed",
    "title-server-downloading",
];

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let open_files = &demo.open_files;
    let mut scenes = vec![
        // The extensions Glint sees (those of this machine the scene shows).
        scene(
            "extensions-window-installed",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    glint_base::extensions::set_extensions(shown_extensions(), cx);
                    ws.open_extensions_picker("@installed ", window, cx)
                }),
                step(|_, _, _| {}),
            ],
        ),
        // Open VSX's most downloaded themes, kept from an earlier answer: the
        // rows on the first frame, no "Searching…".
        scene(
            "extensions-window-openvsx",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    machine_extensions(cx);
                    kept_open_vsx(cx);
                    ws.open_extensions_picker("@openvsx ", window, cx)
                }),
                step(|_, _, _| {}),
            ],
        ),
    ];

    scenes.extend(glint_extension_scenes(open_files));
    scenes.extend(extension_code_scenes(open_files));
    scenes
}

/// Open VSX for the Open VSX scene: its most downloaded themes as kept from
/// an earlier answer (fresh, so nothing is asked), and a stand-in that never
/// answers, so no scene asks the network and a broken cache shows in the
/// picture as "Open VSX did not answer".
fn kept_open_vsx(cx: &mut App) {
    use glint_extensions::openvsx::{Answer, Listing};
    let listings: Vec<Listing> = [
        (
            "PKief",
            "material-icon-theme",
            "Material Icon Theme",
            "Material Design Icons for Visual Studio Code",
            6_979_847,
        ),
        (
            "vscode-icons-team",
            "vscode-icons",
            "vscode-icons",
            "Icons for Visual Studio Code",
            1_612_310,
        ),
        (
            "zhuangtongfa",
            "material-theme",
            "One Dark Pro",
            "Atom's iconic One Dark theme for Visual Studio Code",
            1_104_772,
        ),
        (
            "Catppuccin",
            "catppuccin-vsc",
            "Catppuccin for VSCode",
            "Soothing pastel theme for VSCode",
            605_056,
        ),
        (
            "dracula-theme",
            "theme-dracula",
            "Dracula Theme Official",
            "The official Dracula Theme: a dark theme for many editors",
            476_948,
        ),
        (
            "GitHub",
            "github-vscode-theme",
            "GitHub Theme",
            "GitHub theme for VS Code",
            452_330,
        ),
        (
            "sdras",
            "night-owl",
            "Night Owl",
            "A VS Code theme for the night owls out there",
            301_117,
        ),
        (
            "enkia",
            "tokyo-night",
            "Tokyo Night",
            "A clean dark theme that celebrates the lights of Tokyo at night",
            288_460,
        ),
    ]
    .into_iter()
    .map(
        |(namespace, name, display_name, description, downloads)| Listing {
            namespace: namespace.into(),
            name: name.into(),
            version: "1.0.0".into(),
            display_name: display_name.into(),
            description: description.into(),
            downloads,
        },
    )
    .collect();
    cx.set_global(glint_extensions_ui::extensions_picker::SearchOverride(
        Arc::new(|_: &str| Err(anyhow::anyhow!("the scenes ask no network"))),
    ));
    glint_extensions_ui::open_vsx::keep(
        "",
        Answer {
            listings,
            asked: glint_extensions::store::Time::now(),
        },
        cx,
    );
}

/// Open VSX's answer to `text`, as if asked just now.
fn kept_search(text: &str, cx: &mut App) {
    use glint_extensions::openvsx::{Answer, Listing};
    let listings = [
        (
            "PKief",
            "material-icon-theme",
            "Material Icon Theme",
            6_979_847,
        ),
        ("zhuangtongfa", "material-theme", "One Dark Pro", 1_104_772),
        ("enkia", "tokyo-night", "Tokyo Night", 288_460),
    ]
    .into_iter()
    .map(|(namespace, name, display_name, downloads)| Listing {
        namespace: namespace.into(),
        name: name.into(),
        version: "1.0.0".into(),
        display_name: display_name.into(),
        description: "A theme for Visual Studio Code".into(),
        downloads,
    })
    .collect();
    glint_extensions_ui::open_vsx::keep(
        text,
        Answer {
            listings,
            asked: glint_extensions::store::Time::now(),
        },
        cx,
    );
}

/// The extensions the extension scenes show: Dracula, GitHub's themes and
/// Material Icon Theme, as installed in VS Code or Cursor on this machine
/// (none where they are not). Only these, whatever else is installed.
pub(crate) fn machine_extensions(cx: &mut App) {
    const SHOWN: [&str; 3] = [
        "dracula-theme.theme-dracula",
        "github.github-vscode-theme",
        "pkief.material-icon-theme",
    ];
    let others = dirs::home_dir()
        .map(|home| glint_extensions::other_editors(&home))
        .unwrap_or_default();
    let list = glint_extensions::scan(None, &others)
        .into_iter()
        .filter(|extension| SHOWN.contains(&extension.manifest.id.as_str()))
        .collect();
    glint_base::extensions::set_extensions(list, cx);
}

/// The Installed tab's Glint Extensions group (TypeScript from the store selected, with what it may
/// do and where it lives; a theme linked from an author's folder; snippets disabled), on each
/// system; and the title bar while a server's program downloads. Which page a scene opens.
#[derive(Clone, Copy)]
enum PageOf {
    Glint,
    OpenVsx,
    Installed,
}

/// A README of every kind of thing a page draws: a heading, text, a link,
/// code, and an image that is not https, which is not loaded.
const SCENE_README: &str = "# Material Icon Theme\n\nIcons for your files, as in [Material Design](https://m3.material.io).\n\n![preview](images/preview.png)\n\n## Use it\n\n```json\n{ \"workbench.iconTheme\": \"material-icon-theme\" }\n```\n\n- Folders by name\n- Files by extension\n";

/// Opens the page of `of`, with the panels closed.
// glint-shot draws screenshots for review, not the app: the scene writes its README first.
#[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
fn extension_page_scene(
    ws: &mut Workspace,
    of: PageOf,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    use glint_extensions_ui::extensions_picker::ExtensionRef;
    use glint_tabs::items::extension_page::{Documents, DocumentsOverride};
    for dock in [Dock::Left, Dock::Bottom, Dock::Right] {
        if ws.panel_geometry()[dock.index()].open {
            ws.toggle_dock(dock, window, cx);
        }
    }
    cx.set_global(DocumentsOverride(Arc::new(|_: &str, _: &str| {
        Ok(Documents {
            readme: Some(SCENE_README.into()),
            changelog: None,
            ..Documents::default()
        })
    })));
    let extension = match of {
        PageOf::Glint => ExtensionRef::Glint("typescript".into()),
        PageOf::OpenVsx => ExtensionRef::OpenVsx(glint_extensions::openvsx::Listing {
            namespace: "PKief".into(),
            name: "material-icon-theme".into(),
            version: "5.2.0".into(),
            display_name: "Material Icon Theme".into(),
            description: "Material Design Icons for Visual Studio Code".into(),
            downloads: 6_979_847,
        }),
        PageOf::Installed => {
            let dir = glint_platform::temp::run_dir("glint-shot-extension-page");
            std::fs::create_dir_all(&dir).ok();
            let readme = SCENE_README.replace("Material Icon Theme", "GitHub Theme");
            std::fs::write(dir.join("README.md"), readme).ok();
            let mut shown = shown_extensions();
            for extension in &mut shown {
                extension.dir = dir.clone();
            }
            glint_base::extensions::set_extensions(shown, cx);
            ExtensionRef::Installed {
                source: glint_extensions::Source::VsCode,
                id: "acme.github-theme".into(),
            }
        }
    };
    ws.open_extension_page(extension, false, window, cx);
}

/// The store the view's and page's scenes show, whatever ran before them:
/// looked at just now, so nothing is asked.
fn scene_store(cx: &mut App) {
    use glint_extensions::store::stand_in::StoreStandIn;
    use glint_extensions::store::{Lookup, State, Time};
    use glint_extensions_ui::extensions_store as shop;

    const TYPESCRIPT: &str = include_str!(
        "../../../glint-extensions/tests/fixtures/glint/typescript/glint-extension.json"
    );
    let theme = |id: &str, name: &str, description: &str| {
        format!(
            r#"{{ "id": "{id}", "name": "{name}", "version": "1.4.0", "publisher": "glint",
                 "description": "{description}", "license": "MIT", "glint": ">=0.5.0",
                 "repository": "https://github.com/glinthq/{id}",
                 "contributes": {{ "themes": [{{ "label": "{name}", "uiTheme": "vs-dark", "path": "a.json" }}] }} }}"#
        )
    };
    let Ok(store) = StoreStandIn::start() else {
        return;
    };
    store.set_clock(Time::parse("2026-12-01T10:00:00Z").unwrap_or(Time(0)));
    for text in [
        TYPESCRIPT.to_string(),
        theme("borealis", "Borealis", "Cold colors for long evenings."),
        theme("quartz", "Quartz", "A light theme with soft contrast."),
    ] {
        if store
            .publish(&[("glint-extension.json", text.as_bytes())])
            .is_err()
        {
            return;
        }
    }
    let store = Box::leak(Box::new(store));
    glint_extensions_ui::dev_tools::preview(true, cx);
    shop::use_store(store.store(), cx);
    let now = cx.background_executor().now();
    let state = shop::state(cx);
    state.lookup = Some(Lookup {
        index: Some(store.fresh_index()),
        state: State::Fresh,
    });
    state.looked_at = Some(now);
    state.installing.clear();
    state.waiting.clear();
    shop::changed(cx);
}

/// The Extensions view in the left panel with `text` in its field; `narrow`: the panel at its 200px
/// minimum.
pub(crate) fn show_extensions_view(
    ws: &mut Workspace,
    text: &str,
    narrow: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    for dock in [Dock::Bottom, Dock::Right] {
        if ws.panel_geometry()[dock.index()].open {
            ws.toggle_dock(dock, window, cx);
        }
    }
    ws.show_extensions(Some(text), window, cx);
    ws.set_dock_size(Dock::Left, if narrow { 200. } else { 340. }, cx);
}

/// VS Code's kind of extensions for the Extensions tab's scenes, whatever this
/// machine has installed: one of Glint's own folder, two of other editors.
fn shown_extensions() -> Vec<glint_extensions::Extension> {
    use glint_extensions::{Extension, Manifest, Source};
    [
        ("dracula", "Dracula Theme", Source::Glint, true, "A dark theme for many editors"),
        ("github-theme", "GitHub Theme", Source::VsCode, true, "GitHub's themes"),
        ("python", "Python", Source::Cursor, false, "Python language support"),
    ]
    .into_iter()
    .filter_map(|(id, name, source, themed, description)| {
        let gives = if themed {
            format!(
                r#""contributes": {{ "themes": [{{ "label": "{name}", "uiTheme": "vs-dark", "path": "./a.json" }}] }}"#
            )
        } else {
            r#""main": "./main.js""#.to_string()
        };
        let manifest = Manifest::parse(
            Path::new("ext"),
            &format!(
                r#"{{ "publisher": "acme", "name": "{id}", "displayName": "{name}", "description": "{description}", "version": "2.4.1", {gives} }}"#
            ),
            None,
        )
        .ok()?;
        Some(Extension {
            manifest,
            dir: PathBuf::from("ext"),
            source,
        })
    })
    .collect()
}

/// What an extension's code shows: its commands in ⇧⌘P, its question, its pick list, its failure
/// and its settings. The extension is the tests' probe under another name, and it really runs.
fn extension_code_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    const MANIFEST: &str = r#"{
        "id": "probe", "name": "Word Tools", "version": "0.1.0", "publisher": "lena",
        "description": "Counts words and shouts them.", "license": "MIT",
        "repository": "https://github.com/lena/word-tools", "glint": ">=0.5.0",
        "code": { "wasm": "extension.wasm", "api": "0.1" },
        "permissions": { "files": ["project"] },
        "contributes": {
            "commands": [
                { "id": "probe.edit", "title": "Shout Selection", "category": "Words",
                  "l10n": { "ru": { "title": "Выделенное заглавными", "category": "Слова" } } },
                { "id": "probe.fail", "title": "Count Words in Project" }
            ],
            "configuration": {
                "probe.style": { "type": "string", "enum": ["std", "compact"], "default": "std",
                                 "description": "How the count is written." },
                "probe.width": { "type": "integer", "minimum": 40, "default": 80,
                                 "description": "The longest line, in characters." },
                "probe.onSave": { "type": "boolean", "default": false,
                                  "description": "Whether words are counted on every save." }
            }
        }
    }"#;
    /// Installs it, as a linked folder.
    fn install() -> Step {
        step(|ws, window, cx| {
            glint_app::app::track_workspace(&cx.entity(), window, cx);
            // Its commands run only in a trusted folder.
            ws.trust_workspace(cx);
            ws.notifications_mut().clear();
            let dir = glint_platform::temp::run_dir("glint-shot-022");
            let folder = dir.join("word-tools");
            let made = std::fs::create_dir_all(&folder)
                .and_then(|()| std::fs::write(folder.join("glint-extension.json"), MANIFEST))
                .and_then(|()| {
                    std::fs::write(
                        folder.join("extension.wasm"),
                        include_bytes!("../../../glint-extension-host/tests/fixtures/probe.wasm"),
                    )
                });
            let root = dir.join("extensions");
            let host = glint_base::extensions::host();
            match made {
                Ok(()) => {
                    if let Err(error) = glint_extensions::glint::link_folder(&folder, &root, &host)
                    {
                        println!("extension-code: {error}");
                    }
                }
                Err(error) => println!("extension-code: {error}"),
            }
            glint_base::extensions::set_glint_extensions_dir(root, cx);
        })
    }
    /// Its code runs on a thread of its own: the app hears it between these steps.
    fn wait() -> Vec<Step> {
        (0..40)
            .map(|_| step(|_, _, _| std::thread::sleep(Duration::from_millis(25))))
            .collect()
    }
    fn run(id: &'static str) -> Step {
        step(move |ws, window, cx| {
            focus_editor(ws, window, cx);
            ws.run_command(id, window, cx)
        })
    }
    let files = {
        let open_files = open_files.clone();
        step(move |ws, window, cx| open_files(ws, window, cx))
    };
    let shot = |name: &'static str, steps: Vec<Step>| {
        let mut all = vec![files.clone(), install()];
        all.extend(steps);
        // The scenes share the demo project's documents: nothing stays edited.
        Scene {
            fresh: true,
            ..scene(name, all)
        }
    };
    let asked = |then: Vec<Step>| {
        let mut steps = vec![run("probe.edit")];
        steps.extend(wait());
        steps.extend(then);
        steps
    };
    let palette =
        || step(|ws, window, cx| ws.toggle_popup(PopupMode::Actions, "words", window, cx));
    // Its button: the pick list follows.
    let mut picked = vec![step(|ws, window, cx| {
        let asked = ws.notifications().toasts().last().map(|toast| toast.id);
        match asked.and_then(|id| window.try_find(("toast-action", id))) {
            // The button acts on the workspace, which this step holds.
            Some(button) => {
                let at = button.bounds().center();
                window.defer(cx, move |window, cx| click(window, at, cx));
            }
            None => println!("extension-code: it asked nothing"),
        }
    })];
    picked.extend(wait());
    // Few steps: each moves the clock, and the toast goes after some seconds.
    let failed = vec![
        run("probe.fail"),
        step(|_, _, _| std::thread::sleep(Duration::from_secs(2))),
        step(|_, _, _| {}),
    ];
    vec![
        shot("extension-code-palette", vec![palette()]),
        Scene {
            locale: glint_l10n::Locale::Ru,
            ..shot(
                "ru-extension-code-palette",
                vec![step(|ws, window, cx| {
                    ws.toggle_popup(PopupMode::Actions, "слов", window, cx)
                })],
            )
        },
        shot("extension-code-question", asked(Vec::new())),
        shot("extension-code-pick", asked(picked)),
        shot("extension-code-failed", failed),
        shot(
            "extension-code-settings",
            vec![
                step(|ws, window, cx| ws.open_settings(window, cx)),
                step(|ws, window, cx| {
                    for item in ws.items_of::<glint_tabs::items::tools::SettingsItem>(cx) {
                        let view = item.read(cx).view().clone();
                        view.update(cx, |view, cx| view.set_search("probe", window, cx));
                    }
                }),
            ],
        ),
    ]
}

fn glint_extension_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    use glint_base::extensions::{self, Disabled};
    use glint_extensions::glint::Manifest;
    use glint_extensions::glint::installed::{Installed, Listed, Origin, Record};

    /// The extensions the Installed tab shows.
    fn listed() -> Vec<Listed> {
        let host = extensions::host();
        let manifest = |dir: &str, text: &str| Manifest::parse(Path::new(dir), text, &host).ok();
        let small = |id: &str,
                     name: &str,
                     publisher: &str,
                     description: &str,
                     contributes: &str| {
            manifest(
                "/extensions",
                &format!(
                    r#"{{ "id": "{id}", "name": "{name}", "version": "1.4.0", "publisher": "{publisher}",
                         "description": "{description}", "license": "MIT",
                         "repository": "https://github.com/{publisher}/{id}", "glint": ">=0.5.0",
                         "contributes": {contributes} }}"#
                ),
            )
        };
        let entries = [
            (
                manifest(
                    "/extensions/typescript/1.0.0",
                    include_str!(
                        "../../../glint-extensions/tests/fixtures/glint/typescript/glint-extension.json"
                    ),
                ),
                Origin::Store,
            ),
            (
                small(
                    "dusk",
                    "Dusk Themes",
                    "lena",
                    "Two quiet dark themes for long evenings.",
                    r#"{ "themes": [{ "label": "Dusk", "uiTheme": "vs-dark", "path": "themes/dusk.json" },
                                    { "label": "Dusk Soft", "uiTheme": "vs-dark", "path": "themes/dusk-soft.json" }] }"#,
                ),
                Origin::Folder("/Users/lena/code/dusk-themes".into()),
            ),
            (
                small(
                    "rust-snippets",
                    "Rust Snippets",
                    "glint",
                    "Snippets for tests, traits and error types.",
                    r#"{ "snippets": [{ "language": "rust", "path": "snippets/rust.json" }] }"#,
                ),
                Origin::Store,
            ),
        ];
        entries
            .into_iter()
            .filter_map(|(manifest, origin)| {
                let manifest = manifest?;
                Some(Listed {
                    record: Record {
                        id: manifest.id.clone(),
                        version: manifest.version.clone(),
                        origin: origin.clone(),
                        accepted: Vec::new(),
                        earlier: false,
                    },
                    extension: Ok(Installed {
                        dir: PathBuf::from("/extensions").join(&manifest.id),
                        downloads: PathBuf::from("/extensions")
                            .join(&manifest.id)
                            .join("downloads"),
                        manifest,
                        origin,
                        earlier: false,
                    }),
                })
            })
            .collect()
    }

    let installed = |name: &'static str, platform: Platform| {
        let open = open_files.clone();
        on(
            platform,
            scene(
                name,
                vec![
                    step(move |ws, window, cx| open(ws, window, cx)),
                    step(|ws, window, cx| {
                        extensions::set_glint_extensions(
                            listed(),
                            Disabled {
                                user: vec!["rust-snippets".into()],
                                project: Vec::new(),
                            },
                            cx,
                        );
                        ws.open_extensions_picker("@installed ", window, cx);
                    }),
                    step(|_, _, _| {}),
                ],
            ),
        )
    };

    // The title bar while TypeScript 7.0.2 downloads: a stand-in npm on this
    // machine holds the download half-way.
    let mut downloading = vec![step(|ws, window, cx| {
        use glint_extensions::glint::stand_in::GlintStandIn;
        use glint_extensions::tools::stand_in::Checksum;
        use glint_lsp::fake::{FakeLauncher, FakeOptions};
        let (Some(root), Some(system)) = (ws.root(cx), glint_extensions::glint::System::native())
        else {
            return;
        };
        let Ok(registry) = GlintStandIn::start() else {
            return;
        };
        // It serves the held download for as long as the scene is drawn.
        let registry: &'static GlintStandIn = Box::leak(Box::new(registry));
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let program: Vec<u8> = (0..9_270_373)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state.to_le_bytes()[0]
            })
            .collect();
        let package = format!(
            "@typescript/typescript-{}-{}",
            system.npm_os(),
            system.npm_cpu()
        );
        let tsc = if system.platform.is_windows() {
            "lib/tsc.exe"
        } else {
            "lib/tsc"
        };
        if registry
            .publish_npm(&package, "7.0.2", &[(tsc, &program)], Checksum::Right)
            .is_err()
        {
            return;
        }
        registry.hold_downloads();
        // A folder for each run of the scene: the dark run's download is
        // still held, and its folder taken, when the light run starts.
        static RUNS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let run = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = glint_platform::temp::run_dir(&format!("glint-shot-extensions-{run}"));
        std::fs::remove_dir_all(&dir).ok();
        let source = dir.join("typescript");
        std::fs::create_dir_all(&source).ok();
        std::fs::write(
            source.join("glint-extension.json"),
            include_str!(
                "../../../glint-extensions/tests/fixtures/glint/typescript/glint-extension.json"
            ),
        )
        .ok();
        let extensions_dir = dir.join("extensions");
        if glint_extensions::glint::link_folder(&source, &extensions_dir, &extensions::host())
            .is_err()
        {
            return;
        }
        cx.set_global(extensions::ExtensionSources(registry.sources()));
        extensions::set_glint_extensions_dir(extensions_dir, cx);
        let file = root.join("src").join("caret.ts");
        std::fs::create_dir_all(file.parent().unwrap_or(&root)).ok();
        std::fs::write(
            &file,
            "export function glide(from: number, to: number, t: number): number {\n  return from + (to - from) * t;\n}\n",
        ).ok();
        glint_base::persistence::trust_folder(&root).ok();
        let mut launcher = FakeLauncher::new(FakeOptions::default());
        launcher.search_path = Some(std::ffi::OsString::new());
        ws.lsp_unattended(Some(Arc::new(launcher)), cx);
        ws.open_path(&file, OpenMode::Permanent, None, window, cx);
    })];
    // The download's first half takes a moment: the steps let the app run
    // until the title bar shows it.
    downloading.extend((0..250).map(|_| {
        step(|ws, _, _| {
            if ws.lsp_activity().is_none() {
                std::thread::sleep(Duration::from_millis(20));
            }
        })
    }));

    // The Extensions view with `text` in its field; `narrow`: the left panel at its minimum.
    let view = |name: &'static str, platform: Platform, text: &'static str, narrow: bool| {
        let open = open_files.clone();
        on(
            platform,
            scene(
                name,
                vec![
                    step(move |ws, window, cx| open(ws, window, cx)),
                    step(move |ws, window, cx| {
                        // Told from inside the window, so its title bar hears
                        // that another scene's install is over.
                        scene_store(cx);
                        extensions::set_glint_extensions(
                            listed(),
                            Disabled {
                                user: vec!["rust-snippets".into()],
                                project: Vec::new(),
                            },
                            cx,
                        );
                        glint_base::extensions::set_extensions(shown_extensions(), cx);
                        kept_open_vsx(cx);
                        if text == "theme" {
                            kept_search(text, cx);
                        }
                        show_extensions_view(ws, text, narrow, window, cx);
                    }),
                    step(|_, _, _| {}),
                    step(|_, _, _| {}),
                ],
            ),
        )
    };

    // An extension's page, the panel closed.
    let page = |name: &'static str, platform: Platform, of: PageOf| {
        let open = open_files.clone();
        let mut shot = on(
            platform,
            scene(
                name,
                vec![
                    step(move |ws, window, cx| open(ws, window, cx)),
                    step(move |ws, window, cx| {
                        scene_store(cx);
                        extensions::set_glint_extensions(listed(), Disabled::default(), cx);
                        extension_page_scene(ws, of, window, cx);
                    }),
                    step(|_, _, _| {}),
                    step(|ws, _, cx| {
                        // The README, where the extension has one.
                        for page in ws.extension_pages(cx) {
                            page.update(cx, |page, cx| {
                                if !matches!(
                                    page.extension(),
                                    glint_extensions_ui::extensions_picker::ExtensionRef::Glint(_)
                                ) {
                                    page.set_tab(
                                        glint_tabs::items::extension_page::PageTab::Readme,
                                        cx,
                                    );
                                }
                            });
                        }
                    }),
                    step(|_, _, _| {}),
                    step(|_, _, _| {}),
                ],
            ),
        );
        shot.width = 1216.;
        shot
    };

    let command = |name: &'static str, platform: Platform| {
        let open = open_files.clone();
        on(
            platform,
            scene(
                name,
                vec![
                    step(move |ws, window, cx| open(ws, window, cx)),
                    step(|ws, window, cx| {
                        ws.toggle_popup(PopupMode::Actions, "show extension", window, cx)
                    }),
                    step(|_, _, _| {}),
                ],
            ),
        )
    };

    vec![
        view("extensions-view", Platform::Mac, "", false),
        view("win-extensions-view", Platform::Windows, "", false),
        view("linux-extensions-view", Platform::Linux, "", false),
        // The view's commands in ⇧⌘P, with their keys off the Mac.
        command("win-extensions-command", Platform::Windows),
        command("linux-extensions-command", Platform::Linux),
        view("extensions-view-openvsx", Platform::Mac, "@openvsx ", false),
        view("extensions-view-searching", Platform::Mac, "theme", false),
        view("extensions-view-suggestions", Platform::Mac, "@", false),
        view("extensions-view-narrow", Platform::Mac, "", true),
        // An Open VSX install under way: its row says so, with no button.
        {
            let mut shot = view(
                "extensions-view-installing",
                Platform::Mac,
                "@openvsx ",
                false,
            );
            shot.steps.push(step(|_, _, cx| {
                cx.default_global::<glint_extensions_ui::extensions_picker::OpenVsxInstalls>()
                    .0
                    .insert("pkief.material-icon-theme".into());
            }));
            shot.steps.push(step(|_, _, _| {}));
            shot
        },
        page("extensions-page-glint", Platform::Mac, PageOf::Glint),
        page("extensions-page-openvsx", Platform::Mac, PageOf::OpenVsx),
        page(
            "extensions-page-installed",
            Platform::Mac,
            PageOf::Installed,
        ),
        page("win-extensions-page", Platform::Windows, PageOf::Glint),
        page("linux-extensions-page", Platform::Linux, PageOf::Glint),
        installed("extensions-glint-installed", Platform::Mac),
        installed("win-extensions-glint-installed", Platform::Windows),
        installed("linux-extensions-glint-installed", Platform::Linux),
        // A copy of the demo project of its own: the file it writes shows up
        // in no other scene.
        Scene {
            fresh: true,
            ..scene("title-server-downloading", downloading)
        },
    ]
}
