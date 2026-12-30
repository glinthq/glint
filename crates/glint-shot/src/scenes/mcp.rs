//! MCP servers: connectors, the registry, signing in and the settings page.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::extensions::show_extensions_view;
use crate::demo::Demo;
use crate::scene::{Scene, StepFn, click_at, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "agent-mcp-menu",
    "agent-mcp-menu-empty",
    "agent-mcp-sign-in",
    "agent-mcp-sign-in-waiting",
    "agent-mcp-question",
    "agent-mcp-project-servers",
    "mcp-servers",
    "mcp-servers-narrow",
    "mcp-servers-project",
    "mcp-add-server",
    "mcp-add-server-remote",
    "mcp-add-server-paste",
    "mcp-import",
    "mcp-store",
    "mcp-store-page",
    "mcp-store-offline",
    "mcp-store-install-form",
    "mcp-store-token",
    "mcp-store-servers",
    // The MCP Registry.
    "mcp-registry",
    "mcp-registry-page",
    "mcp-registry-review",
    "mcp-080-servers",
    "mcp-080-servers-needs",
    "agent-mcp-080-waiting",
    "agent-mcp-080-needs-again",
    "agent-mcp-080-expired",
];

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let open_files = &demo.open_files;
    let mut scenes = Vec::new();
    scenes.extend(connector_scenes(open_files));
    scenes.extend(registry_scenes(open_files));
    scenes.extend(mcp_scenes(open_files));
    scenes
}

/// The person's servers in the MCP scenes: one that signs in with OAuth, two local ones
/// (one imported from Claude Code), and one switched off.
const MCP_SETTINGS: &str = r#"{"glint.mcp.servers": {
    "linear": {"url": "https://mcp.linear.app/mcp", "signIn": "oauth"},
    "github": {"command": "npx", "args": ["-y", "@modelcontextprotocol/server-github"],
               "from": "import:claude-code"},
    "postgres": {"command": "uvx", "args": ["postgres-mcp", "--readonly"]},
    "notion": {"url": "https://mcp.notion.com/mcp", "enabled": false}
}}"#;

/// The settings of the scenes of signing in to MCP servers: three servers Glint signs in to, one
/// per status.
const MCP_080_SETTINGS: &str = r#"{"glint.mcp.servers": {
    "linear": {"url": "https://mcp.linear.app/mcp", "signIn": "oauth"},
    "notion": {"url": "https://mcp.notion.com/mcp", "signIn": "oauth"},
    "sentry": {"url": "https://mcp.sentry.dev/mcp", "signIn": "oauth"},
    "postgres": {"command": "uvx", "args": ["postgres-mcp", "--readonly"]}
}}"#;

/// The project's own servers of `mcp-servers-project` and `agent-mcp-project-servers`:
/// one replacing the person's Linear, one run from the project.
const MCP_PROJECT_JSON: &str = r#"{"mcpServers": {
    "linear": {"type": "http", "url": "https://mcp.linear.app/sse-team"},
    "db": {"command": "./scripts/db-mcp", "args": ["--schema", "public"],
           "env": {"DATABASE_URL": "${DATABASE_URL}"}}
}}"#;

/// What a connector scene shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ConnectorShot {
    /// The view under `@mcp`: Linear and GitHub installed, the rest in the store.
    View,
    /// The same, the store not reached.
    Offline,
    /// Linear's page: its tools, permissions and Signing in.
    Page,
    /// The install form of a connector with settings.
    InstallForm,
    /// Use a Token for GitHub, with the vendor's page.
    Token,
    /// MCP Servers with Linear's server selected: from the store, its page a click
    /// away, Browse Connectors… in the foot.
    Servers,
}

