//! The extension store: installing, updates, ratings and reviews.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use glint_app::workspace::Workspace;
use glint_base::item::OpenMode;
use glint_theme::Platform;
use gpui_kit::{Context, Window};

use super::extensions::show_extensions_view;
use crate::demo::Demo;
use crate::scene::{Scene, StepFn, on, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "extensions-view-updates",
    "extensions-view-updates-narrow",
    "extensions-view-offline",
    "extensions-view-store",
    "extensions-view-store-installing",
    "extensions-store",
    "extensions-store-installing",
    "extensions-store-update-permission",
    "extensions-store-offline",
    "extensions-store-expired",
    "extensions-store-reviews",
    "extensions-store-review-editor",
    "extensions-store-reviews-cannot-rate",
    "extensions-store-reviews-sign-in",
    "extensions-store-reviews-signed-out",
    "extensions-store-reviews-report",
    "extensions-store-tools",
    "extensions-store-tools-node",
    "notification-install-typescript",
];

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let open_files = &demo.open_files;
    store_scenes(open_files)
}

/// What a Glint tab scene shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StoreShot {
    /// A fresh index; TypeScript installed and selected.
    Fresh,
    /// TypeScript installing, half-way.
    Installing,
    /// TypeScript 1.1.0 waits: it asks for more.
    UpdatePermission,
    /// The store could not be reached; the index kept is shown.
    Offline,
    /// The index is past its expiry: browsing only.
    Expired,
    /// Show Tools: Ruff of an earlier Glint (its update waits) selected,
    /// Prettier installed, Biome installing.
    Tools,
    /// Prettier selected on a machine without Node.js.
    ToolsNode,
    /// The view with `@store`, as `Fresh`.
    ViewStore,
    /// The view with `@updates`, TypeScript's waiting.
    ViewUpdates,
    /// The same with the panel at its 200px minimum.
    ViewUpdatesNarrow,
    /// The view with `@store`, the store not reached.
    ViewOffline,
    /// The view while TypeScript installs: Stop, not as the main button.
    ViewInstalling,
}

/// Installs and ratings of the store scenes' extensions.
fn store_stats() -> std::collections::BTreeMap<String, glint_extensions::store::reviews::Stats> {
    use glint_extensions::store::reviews::{Rating, Stats};
    [
        ("typescript", 12_345, 4.6, 128),
        ("python", 1_250_000, 4.7, 31),
        ("prettier", 8_200, 4.8, 64),
        // Too few ratings for stars in a list.
        ("dusk", 940, 4.5, 2),
        ("biome", 940, 4.5, 2),
    ]
    .map(|(id, installs, average, count)| {
        let rating = Some(Rating { average, count });
        (id.to_string(), Stats { installs, rating })
    })
    .into()
}

/// What a scene of the store's reviews does once they are read.
type ReviewsStep = fn(&mut Workspace, &mut Window, &mut Context<Workspace>);

/// The reviews in the scenes: who, how many stars, what they say.
const REVIEWS: &[(&str, u64, &str)] = &[
    ("early-bird", 5, ""),
    (
        "short-answer",
        2,
        "It took a while to start on a large project.",
    ),
    (
        "monorepo-fan",
        5,
        "Finds every package of the workspace by itself, and go to definition crosses them. The \
         download is small for what it does.",
    ),
    ("tsx-writer", 4, "Good. Rename could be quicker."),
];