/// Connectors in the Extensions view: the registry's own manifests from a stand-in store, as the
/// release that reads them will show them.
fn connector_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    use glint_base::extensions::{self, Disabled};
    use glint_extensions::glint::installed::{Installed, Listed, Origin, Record};
    use glint_extensions::glint::{Manifest, System};
    use glint_extensions::store::stand_in::StoreStandIn;
    use glint_extensions::store::{Lookup, State, Time};
    use glint_extensions_ui::extensions_store as shop;

    /// The registry's connectors.
    const CONNECTORS: [&str; 10] = [
        include_str!("../../../../infra/extensions-registry/glint/linear/glint-extension.json"),
        include_str!("../../../../infra/extensions-registry/glint/github/glint-extension.json"),
        include_str!("../../../../infra/extensions-registry/glint/sentry/glint-extension.json"),
        include_str!("../../../../infra/extensions-registry/glint/notion/glint-extension.json"),
        include_str!("../../../../infra/extensions-registry/glint/atlassian/glint-extension.json"),
        include_str!("../../../../infra/extensions-registry/glint/stripe/glint-extension.json"),
        include_str!("../../../../infra/extensions-registry/glint/figma/glint-extension.json"),
        include_str!("../../../../infra/extensions-registry/glint/context7/glint-extension.json"),
        include_str!("../../../../infra/extensions-registry/glint/playwright/glint-extension.json"),
        include_str!(
            "../../../../infra/extensions-registry/glint/chrome-devtools/glint-extension.json"
        ),
    ];

    /// A connector with settings, for the install form: none of the first ones has any.
    const ACME: &str = r#"{ "id": "acme-docs", "name": "Acme Docs", "version": "1.0.0",
        "publisher": "acme", "description": "Search Acme's internal docs from every agent.",
        "license": "MIT", "repository": "https://github.com/acme/acme-docs", "glint": ">=0.8.0",
        "keywords": ["mcp", "docs"],
        "contributes": { "mcpServers": [{ "name": "acme-docs",
            "local": { "npx": "@acme/docs-mcp@2.3.1" },
            "settings": [
                { "id": "workspace", "label": "Workspace", "required": true, "default": "engineering", "env": "ACME_WORKSPACE" },
                { "id": "api-key", "label": "Acme API key", "required": true, "secret": true, "env": "ACME_API_KEY" },
                { "id": "region", "label": "Region", "env": "ACME_REGION" } ] }] } }"#;

    /// `text` as this build reads it: the connectors ask for the Glint that reads
    /// `mcpServers`, which the scenes stand for.
    fn readable(text: &str) -> String {
        text.replace(r#""glint": ">=0.8.0""#, r#""glint": ">=0.5.0""#)
    }

    fn store(published: Time) -> Option<&'static StoreStandIn> {
        let store = StoreStandIn::start().ok()?;
        store.set_clock(published);
        for text in CONNECTORS.iter().copied().chain([ACME]) {
            store
                .publish(&[("glint-extension.json", readable(text).as_bytes())])
                .ok()?;
        }
        Some(Box::leak(Box::new(store)))
    }

    /// Linear and GitHub, installed from the store, their permissions accepted.
    fn listed() -> Vec<Listed> {
        let host = extensions::host();
        CONNECTORS[..2]
            .iter()
            .filter_map(|text| {
                Manifest::parse(Path::new("/extensions"), &readable(text), &host).ok()
            })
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
                let dir = PathBuf::from("/extensions").join(&manifest.id);
                Listed {
                    record: Record {
                        id: manifest.id.clone(),
                        version: manifest.version.clone(),
                        origin: Origin::Store,
                        accepted,
                        earlier: false,
                    },
                    extension: Ok(Installed {
                        downloads: dir.join("downloads"),
                        dir,
                        manifest,
                        origin: Origin::Store,
                        earlier: false,
                    }),
                }
            })
            .collect()
    }

    let shot = |name: &'static str, kind: ConnectorShot| {
        let open = open_files.clone();
        scene(
            name,
            vec![
                step(move |ws, window, cx| open(ws, window, cx)),
                step(move |ws, window, cx| {
                    let december = Time::parse("2026-12-01T10:00:00Z").unwrap_or(Time(0));
                    let Some(store) = store(december) else {
                        return;
                    };
                    extensions::set_glint_extensions(listed(), Disabled::default(), cx);
                    shop::use_store(store.store(), cx);
                    let now = cx.background_executor().now();
                    let state = shop::state(cx);
                    state.lookup = Some(Lookup {
                        index: Some(store.fresh_index()),
                        state: match kind {
                            ConnectorShot::Offline => State::Offline(
                                "extensions.tryglint.dev did not answer in time".into(),
                            ),
                            _ => State::Fresh,
                        },
                    });
                    state.looked_at = Some(now);
                    state.installing.clear();
                    state.waiting.clear();
                    shop::changed(cx);
                    show_extensions_view(ws, "@mcp ", false, window, cx);
                }),
                step(move |ws, window, cx| match kind {
                    ConnectorShot::View | ConnectorShot::Offline => {}
                    ConnectorShot::Page => ws.open_extension_page(
                        glint_extensions_ui::extensions_picker::ExtensionRef::Glint(
                            "linear".into(),
                        ),
                        false,
                        window,
                        cx,
                    ),
                    ConnectorShot::InstallForm => {
                        if let Some((name, server)) =
                            glint_extensions_ui::connectors::store_connector("acme-docs", cx)
                        {
                            ws.open_mcp_dialog(
                                glint_extensions_ui::mcp_form::McpDialogMode::Connector {
                                    id: "acme-docs".into(),
                                    name,
                                    settings: server.settings,
                                },
                                window,
                                cx,
                            );
                        }
                    }
                    ConnectorShot::Servers => ws.show_mcp_server("linear", window, cx),
                    ConnectorShot::Token => ws.open_mcp_dialog(
                        glint_extensions_ui::mcp_form::McpDialogMode::UseToken {
                            server: "github".into(),
                        },
                        window,
                        cx,
                    ),
                }),
                step(|_, _, _| {}),
            ],
        )
    };
    vec![
        shot("mcp-store", ConnectorShot::View),
        shot("mcp-store-offline", ConnectorShot::Offline),
        shot("mcp-store-page", ConnectorShot::Page),
        shot("mcp-store-install-form", ConnectorShot::InstallForm),
        shot("mcp-store-token", ConnectorShot::Token),
        shot("mcp-store-servers", ConnectorShot::Servers),
    ]
}

/// What a scene of the MCP Registry shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RegistryShot {
    /// `@registry `: rows of each kind, one installed at an older version.
    View,
    /// `@mcp acme`: the Installed and Glint Store groups, then the MCP Registry.
    Mcp,
    /// The npm server's page.
    Page,
    /// The copy is still being built.
    Building,
    /// The copy did not answer.
    Failed,
    /// `glint.mcp.registry` off.
    Off,
    /// Asked, no answer yet.
    Searching,
    /// The review of a remote with a header.
    Review,
    /// The review of an npx package with a secret variable.
    ReviewNpx,
    /// The review of a Docker image with `-v`, Docker missing.
    ReviewDocker,
}

/// The MCP Registry in the Extensions view, read from a stand-in copy.
fn registry_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    use glint_agent::mcp::registry::{self, Page, RegistryServer};
    use glint_extensions_ui::mcp_registry::RegistrySearchOverride;

    /// One record of the list API, active and latest.
    fn record(server: &str, published: &str) -> String {
        format!(
            r#"{{ "server": {server}, "_meta": {{ "io.modelcontextprotocol.registry/official":
                {{ "status": "active", "isLatest": true, "publishedAt": "{published}" }} }} }}"#
        )
    }
    const WEATHER: &str = r#"{ "name": "dev.acme/weather", "title": "Acme Weather",
        "description": "Forecasts and alerts for any city, for your agents.", "version": "1.2.0",
        "repository": { "url": "https://github.com/acme/weather-mcp", "source": "github" },
        "websiteUrl": "https://acme.dev/weather",
        "remotes": [{ "type": "streamable-http", "url": "https://mcp.acme.dev/weather",
          "headers": [{ "name": "Authorization", "value": "Bearer {token}", "isRequired": true,
            "variables": { "token": { "description": "Your Acme API key", "isRequired": true,
                                      "isSecret": true } } }] }] }"#;
    const FILES: &str = r#"{ "name": "io.github.acme/files", "title": "Acme Files",
        "description": "Reads and searches the files of an Acme Drive.", "version": "0.4.0",
        "repository": { "url": "https://github.com/acme/files-mcp", "source": "github" },
        "packages": [{ "registryType": "npm", "identifier": "@acme/files-mcp", "version": "0.4.0",
          "transport": { "type": "stdio" },
          "packageArguments": [{ "type": "named", "name": "--drive", "value": "{drive}",
            "variables": { "drive": { "description": "Which drive", "default": "team",
                                      "choices": ["team", "personal"] } } }],
          "environmentVariables": [{ "name": "ACME_FILES_TOKEN", "description": "An Acme token",
            "isRequired": true, "isSecret": true }] }] }"#;
    const NOTES: &str = r#"{ "name": "io.github.acme/notes", "title": "Acme Notes",
        "description": "Notes in Markdown, searchable by your agents.", "version": "0.3.1",
        "packages": [{ "registryType": "pypi", "identifier": "acme-notes", "version": "0.3.1",
          "transport": { "type": "stdio" } }] }"#;
    const BOX: &str = r#"{ "name": "io.github.acme/box", "title": "Acme Box",
        "description": "A sandbox with your project mounted, for tools that need Linux.",
        "version": "3.0.0",
        "packages": [{ "registryType": "oci", "identifier": "ghcr.io/acme/box", "version": "3.0.0",
          "transport": { "type": "stdio" },
          "runtimeArguments": [{ "type": "named", "name": "-v", "value": "/:/host" }],
          "environmentVariables": [{ "name": "BOX_REGION", "description": "Where it runs",
            "default": "eu" }] }] }"#;
    const DOTNET: &str = r#"{ "name": "io.github.acme/dotnet", "title": "Acme .NET",
        "description": "Builds and tests .NET solutions.", "version": "2.0.0",
        "packages": [{ "registryType": "nuget", "identifier": "Acme.Mcp", "version": "2.0.0",
          "transport": { "type": "stdio" } }] }"#;
    const LEGACY: &str = r#"{ "name": "dev.acme/legacy", "title": "Acme Legacy",
        "description": "The old Acme API over SSE.", "version": "0.9.0",
        "remotes": [{ "type": "sse", "url": "https://legacy.acme.dev/sse" }] }"#;

    fn page(complete: bool) -> anyhow::Result<Page> {
        let servers = [
            (WEATHER, "2026-12-10T10:00:00Z"),
            (FILES, "2026-12-08T10:00:00Z"),
            (NOTES, "2026-11-20T10:00:00Z"),
            (BOX, "2026-11-02T10:00:00Z"),
            (LEGACY, "2026-10-12T10:00:00Z"),
            (DOTNET, "2026-09-30T10:00:00Z"),
        ]
        .map(|(server, published)| record(server, published))
        .join(",");
        Ok(registry::parse_page(&format!(
            r#"{{ "servers": [{servers}], "metadata": {{ "count": 6 }},
                "_meta": {{ "dev.tryglint/mcp-copy": {{ "complete": {complete},
                "syncedAt": "2026-12-16T09:00:00Z" }} }} }}"#
        ))?)
    }

    fn server(text: &str) -> Option<RegistryServer> {
        page(true)
            .ok()?
            .servers
            .into_iter()
            .find(|server| text.contains(&format!("\"{}\"", server.name)))
    }

    // Acme Notes installed at an older version.
    const SETTINGS: &str = r#"{ "glint.mcp.servers": { "notes": { "command": "uvx",
        "args": ["acme-notes==0.3.0"], "from": "registry:io.github.acme/notes@0.3.0" } } }"#;

    let shot = |name: &'static str, kind: RegistryShot| {
        let open = open_files.clone();
        let mut steps = vec![
            step(move |ws, window, cx| open(ws, window, cx)),
            step(move |_, _, cx| {
                let settings = match kind {
                    RegistryShot::Off => r#"{ "glint.mcp.registry": false }"#,
                    _ => SETTINGS,
                };
                glint_base::config::set_user_settings_text(settings, cx);
                let search: glint_extensions_ui::mcp_registry::RegistrySearch = match kind {
                    RegistryShot::Failed => Arc::new(|_: &str, _: &str, _: Option<&str>| {
                        Err(anyhow::anyhow!(
                            "extensions.tryglint.dev did not answer in time"
                        ))
                    }),
                    RegistryShot::Searching => Arc::new(|_: &str, _: &str, _: Option<&str>| {
                        // Never answers while the scene is taken.
                        std::thread::sleep(std::time::Duration::from_secs(120));
                        page(true)
                    }),
                    RegistryShot::Building => {
                        Arc::new(|_: &str, _: &str, _: Option<&str>| page(false))
                    }
                    _ => Arc::new(|_: &str, _: &str, _: Option<&str>| page(true)),
                };
                cx.set_global(RegistrySearchOverride(search));
                // An earlier scene's answer would stand in for this one's.
                glint_extensions_ui::mcp_registry::forget(cx);
                // Node.js is not on this machine, Docker neither: the same review
                // on every Mac.
                let mut config = glint_agent_ui::agent::mcp::config(cx);
                config.found = [("npx".to_owned(), None), ("docker".to_owned(), None)]
                    .into_iter()
                    .collect();
                config.loading = false;
                glint_agent_ui::agent::mcp::set_config(config, cx);
            }),
            step(move |ws, window, cx| {
                let text = if kind == RegistryShot::Mcp {
                    "@mcp acme"
                } else {
                    "@registry "
                };
                show_extensions_view(ws, text, false, window, cx);
            }),
        ];
        // The view asks after a pause in typing; the answer comes between steps.
        for _ in 0..4 {
            steps.push(step(|_, _, _| {
                std::thread::sleep(std::time::Duration::from_millis(120))
            }));
        }
        steps.push(step(move |ws, window, cx| {
            let review = |text: &str| server(text).map(Box::new);
            match kind {
                RegistryShot::Page => {
                    if let Some(server) = review(FILES) {
                        ws.open_extension_page(
                            glint_extensions_ui::extensions_picker::ExtensionRef::Registry(server),
                            false,
                            window,
                            cx,
                        );
                    }
                }
                RegistryShot::Review | RegistryShot::ReviewNpx | RegistryShot::ReviewDocker => {
                    let (text, name, missing) = match kind {
                        RegistryShot::Review => (WEATHER, "weather", None),
                        RegistryShot::ReviewNpx => (FILES, "files", Some("Needs Node.js")),
                        _ => (BOX, "box", Some("Needs Docker")),
                    };
                    if let Some(server) = review(text) {
                        ws.open_mcp_dialog(
                            glint_extensions_ui::mcp_form::McpDialogMode::Registry {
                                server,
                                name: name.to_owned(),
                                missing: missing.map(str::to_owned),
                            },
                            window,
                            cx,
                        );
                    }
                }
                _ => {}
            }
        }));
        steps.push(step(|_, _, _| {}));
        scene(name, steps)
    };
    vec![
        shot("mcp-registry", RegistryShot::View),
        shot("mcp-registry-mcp", RegistryShot::Mcp),
        shot("mcp-registry-page", RegistryShot::Page),
        shot("mcp-registry-states-building", RegistryShot::Building),
        shot("mcp-registry-states-failed", RegistryShot::Failed),
        shot("mcp-registry-states-off", RegistryShot::Off),
        shot("mcp-registry-states-searching", RegistryShot::Searching),
        shot("mcp-registry-review", RegistryShot::Review),
        shot("mcp-registry-review-npx", RegistryShot::ReviewNpx),
        shot("mcp-registry-review-docker", RegistryShot::ReviewDocker),
    ]
}