/// The Glint tab of the Extensions window, from a stand-in store on this machine, the tools among
/// it (the registry's own manifests), and the offer to install TypeScript.
fn store_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    use glint_base::extensions::{self, Disabled};
    use glint_extensions::glint::installed::{Installed, Listed, Origin, Record};
    use glint_extensions::glint::{Manifest, System};
    use glint_extensions::store::stand_in::StoreStandIn;
    use glint_extensions::store::{Lookup, State, Time};
    use glint_extensions_ui::extensions_store as shop;

    const TYPESCRIPT: &str = include_str!(
        "../../../glint-extensions/tests/fixtures/glint/typescript/glint-extension.json"
    );

    /// An extension of the scenes' store.
    fn manifest(
        id: &str,
        name: &str,
        version: &str,
        publisher: &str,
        glint: &str,
        description: &str,
        extra: &str,
    ) -> String {
        let repository = if publisher == "glint" {
            "https://github.com/glinthq/extensions".to_string()
        } else {
            format!("https://github.com/{publisher}/{id}")
        };
        format!(
            r#"{{ "id": "{id}", "name": "{name}", "version": "{version}", "publisher": "{publisher}",
                 "description": "{description}", "license": "MIT",
                 "repository": "{repository}", "glint": "{glint}"{extra} }}"#
        )
    }

    /// The TypeScript extension at `version`; from 1.1.0 it also downloads
    /// tsgo-lint from GitHub (a new permission).
    fn typescript(version: &str) -> String {
        let text = TYPESCRIPT.replace(
            r#""version": "1.0.0""#,
            &format!(r#""version": "{version}""#),
        );
        if version == "1.0.0" {
            return text;
        }
        let assets: Vec<String> = System::ALL
            .iter()
            .map(|system| {
                format!(
                    r#""{}": {{ "file": "tsgo-lint-{}.tar.gz", "sha256": "{}", "program": "tsgo-lint" }}"#,
                    system.name(),
                    system.rust_target(),
                    "5".repeat(64)
                )
            })
            .collect();
        text.replacen(
            r#""downloads": {"#,
            &format!(
                r#""downloads": {{
    "lint": {{ "github": "glinthq/tsgo-lint", "tag": "0.4.1", "assets": {{ {} }} }},"#,
                assets.join(", ")
            ),
            1,
        )
    }

    /// A stand-in store that publishes the scenes' extensions, signed as of
    /// `published`; with TypeScript `typescript_version`.
    fn store(published: Time, typescript_version: &str) -> Option<&'static StoreStandIn> {
        let store = StoreStandIn::start().ok()?;
        store.set_clock(published);
        let sized: Vec<(&str, &str, u64)> = System::ALL
            .iter()
            .flat_map(|system| {
                [
                    ("tsc", system.name(), 9_270_373),
                    ("lint", system.name(), 2_140_000),
                ]
            })
            .collect();
        let entries = [
            typescript(typescript_version),
            manifest(
                "rust-snippets",
                "Rust Snippets",
                "1.4.0",
                "glint",
                ">=0.5.0",
                "Snippets for tests, traits and error types.",
                r#", "contributes": { "snippets": [{ "language": "rust", "path": "snippets/rust.json" }] }"#,
            ),
            manifest(
                "python",
                "Python",
                "1.0.0",
                "glint",
                ">=0.8.0",
                "Completions, problems and go to definition for Python, with ty.",
                "",
            ),
            manifest(
                "dusk",
                "Dusk Themes",
                "1.4.0",
                "lena",
                ">=0.5.0",
                "Two quiet dark themes for long evenings.",
                r#", "contributes": { "themes": [{ "label": "Dusk", "uiTheme": "vs-dark", "path": "themes/dusk.json" }, { "label": "Dusk Soft", "uiTheme": "vs-dark", "path": "themes/dusk-soft.json" }] }"#,
            ),
            manifest(
                "zls",
                "Zig Language Server",
                "0.3.0",
                "ziglings",
                ">=0.5.0",
                "Completions and problems for Zig, with zls.",
                &format!(
                    r#", "contributes": {{ "languageServers": [{{ "id": "zls", "name": "zls", "languages": ["zig"], "download": {{ "from": "zls", "args": [] }} }}] }},
                       "downloads": {{ "zls": {{ "github": "zigtools/zls", "tag": "0.15.0", "assets": {{ "windows-x86_64": {{ "file": "zls-x86_64-windows.zip", "sha256": "{}", "program": "zls.exe" }} }} }} }}"#,
                    "7".repeat(64)
                ),
            ),
        ];
        for (ix, text) in entries.iter().enumerate() {
            // Only TypeScript downloads something here.
            let sizes: &[(&str, &str, u64)] = if ix == 0 { &sized } else { &[] };
            store
                .publish_sized(&[("glint-extension.json", text.as_bytes())], sizes)
                .ok()?;
        }
        Some(Box::leak(Box::new(store)))
    }

    /// The extensions installed in the scenes: TypeScript 1.0.0 and Rust
    /// Snippets from the store, the permissions of 1.0.0 accepted.
    fn listed() -> Vec<Listed> {
        let host = extensions::host();
        let parse = |text: &str| Manifest::parse(Path::new("/extensions"), text, &host).ok();
        let snippets = manifest(
            "rust-snippets",
            "Rust Snippets",
            "1.4.0",
            "glint",
            ">=0.5.0",
            "Snippets for tests, traits and error types.",
            r#", "contributes": { "snippets": [{ "language": "rust", "path": "snippets/rust.json" }] }"#,
        );
        [parse(TYPESCRIPT), parse(&snippets)]
            .into_iter()
            .flatten()
            .map(|manifest| {
                let accepted = System::native()
                    .map(|system| {
                        glint_extensions::glint::permissions::sentences(
                            &manifest,
                            system,
                            &host,
                            &|_| None,
                        )
                        .into_iter()
                        .map(|sentence| sentence.identity)
                        .collect()
                    })
                    .unwrap_or_default();
                Listed {
                    record: Record {
                        id: manifest.id.clone(),
                        version: manifest.version.clone(),
                        origin: Origin::Store,
                        accepted,
                        earlier: false,
                    },
                    extension: Ok(Installed {
                        dir: PathBuf::from("/extensions").join(&manifest.id),
                        downloads: PathBuf::from("/extensions")
                            .join(&manifest.id)
                            .join("downloads"),
                        manifest,
                        origin: Origin::Store,
                        earlier: false,
                    }),
                }
            })
            .collect()
    }

    /// The registry's tool extensions.
    const TOOLS: [(&str, &str); 3] = [
        (
            "prettier",
            include_str!(
                "../../../../infra/extensions-registry/glint/prettier/glint-extension.json"
            ),
        ),
        (
            "biome",
            include_str!("../../../../infra/extensions-registry/glint/biome/glint-extension.json"),
        ),
        (
            "ruff",
            include_str!("../../../../infra/extensions-registry/glint/ruff/glint-extension.json"),
        ),
    ];

    /// A stand-in store with the tool extensions and TypeScript.
    fn tool_store(published: Time) -> Option<&'static StoreStandIn> {
        let store = StoreStandIn::start().ok()?;
        store.set_clock(published);
        let bytes = [
            ("prettier", 3_304_604),
            ("biome", 32_700_917),
            ("ruff", 9_496_139),
        ];
        for (id, text) in TOOLS {
            let size = bytes.iter().find(|(name, _)| *name == id)?.1;
            let sizes: Vec<(&str, &str, u64)> = System::ALL
                .iter()
                .map(|system| (id, system.name(), size))
                .collect();
            store
                .publish_sized(&[("glint-extension.json", text.as_bytes())], &sizes)
                .ok()?;
        }
        store
            .publish(&[("glint-extension.json", TYPESCRIPT.as_bytes())])
            .ok()?;
        Some(Box::leak(Box::new(store)))
    }

    /// The tool `id` installed at `version`; `earlier`: by Glint 0.5 or 0.6.
    fn installed_tool(id: &str, version: &str, earlier: bool) -> Option<Listed> {
        let host = extensions::host();
        let text = TOOLS.iter().find(|(name, _)| *name == id)?.1;
        let manifest = Manifest::parse(Path::new("/extensions"), text, &host).ok()?;
        let accepted = glint_extensions::glint::permissions::sentences(
            &manifest,
            System::native()?,
            &host,
            &|_| None,
        )
        .into_iter()
        .map(|sentence| sentence.identity)
        .collect();
        let mut manifest = manifest;
        manifest.version = version.to_string();
        Some(Listed {
            record: Record {
                id: id.into(),
                version: version.into(),
                origin: Origin::Store,
                accepted,
                earlier,
            },
            extension: Ok(Installed {
                dir: PathBuf::from("/extensions").join(id),
                downloads: PathBuf::from("/extensions").join(id).join("downloads"),
                manifest,
                origin: Origin::Store,
                earlier,
            }),
        })
    }

    let shot = |name: &'static str, platform: Platform, kind: StoreShot| {
        let open = open_files.clone();
        on(
            platform,
            scene(
                name,
                vec![
                    step(move |ws, window, cx| open(ws, window, cx)),
                    step(move |ws, window, cx| {
                        // Node.js is what the scene says, never looked for.
                        glint_extensions_ui::dev_tools::preview(kind != StoreShot::ToolsNode, cx);
                        let december = Time::parse("2026-12-01T10:00:00Z").unwrap_or(Time(0));
                        let october = Time::parse("2026-10-01T10:00:00Z").unwrap_or(Time(0));
                        let (published, typescript_version) = match kind {
                            StoreShot::Expired => (october, "1.0.0"),
                            StoreShot::UpdatePermission
                            | StoreShot::ViewUpdates
                            | StoreShot::ViewUpdatesNarrow => (december, "1.1.0"),
                            _ => (december, "1.0.0"),
                        };
                        let tools = matches!(kind, StoreShot::Tools | StoreShot::ToolsNode);
                        let found = if tools {
                            tool_store(published)
                        } else {
                            store(published, typescript_version)
                        };
                        let Some(store) = found else {
                            return;
                        };
                        let mut installed = listed();
                        if kind == StoreShot::Tools {
                            installed = [
                                installed_tool("prettier", "1.0.0", false),
                                installed_tool("ruff", "0.17.6", true),
                            ]
                            .into_iter()
                            .flatten()
                            .collect();
                        }
                        if kind == StoreShot::ToolsNode {
                            installed = Vec::new();
                        }
                        if matches!(kind, StoreShot::Installing | StoreShot::ViewInstalling) {
                            installed.retain(|listed| listed.record.id != "typescript");
                        }
                        // What the person accepted of the Ruff that is installed:
                        // its waiting update asks for nothing new.
                        let ruff_accepted = installed
                            .iter()
                            .find(|listed| listed.record.id == "ruff")
                            .map(|listed| listed.record.accepted.clone())
                            .unwrap_or_default();
                        extensions::set_glint_extensions(installed, Disabled::default(), cx);
                        shop::use_store(store.store(), cx);
                        let now = cx.background_executor().now();
                        let state = shop::state(cx);
                        state.lookup = Some(Lookup {
                            index: Some(store.fresh_index()),
                            state: match kind {
                                StoreShot::Offline | StoreShot::ViewOffline => State::Offline(
                                    "extensions.tryglint.dev did not answer in time".into(),
                                ),
                                StoreShot::Expired => State::Expired,
                                _ => State::Fresh,
                            },
                        });
                        state.looked_at = Some(now);
                        state.stats_at = Some(now);
                        state.stats = Some(Arc::new(store_stats()));
                        state.installing.clear();
                        state.waiting.clear();
                        if matches!(kind, StoreShot::Installing | StoreShot::ViewInstalling) {
                            state.installing.insert(
                                "typescript".into(),
                                shop::Installing {
                                    name: "TypeScript and JavaScript".into(),
                                    title: "TypeScript".into(),
                                    received: 3_200_000,
                                    total: 9_272_583,
                                    progress: Arc::new(std::sync::Mutex::new((
                                        3_200_000, 9_272_583,
                                    ))),
                                    cancel: Default::default(),
                                    serial: 0,
                                    asked: true,
                                },
                            );
                        }
                        if matches!(
                            kind,
                            StoreShot::UpdatePermission
                                | StoreShot::ViewUpdates
                                | StoreShot::ViewUpdatesNarrow
                        ) && let Some(index) =
                            state.lookup.as_ref().and_then(|l| l.index.clone())
                            && let Some(system) = System::native()
                        {
                            let host = extensions::host();
                            if let glint_extensions::store::Choice::Install { version, manifest } =
                                index.choose("typescript", &host, system)
                            {
                                let accepted: Vec<String> = listed()
                                    .into_iter()
                                    .find(|listed| listed.record.id == "typescript")
                                    .map(|listed| listed.record.accepted)
                                    .unwrap_or_default();
                                let size_of = |name: &str| version.download_size(name, system);
                                let said = glint_extensions::glint::permissions::sentences(
                                    &manifest, system, &host, &size_of,
                                );
                                let new = glint_extensions::store::permissions::new_sentences(
                                    &accepted, &said,
                                )
                                .into_iter()
                                .cloned()
                                .collect();
                                state.waiting.insert(
                                    "typescript".into(),
                                    shop::Waiting {
                                        to: version.version.clone(),
                                        new,
                                        accepted,
                                    },
                                );
                            }
                        }
                        if kind == StoreShot::Tools {
                            state.installing.insert(
                                "biome".into(),
                                shop::Installing {
                                    name: "Biome".into(),
                                    title: "Biome".into(),
                                    received: 13_002_342,
                                    total: 32_700_917,
                                    progress: Arc::new(std::sync::Mutex::new((
                                        13_002_342, 32_700_917,
                                    ))),
                                    cancel: Default::default(),
                                    serial: 0,
                                    asked: true,
                                },
                            );
                            state.waiting.insert(
                                "ruff".into(),
                                shop::Waiting {
                                    to: "1.0.0".into(),
                                    new: Vec::new(),
                                    accepted: ruff_accepted,
                                },
                            );
                        }
                        shop::changed(cx);
                        use glint_extensions::tools::Tool;
                        match kind {
                            // The Extensions window, as these scenes have always shown it; Show
                            // Tools opens the tab.
                            StoreShot::Tools => {
                                ws.show_store_in_window(Some(Tool::Ruff.id()), window, cx);
                                ws.check_node(cx);
                            }
                            StoreShot::ToolsNode => {
                                ws.show_store_in_window(Some(Tool::Prettier.id()), window, cx);
                                ws.check_node(cx);
                            }
                            StoreShot::ViewUpdates | StoreShot::ViewUpdatesNarrow => {
                                let narrow = kind == StoreShot::ViewUpdatesNarrow;
                                show_extensions_view(ws, "@updates ", narrow, window, cx)
                            }
                            StoreShot::ViewStore
                            | StoreShot::ViewOffline
                            | StoreShot::ViewInstalling => {
                                show_extensions_view(ws, "@store ", false, window, cx)
                            }
                            _ => ws.show_store_in_window(Some("typescript"), window, cx),
                        }
                    }),
                    step(|_, _, _| {}),
                ],
            ),
        )
    };

    // The offer, where a TSX file opened and no TypeScript server was found.
    let offer = Scene {
        // A copy of the demo project of its own: the file it writes shows up
        // in no other scene.
        fresh: true,
        ..scene(
            "notification-install-typescript",
            vec![
                step(|ws, window, cx| {
                    let Some(root) = ws.root(cx) else {
                        return;
                    };
                    let file = root.join("site").join("components").join("Button.tsx");
                    std::fs::create_dir_all(file.parent().unwrap_or(&root)).ok();
                    std::fs::write(
                        &file,
                        "type Props = { label: string; onPress: () => void };\n\nexport function Button({ label, onPress }: Props) {\n  return (\n    <button className=\"button\" onClick={onPress}>\n      {label}\n    </button>\n  );\n}\n",
                    ).ok();
                    ws.open_path(&file, OpenMode::Permanent, None, window, cx);
                }),
                step(|ws, _, cx| {
                    extensions::set_glint_extensions(Vec::new(), Disabled::default(), cx);
                    ws.offer_extension("typescript", cx);
                }),
                step(|_, _, _| {}),
            ],
        )
    };

    let view = |name: &'static str, kind: StoreShot| {
        let mut shot = shot(name, Platform::Mac, kind);
        shot.steps.push(step(|_, _, _| {}));
        shot
    };

    // A page's reviews, its editor, an account that may not rate, the sign-in.
    let reviews = |name: &'static str, account: Option<(&'static str, u64)>, then: ReviewsStep| {
        let open = open_files.clone();
        scene(
            name,
            vec![
                step(move |ws, window, cx| open(ws, window, cx)),
                step(move |ws, window, cx| {
                    use glint_extensions::store::reviews::Session;
                    let december = Time::parse("2026-12-01T10:00:00Z").unwrap_or(Time(0));
                    let Some(store) = store(december, "1.0.0") else {
                        return;
                    };
                    store.set_installs("typescript", 12_345);
                    for (login, stars, text) in REVIEWS {
                        store.add_review("typescript", login, *stars, text);
                    }
                    extensions::set_glint_extensions(Vec::new(), Disabled::default(), cx);
                    shop::use_store(store.store(), cx);
                    let now = cx.background_executor().now();
                    let state = shop::state(cx);
                    state.lookup = Some(Lookup {
                        index: Some(store.fresh_index()),
                        state: State::Fresh,
                    });
                    state.looked_at = Some(now);
                    state.stats_at = Some(now);
                    // The four reviews of the scene.
                    let mut stats = store_stats();
                    if let Some(typescript) = stats.get_mut("typescript") {
                        typescript.rating = Some(glint_extensions::store::reviews::Rating {
                            average: 4.0,
                            count: 4,
                        });
                    }
                    state.stats = Some(Arc::new(stats));
                    glint_extensions_ui::store_reviews::use_session(
                        account.map(|(login, days)| {
                            store.approve(login, days);
                            Session {
                                login: login.into(),
                                token: format!("session-{login}"),
                            }
                        }),
                        cx,
                    );
                    ws.run_extension_command(
                        "glint.extensions.showReviews",
                        Some("typescript"),
                        None,
                        window,
                        cx,
                    );
                }),
                step(|_, _, _| {}),
                step(then),
                step(|_, _, _| {}),
                step(move |ws, window, cx| {
                    let Some(dialog) = ws.store_dialog().cloned() else {
                        return;
                    };
                    dialog.update(cx, |dialog, cx| {
                        dialog.set_stars(4, cx);
                        dialog.set_text(
                            "Completions are quick, and rename works across the whole project.",
                            window,
                            cx,
                        );
                    });
                }),
                step(|_, _, _| {}),
            ],
        )
    };
    let write: ReviewsStep = |ws, window, cx| {
        ws.run_extension_command(
            "glint.extensions.writeReview",
            Some("typescript"),
            None,
            window,
            cx,
        );
    };
    let sign_in: ReviewsStep = |ws, window, cx| {
        ws.run_extension_command("glint.extensions.signIn", None, None, window, cx);
    };
    let report: ReviewsStep = |ws, window, cx| {
        ws.run_extension_command("glint.extensions.reportReview", Some("2"), None, window, cx);
    };

    vec![
        reviews(
            "extensions-store-reviews",
            Some(("someone", 400)),
            |_, _, _| {},
        ),
        reviews(
            "extensions-store-review-editor",
            Some(("someone", 400)),
            write,
        ),
        reviews(
            "extensions-store-reviews-cannot-rate",
            Some(("someone", 12)),
            |_, _, _| {},
        ),
        reviews("extensions-store-reviews-sign-in", None, sign_in),
        reviews("extensions-store-reviews-signed-out", None, |_, _, _| {}),
        reviews(
            "extensions-store-reviews-report",
            Some(("someone", 400)),
            report,
        ),
        view("extensions-view-store", StoreShot::ViewStore),
        view("extensions-view-updates", StoreShot::ViewUpdates),
        view(
            "extensions-view-updates-narrow",
            StoreShot::ViewUpdatesNarrow,
        ),
        view("extensions-view-offline", StoreShot::ViewOffline),
        view(
            "extensions-view-store-installing",
            StoreShot::ViewInstalling,
        ),
        shot("extensions-store", Platform::Mac, StoreShot::Fresh),
        shot("win-extensions-store", Platform::Windows, StoreShot::Fresh),
        shot("linux-extensions-store", Platform::Linux, StoreShot::Fresh),
        shot(
            "extensions-store-installing",
            Platform::Mac,
            StoreShot::Installing,
        ),
        shot(
            "extensions-store-update-permission",
            Platform::Mac,
            StoreShot::UpdatePermission,
        ),
        shot(
            "extensions-store-offline",
            Platform::Mac,
            StoreShot::Offline,
        ),
        shot(
            "extensions-store-expired",
            Platform::Mac,
            StoreShot::Expired,
        ),
        shot("extensions-store-tools", Platform::Mac, StoreShot::Tools),
        shot(
            "extensions-store-tools-node",
            Platform::Mac,
            StoreShot::ToolsNode,
        ),
        // Where the words differ off the Mac ("this PC"): Windows and Linux.
        shot(
            "win-extensions-store-tools-node",
            Platform::Windows,
            StoreShot::ToolsNode,
        ),
        shot(
            "linux-extensions-store-tools-node",
            Platform::Linux,
            StoreShot::ToolsNode,
        ),
        offer,
    ]
}