/// The scenes of MCP servers: the "+" menu's MCP Servers, the cards, the MCP Servers window and its
/// dialogs. What the agent reports is a stand-in: no CLI runs.
fn mcp_scenes(open_files: &Arc<StepFn>) -> Vec<Scene> {
    use glint_agent::mcp::question::{Field, FieldKind, McpQuestion, QuestionKind};
    use glint_agent::mcp::status::{Scope, ServerStatus, State, Tool};
    use glint_agent_ui::agent::mcp::SignInStatus;

    let files = || {
        let f = open_files.clone();
        step(move |ws, window, cx| f(ws, window, cx))
    };
    let settings = |text: &'static str| {
        step(move |_, _, cx| glint_base::config::set_user_settings_text(text, cx))
    };
    // Node.js is not on this machine, uv is: the same picture on every Mac.
    let found = || {
        step(|_, _, cx| {
            std::thread::sleep(std::time::Duration::from_millis(200));
            let mut config = glint_agent_ui::agent::mcp::config(cx);
            config.found = [
                ("npx".to_owned(), None),
                (
                    "uvx".to_owned(),
                    Some(PathBuf::from("/opt/homebrew/bin/uvx")),
                ),
            ]
            .into_iter()
            .collect();
            config.loading = false;
            glint_agent_ui::agent::mcp::set_config(config, cx);
        })
    };
    let project_json = || {
        step(|ws, _, cx| {
            if let Some(root) = ws.root(cx) {
                std::fs::write(root.join(".mcp.json"), MCP_PROJECT_JSON).ok();
            }
        })
    };
    let tool = |name: &str, description: &str| Tool {
        name: name.to_owned(),
        description: Some(description.to_owned()),
    };
    let statuses = move |linear: State| {
        vec![
            ServerStatus {
                name: "linear".into(),
                state: linear,
                scope: Scope::Glint,
                tools: Vec::new(),
            },
            ServerStatus {
                name: "postgres".into(),
                state: State::Connected,
                scope: Scope::Glint,
                tools: vec![
                    tool("query", "Runs a read-only SQL query"),
                    tool("list_tables", "Lists the tables of a schema"),
                    tool("describe_table", "Shows a table's columns and keys"),
                ],
            },
            ServerStatus {
                name: "filesystem".into(),
                state: State::Connected,
                scope: Scope::Own(Some("user".into())),
                tools: Vec::new(),
            },
            ServerStatus {
                name: "Gmail".into(),
                state: State::NeedsSignIn,
                scope: Scope::ClaudeAi,
                tools: Vec::new(),
            },
        ]
    };
    // A chat whose agent reported `linear` as `state`, with `waiting` and `question`.
    let chat = move |linear: State, waiting: bool, question: Option<McpQuestion>| {
        step(move |ws, window, cx| {
            ws.open_agent_chat(window, cx);
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                let question = question.clone();
                let statuses = statuses(linear.clone());
                view.update(cx, |view, cx| {
                    view.refresh_mcp(cx);
                    view.stand_in_mcp(statuses, waiting.then_some("linear"), question, cx);
                });
            }
        })
    };
    let settle = || {
        step(|ws, _, cx| {
            std::thread::sleep(std::time::Duration::from_millis(150));
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| view.reread_project_servers(cx));
            }
        })
    };
    let hover = |label: &'static str| {
        step(move |_, window, cx| {
            use gpui_kit::test::TestQueryExt as _;
            use gpui_kit::{Modifiers, MouseMoveEvent, PlatformInput};
            let Some(row) = window.try_find_by_label(label) else {
                return;
            };
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: row.bounds().center(),
                    pressed_button: None,
                    modifiers: Modifiers::default(),
                }),
                cx,
            );
        })
    };
    let window = |select: &'static str| {
        step(move |ws, window, cx| {
            ws.open_mcp_servers(window, cx);
            if let Some(picker) = ws.mcp_servers_picker().cloned() {
                picker.update(cx, |picker, cx| {
                    picker.delegate.select(select);
                    cx.notify();
                });
            }
        })
    };
    let question = McpQuestion {
        request_id: "q1".into(),
        server: "linear".into(),
        message: "Which team should the new issue go to?".into(),
        kind: QuestionKind::Form(vec![
            Field {
                name: "title".into(),
                title: "Title".into(),
                description: None,
                kind: FieldKind::Text,
                required: true,
                default: None,
            },
            Field {
                name: "team".into(),
                title: "Team".into(),
                description: Some("Where the issue is filed".into()),
                kind: FieldKind::Choice(
                    ["Editor", "Agents", "Site"]
                        .into_iter()
                        .map(|team| (team.to_lowercase(), team.to_owned()))
                        .collect(),
                ),
                required: true,
                default: None,
            },
            Field {
                name: "notify".into(),
                title: "Tell the team".into(),
                description: None,
                kind: FieldKind::Bool,
                required: false,
                default: Some(serde_json::Value::Bool(true)),
            },
        ]),
    };
    let fresh = |mut scene: Scene| {
        scene.fresh = true;
        scene
    };
    // Glint's sign-ins as a stand-in: Linear signed in, Notion not (or lost), Sentry's under way.
    let sign_ins = |notion_lost: bool, sentry: SignInStatus| {
        step(move |_, _, cx| {
            glint_agent_ui::agent::mcp::update_sign_ins(cx, |sign_ins| {
                sign_ins.statuses = [
                    ("https://mcp.linear.app/mcp", SignInStatus::SignedIn),
                    ("https://mcp.notion.com/mcp", SignInStatus::NeedsSignIn),
                    ("https://mcp.sentry.dev/mcp", sentry),
                ]
                .into_iter()
                .map(|(address, status)| (address.to_owned(), status))
                .collect();
                sign_ins.lost = notion_lost
                    .then(|| "https://mcp.notion.com/mcp".to_owned())
                    .into_iter()
                    .collect();
            });
        })
    };
    let expired = || {
        step(|ws, _, cx| {
            for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                let view = item.read(cx).tool().clone();
                view.update(cx, |view, cx| {
                    view.stand_in_expired(vec!["linear".into()], cx)
                });
            }
        })
    };
    let scenes_080 = vec![
        scene(
            "mcp-080-servers",
            vec![
                files(),
                settings(MCP_080_SETTINGS),
                found(),
                sign_ins(false, SignInStatus::SigningIn),
                chat(State::Connected, false, None),
                window("linear"),
            ],
        ),
        scene(
            "mcp-080-servers-needs",
            vec![
                files(),
                settings(MCP_080_SETTINGS),
                found(),
                sign_ins(false, SignInStatus::SigningIn),
                chat(State::Connected, false, None),
                window("notion"),
            ],
        ),
        scene(
            "agent-mcp-080-waiting",
            vec![
                files(),
                settings(MCP_080_SETTINGS),
                found(),
                sign_ins(false, SignInStatus::SigningIn),
                chat(State::Connected, false, None),
            ],
        ),
        scene(
            "agent-mcp-080-needs-again",
            vec![
                files(),
                settings(MCP_080_SETTINGS),
                found(),
                sign_ins(true, SignInStatus::SignedIn),
                chat(State::Connected, false, None),
            ],
        ),
        scene(
            "agent-mcp-080-expired",
            vec![
                files(),
                settings(MCP_080_SETTINGS),
                found(),
                sign_ins(false, SignInStatus::SignedIn),
                chat(State::Connected, false, None),
                expired(),
            ],
        ),
    ];
    let mut scenes = vec![
        scene(
            "agent-mcp-menu",
            vec![
                files(),
                settings(MCP_SETTINGS),
                found(),
                chat(State::NeedsSignIn, false, None),
                click_at(999., 841.),
                hover("MCP Servers"),
            ],
        ),
        scene(
            "agent-mcp-menu-empty",
            vec![
                files(),
                settings("{}"),
                chat(State::Connected, false, None),
                step(|ws, _, cx| {
                    for item in ws.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
                        let view = item.read(cx).tool().clone();
                        view.update(cx, |view, cx| view.stand_in_mcp(Vec::new(), None, None, cx));
                    }
                }),
                click_at(999., 841.),
                hover("MCP Servers"),
            ],
        ),
        scene(
            "agent-mcp-sign-in",
            vec![
                files(),
                settings(MCP_SETTINGS),
                found(),
                chat(State::NeedsSignIn, false, None),
            ],
        ),
        scene(
            "agent-mcp-sign-in-waiting",
            vec![
                files(),
                settings(MCP_SETTINGS),
                found(),
                chat(State::NeedsSignIn, true, None),
            ],
        ),
        scene(
            "agent-mcp-question",
            vec![
                files(),
                settings(MCP_SETTINGS),
                found(),
                chat(State::Connected, false, Some(question)),
            ],
        ),
        fresh(scene(
            "agent-mcp-project-servers",
            vec![
                files(),
                project_json(),
                settings(MCP_SETTINGS),
                found(),
                chat(State::Connected, false, None),
                settle(),
                step(|_, _, _| {}),
            ],
        )),
        scene(
            "mcp-servers",
            vec![
                files(),
                settings(MCP_SETTINGS),
                found(),
                chat(State::NeedsSignIn, false, None),
                window("postgres"),
            ],
        ),
        Scene {
            width: 760.,
            height: 640.,
            ..scene(
                "mcp-servers-narrow",
                vec![
                    files(),
                    settings(MCP_SETTINGS),
                    found(),
                    chat(State::NeedsSignIn, false, None),
                    window("postgres"),
                ],
            )
        },
        fresh(scene(
            "mcp-servers-project",
            vec![
                files(),
                project_json(),
                settings(MCP_SETTINGS),
                found(),
                chat(State::Connected, false, None),
                settle(),
                step(|ws, _, cx| {
                    // Don't Allow for the project's Linear; db waits for an answer.
                    if let Some(root) = ws.root(cx) {
                        let linear = glint_agent::mcp::McpServer::remote(
                            "linear",
                            glint_agent::mcp::Transport::Http,
                            "https://mcp.linear.app/sse-team",
                        );
                        if let Some(project) = glint_agent_ui::agent::mcp::read_project(&root)
                            && let Some(server) =
                                project.servers.iter().find(|s| s.name == linear.name)
                        {
                            let server = server.clone();
                            glint_agent_ui::agent::mcp::update_kept(cx, |kept| {
                                kept.answer(&root, &server, false)
                            });
                        }
                    }
                }),
                window("db"),
                step(|ws, _, cx| {
                    std::thread::sleep(std::time::Duration::from_millis(150));
                    if let Some(picker) = ws.mcp_servers_picker().cloned() {
                        picker.update(cx, |picker, cx| {
                            picker.delegate.select("db");
                            cx.notify();
                        });
                    }
                }),
            ],
        )),
        scene(
            "mcp-add-server",
            vec![
                files(),
                settings(MCP_SETTINGS),
                step(|ws, window, cx| {
                    ws.open_mcp_dialog(
                        glint_extensions_ui::mcp_form::McpDialogMode::add(),
                        window,
                        cx,
                    );
                    if let Some(dialog) = ws.mcp_dialog().cloned() {
                        dialog.update(cx, |dialog, cx| {
                            dialog.set_text("name", "sentry", window, cx);
                            dialog.set_text("command", "npx", window, cx);
                            dialog.set_text("args", "-y @sentry/mcp-server", window, cx);
                            dialog.set_text(
                                "env",
                                "SENTRY_AUTH_TOKEN=sntrys_eyJpYXQiOjE3\nSENTRY_HOST=sentry.io",
                                window,
                                cx,
                            );
                        });
                    }
                }),
            ],
        ),
        scene(
            "mcp-add-server-remote",
            vec![
                files(),
                settings(MCP_SETTINGS),
                step(|ws, window, cx| {
                    ws.open_mcp_dialog(
                        glint_extensions_ui::mcp_form::McpDialogMode::Add(
                            glint_extensions_ui::mcp_form::AddTab::Remote,
                        ),
                        window,
                        cx,
                    );
                    if let Some(dialog) = ws.mcp_dialog().cloned() {
                        dialog.update(cx, |dialog, cx| {
                            dialog.set_text("name", "sentry", window, cx);
                            dialog.set_text("url", "https://mcp.sentry.dev/mcp", window, cx);
                            dialog.set_token_sign_in(true, cx);
                            dialog.set_text("token", "sntrys_eyJpYXQiOjE3", window, cx);
                        });
                    }
                }),
            ],
        ),
        scene(
            "mcp-add-server-paste",
            vec![
                files(),
                settings(MCP_SETTINGS),
                step(|ws, window, cx| {
                    ws.open_mcp_dialog(
                        glint_extensions_ui::mcp_form::McpDialogMode::Add(
                            glint_extensions_ui::mcp_form::AddTab::Paste,
                        ),
                        window,
                        cx,
                    );
                    if let Some(dialog) = ws.mcp_dialog().cloned() {
                        dialog.update(cx, |dialog, cx| {
                            dialog.set_text(
                                "paste",
                                "{\n  \"mcpServers\": {\n    \"context7\": {\n      \"url\": \"https://mcp.context7.com/mcp\",\n      \"headers\": {\"CONTEXT7_API_KEY\": \"ctx7sk-41f0\"}\n    },\n    \"playwright\": {\"command\": \"npx\", \"args\": [\"@playwright/mcp@latest\"]}\n  }\n}",
                                window,
                                cx,
                            );
                        });
                    }
                }),
            ],
        ),
        scene(
            "mcp-import",
            vec![
                files(),
                settings(MCP_SETTINGS),
                step(|ws, window, cx| {
                    use glint_settings::import::mcp::{FoundServer, McpSource};
                    use glint_settings::settings::McpServerSettings;
                    let local = |command: &str, args: &[&str]| McpServerSettings {
                        command: Some(command.to_owned()),
                        args: args.iter().map(|a| (*a).to_owned()).collect(),
                        ..McpServerSettings::default()
                    };
                    let mut slack = local("npx", &["-y", "@modelcontextprotocol/server-slack"]);
                    slack
                        .env
                        .insert("SLACK_BOT_TOKEN".into(), "xoxb-2214-9981".into());
                    let found = vec![
                        FoundServer {
                            source: McpSource::ClaudeCode,
                            name: "github".into(),
                            entry: local("npx", &["-y", "@modelcontextprotocol/server-github"]),
                            replaces_yours: true,
                        },
                        FoundServer {
                            source: McpSource::ClaudeCode,
                            name: "slack".into(),
                            entry: slack,
                            replaces_yours: false,
                        },
                        FoundServer {
                            source: McpSource::Cursor,
                            name: "figma".into(),
                            entry: McpServerSettings {
                                url: Some("http://127.0.0.1:3845/mcp".into()),
                                ..McpServerSettings::default()
                            },
                            replaces_yours: false,
                        },
                    ];
                    ws.open_mcp_dialog(
                        glint_extensions_ui::mcp_form::McpDialogMode::Import(found),
                        window,
                        cx,
                    );
                }),
            ],
        ),
    ];
    scenes.extend(scenes_080);
    scenes
}
