//! The workspace's side of MCP servers: the MCP Servers window, its commands, and the dialogs (Add
//! Server…, Import…, Use a Token…) that write `glint.mcp.servers` and keep secrets in the keychain.

use glint_agent::mcp::status::{Scope, State};
use glint_agent::mcp::{McpServer, agent_name};
use glint_agent_ui::agent::AgentView;
use glint_agent_ui::agent::mcp::{self as chat_mcp, ProjectServers};
use glint_settings::settings::McpServerSettings;
use glint_ui::picker::Picker;
use gpui_kit::{
    App, AppContext as _, Context, DismissEvent, Entity, FocusHandle, Focusable as _, Subscription,
    Window,
};

use super::Workspace;
use glint_base::config;
use glint_base::notifications::Notification;
use glint_extensions_ui::mcp_form::{McpDialog, McpDialogEvent, McpDialogMode};
use glint_extensions_ui::mcp_secrets;
use glint_pickers::mcp_picker::{McpEntry, McpOrigin, McpOutcome, McpPicker};
use glint_tabs::items::tools::AgentItem;

gpui_kit::actions!(
    workspace,
    [
        /// MCP: Show Servers: the MCP Servers window.
        McpShowServers,
        /// MCP: Add Server…
        McpAddServer,
        /// MCP: Import Servers…
        McpImportServers,
        /// MCP: Reset Project Server Choices.
        McpResetProjectChoices,
        /// MCP: Browse Connectors: the Extensions view with `@mcp `.
        McpShowStore,
        /// MCP: Browse the MCP Registry: the Extensions view with `@registry `.
        McpShowRegistry,
        /// The review's Install: the registry server reviewed is installed.
        McpInstallFromRegistry,
        /// The MCP Registry group's Try Again: it is asked again.
        McpRetryRegistry,
    ]
);

/// `glint.mcp.installConnector`: a connector's Install, its form first when it has settings.
/// Bindable with `{"id": "<extension id>"}`.
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = workspace, no_json)]
pub struct McpInstallConnector {
    /// The extension's id.
    pub id: gpui_kit::SharedString,
}

/// The commands of a server, run by the window's and the cards' buttons, bindable with
/// `{"server": "<name>"}`.
macro_rules! server_actions {
    ($($(#[$doc:meta])* $name:ident => $id:literal,)*) => {
        $(
            $(#[$doc])*
            #[derive(Clone, Debug, PartialEq, gpui::Action)]
            #[action(namespace = workspace, no_json)]
            pub struct $name {
                /// The server's name.
                pub server: gpui_kit::SharedString,
            }
        )*

        /// `(id, action)` of the server commands, each for no server yet.
        fn server_command_actions() -> Vec<(&'static str, Box<dyn gpui_kit::Action>)> {
            vec![$(($id, Box::new($name { server: Default::default() }) as Box<dyn gpui_kit::Action>),)*]
        }

        /// The action of server command `id` for `server`.
        pub fn server_action(id: &str, server: &str) -> Option<Box<dyn gpui_kit::Action>> {
            match id {
                $($id => Some(Box::new($name { server: server.to_owned().into() })),)*
                _ => None,
            }
        }

        /// The MCP commands' listeners on a window's root: a project window's or the Agents
        /// window's.
        pub(crate) fn mcp_listeners<W: McpWindow>(
                root: gpui_kit::Stateful<gpui_kit::Div>,
                cx: &mut Context<W>,
            ) -> gpui_kit::Stateful<gpui_kit::Div> {
                use gpui_kit::InteractiveElement as _;
                let root = root
                    .on_action(cx.listener(|this, _: &McpShowServers, window, cx| {
                        this.open_mcp_servers(window, cx)
                    }))
                    .on_action(cx.listener(|this, _: &McpAddServer, window, cx| {
                        this.open_mcp_dialog(McpDialogMode::add(), window, cx)
                    }))
                    .on_action(cx.listener(|this, _: &McpImportServers, window, cx| {
                        this.open_mcp_import(window, cx)
                    }))
                    .on_action(cx.listener(|this, _: &McpResetProjectChoices, _, cx| {
                        this.reset_mcp_project_choices(cx)
                    }))
                    .on_action(cx.listener(|this, _: &McpShowStore, window, cx| {
                        this.mcp_show_connectors(window, cx)
                    }))
                    .on_action(cx.listener(|this, action: &McpInstallConnector, window, cx| {
                        this.mcp_install_connector(&action.id, window, cx)
                    }))
                    .on_action(cx.listener(|this, _: &McpShowRegistry, window, cx| {
                        this.mcp_show_registry(window, cx)
                    }))
                    .on_action(cx.listener(|this, _: &McpInstallFromRegistry, _, cx| {
                        // The review open is what Install installs.
                        if let Some(dialog) = this.mcp_dialog().cloned() {
                            dialog.update(cx, |dialog, cx| {
                                if dialog.is_registry_review() {
                                    dialog.submit(cx)
                                }
                            });
                        }
                    }))
                    .on_action(cx.listener(|this, _: &McpRetryRegistry, window, cx| {
                        this.mcp_retry_registry(window, cx)
                    }));
                $(
                    let root = root.on_action(cx.listener(|this, action: &$name, window, cx| {
                        this.run_mcp_server_command($id, &action.server, window, cx)
                    }));
                )*
                root
        }
    };
}

server_actions! {
    /// `glint.mcp.signIn`: Glint signs in to the server, once for every agent.
    McpSignIn => "glint.mcp.signIn",
    /// `glint.mcp.useToken`: Use a Token… for the server.
    McpUseToken => "glint.mcp.useToken",
    /// `glint.mcp.signOut`: Glint revokes and forgets its sign-in to the server.
    McpSignOut => "glint.mcp.signOut",
    /// `glint.mcp.allowProjectServer`: Allow for a project's server.
    McpAllowProjectServer => "glint.mcp.allowProjectServer",
    /// `glint.mcp.denyProjectServer`: Don't Allow for a project's server.
    McpDenyProjectServer => "glint.mcp.denyProjectServer",
    /// `glint.mcp.toggleForChat`: the server on or off in the chat in front.
    McpToggleForChat => "glint.mcp.toggleForChat",
    /// `glint.mcp.removeServer`: Remove, with its secrets.
    McpRemoveServer => "glint.mcp.removeServer",
    /// `glint.mcp.editServer`: the entry in settings.json (or `.mcp.json`).
    McpEditServer => "glint.mcp.editServer",
}

/// The commands this module adds (registered by the command hub).
pub fn command_actions() -> Vec<(&'static str, Box<dyn gpui_kit::Action>)> {
    let mut out: Vec<(&'static str, Box<dyn gpui_kit::Action>)> = vec![
        ("glint.mcp.showServers", Box::new(McpShowServers)),
        ("glint.mcp.addServer", Box::new(McpAddServer)),
        ("glint.mcp.importServers", Box::new(McpImportServers)),
        (
            "glint.mcp.resetProjectChoices",
            Box::new(McpResetProjectChoices),
        ),
        ("glint.mcp.showStore", Box::new(McpShowStore)),
        ("glint.mcp.showRegistry", Box::new(McpShowRegistry)),
        (
            "glint.mcp.installFromRegistry",
            Box::new(McpInstallFromRegistry),
        ),
        ("glint.mcp.retryRegistry", Box::new(McpRetryRegistry)),
        (
            "glint.mcp.installConnector",
            Box::new(McpInstallConnector {
                id: Default::default(),
            }),
        ),
    ];
    out.extend(server_command_actions());
    out
}

/// The settings key of the person's servers.
const KEY: &str = "glint.mcp.servers";

/// The MCP Servers window and dialog of a workspace.
#[derive(Default)]
pub(crate) struct McpState {
    picker: Option<(Entity<Picker<McpPicker>>, Option<FocusHandle>, Subscription)>,
    dialog: Option<(Entity<McpDialog>, Option<FocusHandle>, Subscription)>,
    /// The project's `.mcp.json`, as read when the window opened (`None`: none, or the
    /// folder is not trusted).
    project: Option<ProjectServers>,
    /// Keeps the window filled as the settings and the chats change.
    _watch: Vec<Subscription>,
    /// Where the agents' files are read from, when not the person's home (tests).
    home: Option<std::path::PathBuf>,
}

/// A window that shows the MCP Servers window and its dialogs: a project window and the Agents
/// window. Each says what "its project", "its chats" and "a tab" are; the rest is one
/// implementation, so both behave the same.
pub(crate) trait McpWindow: Sized + 'static {
    /// The window's MCP state.
    fn mcp(&mut self) -> &mut McpState;
    /// The window's MCP state, to read.
    fn mcp_ref(&self) -> &McpState;
    /// The project whose `.mcp.json` the window shows and answers for.
    fn mcp_root(&self, cx: &App) -> Option<std::path::PathBuf>;
    /// The chats of this window.
    fn mcp_chats(&self, cx: &App) -> Vec<Entity<AgentView>>;
    /// Says `notification` in this window.
    fn mcp_say(&mut self, notification: Notification, cx: &mut Context<Self>);
    /// Whether pickers animate (not in tests and screenshots).
    fn mcp_animate(&self) -> bool;
    /// Closes the window's other pickers and menus before the MCP window opens.
    fn mcp_clear_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>);
    /// Gives the keyboard back when nothing had it before the MCP window opened.
    fn mcp_focus_home(&mut self, window: &mut Window, cx: &mut Context<Self>);
    /// The chat a command about "this chat" acts on: the one with the keyboard, else the
    /// last of the window's chats. The Agents window answers with its selected chat.
    fn mcp_active_chat(&self, window: &Window, cx: &App) -> Option<Entity<AgentView>> {
        let chats = self.mcp_chats(cx);
        let focused = chats
            .iter()
            .find(|chat| chat.focus_handle(cx).contains_focused(window, cx))
            .cloned();
        focused.or_else(|| chats.into_iter().last())
    }
    /// Opens `path` as a tab of this window, at `line` (0-based) when given.
    fn mcp_open_file(
        &mut self,
        path: &std::path::Path,
        line: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    );

    /// Open Extension Page of a connector's server: the extension `id`'s page, kept.
    fn mcp_open_extension_page(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>);
    /// `glint.mcp.showStore` (Browse Connectors…): the Extensions view with `@mcp `.
    fn mcp_show_connectors(&mut self, window: &mut Window, cx: &mut Context<Self>);
    /// Installs the store's extension `id`, a connector: its settings' form first when
    /// it has settings, else at once.
    fn mcp_install_connector(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match glint_extensions_ui::connectors::store_connector(id, cx) {
            Some((name, server)) if !server.settings.is_empty() => self.open_mcp_dialog(
                McpDialogMode::Connector {
                    id: id.to_owned(),
                    name,
                    settings: server.settings,
                },
                window,
                cx,
            ),
            _ => {
                glint_extensions_ui::connectors::set_values(
                    id,
                    Default::default(),
                    Default::default(),
                    cx,
                );
                self.mcp_install(id, cx);
            }
        }
    }
    /// Installs the store's extension `id`, as its Install does.
    fn mcp_install(&mut self, id: &str, cx: &mut Context<Self>);
    /// `glint.mcp.showRegistry`: the Extensions view with `@registry `.
    fn mcp_show_registry(&mut self, window: &mut Window, cx: &mut Context<Self>);
    /// `glint.mcp.retryRegistry`: the Extensions view and window ask the MCP Registry again.
    fn mcp_retry_registry(&mut self, window: &mut Window, cx: &mut Context<Self>);

    /// A registry server's Install: its review, before anything is written. One installed before
    /// keeps its name in Glint, and Install replaces its entry.
    fn open_registry_review(
        &mut self,
        server: glint_agent::mcp::registry::RegistryServer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = glint_extensions_ui::mcp_registry::settings(cx);
        let name = match settings.installed.get(&server.name) {
            Some((name, _)) => name.clone(),
            None => glint_agent::mcp::registry::glint_name(&server.name, &settings.taken),
        };
        // The programs either plan runs: the offered one and the package's ("Run it
        // locally instead").
        let programs: Vec<&'static str> = [
            glint_agent::mcp::registry::Choice::Offered,
            glint_agent::mcp::registry::Choice::Local,
        ]
        .into_iter()
        .filter_map(|choice| server.plan(choice).ok()?.runner.program())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
        // What the server's check found already says whether a program is here; else it is looked
        // for off the UI thread, and the review says so when it is not.
        let found = &chat_mcp::config(cx).found;
        let known: Vec<(&'static str, bool)> = programs
            .iter()
            .filter_map(|program| Some((*program, found.get(*program)?.is_none())))
            .collect();
        let unknown: Vec<&'static str> = programs
            .into_iter()
            .filter(|program| !known.iter().any(|(known, _)| known == program))
            .collect();
        self.open_mcp_dialog(
            McpDialogMode::Registry {
                server: Box::new(server),
                name,
                missing: None,
            },
            window,
            cx,
        );
        let Some(dialog) = self.mcp_dialog().cloned() else {
            return;
        };
        dialog.update(cx, |dialog, cx| {
            for (program, missing) in &known {
                if *missing {
                    dialog.set_registry_absent(program, cx);
                }
            }
        });
        if unknown.is_empty() {
            return;
        }
        let find = cx.background_spawn(async move {
            unknown
                .into_iter()
                .filter(|program| glint_agent::process::find_command(program).is_none())
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |_, cx| {
            let absent = find.await;
            dialog.update(cx, |dialog, cx| {
                for program in absent {
                    dialog.set_registry_absent(program, cx);
                }
            });
        })
        .detach();
    }

    /// The review's Install: the secrets go to the keychain first, then the entry into
    /// `glint.mcp.servers` with its `from`, and a notification says so with Show in MCP
    /// Servers. A secret the keychain refuses leaves settings.json unchanged.
    fn install_registry_server(
        &mut self,
        name: &str,
        install: glint_agent::mcp::registry::Install,
        cx: &mut Context<Self>,
    ) {
        let entry = registry_entry(&install);
        let keep = mcp_secrets::keep(name, install.secrets, cx);
        let name = name.to_owned();
        cx.spawn(async move |this, cx| {
            let kept = keep.await;
            this.update(cx, |this, cx| {
                let notification = match kept {
                    Ok(()) => {
                        let value = glint_settings::import::mcp::to_settings_value(&entry);
                        match config::write_user_setting_entry(KEY, &name, value, cx) {
                            Ok(()) => Notification::success(format!("Installed {name}"))
                                .message("From the MCP Registry. Glint does not review it.")
                                .action_with(
                                    "Show in MCP Servers",
                                    "glint.mcp.showServers",
                                    name.clone(),
                                ),
                            Err(error) => Notification::error(format!("Cannot install {name}"))
                                .message(format!("settings.json was left unchanged: {error}")),
                        }
                    }
                    Err(error) => {
                        Notification::error(format!("Cannot install {name}")).message(format!(
                            "The keychain did not keep its secret, so settings.json was left \
                             unchanged: {error:#}"
                        ))
                    }
                };
                this.mcp_say(notification, cx);
            })
            .ok();
        })
        .detach();
    }

    /// `glint.mcp.showServers`: the MCP Servers window, or closes it.
    fn open_mcp_servers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mcp().picker.is_some() {
            self.close_mcp_servers(window, cx);
            return;
        }
        self.mcp_clear_overlays(window, cx);
        let workspace = cx.entity().downgrade();
        let host: glint_pickers::mcp_picker::McpHost =
            std::rc::Rc::new(move |outcome, window, cx| {
                workspace
                    .update(cx, |workspace, cx| {
                        workspace.apply_mcp_outcome(outcome, window, cx)
                    })
                    .ok();
            });
        let delegate =
            McpPicker::new(Some(host), self.mcp_entries(cx)).with_locale(glint_ui::locale(cx));
        let animate = self.mcp_animate();
        let picker = cx.new(|cx| {
            let picker = Picker::new(delegate, window, cx);
            if animate {
                picker
            } else {
                picker.without_animation()
            }
        });
        let return_focus = window.focused(cx);
        let subscription =
            cx.subscribe_in(&picker, window, |this, _, _: &DismissEvent, window, cx| {
                this.close_mcp_servers(window, cx);
            });
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        self.mcp().picker = Some((picker, return_focus, subscription));
        self.mcp()._watch = vec![
            cx.observe_global_in::<chat_mcp::McpConfig>(window, |this, window, cx| {
                this.refill_mcp_servers(window, cx)
            }),
            cx.observe_global_in::<chat_mcp::McpKept>(window, |this, window, cx| {
                this.refill_mcp_servers(window, cx)
            }),
        ];
        self.read_mcp_project(window, cx);
        cx.notify();
    }

    /// Closes the MCP Servers window.
    fn close_mcp_servers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, return_focus, _)) = self.mcp().picker.take() {
            self.mcp()._watch.clear();
            match return_focus {
                Some(handle) => window.focus(&handle, cx),
                None => self.mcp_focus_home(window, cx),
            }
            cx.notify();
        }
    }

    /// The open MCP Servers window (tests).
    fn mcp_servers_picker(&self) -> Option<&Entity<Picker<McpPicker>>> {
        self.mcp_ref().picker.as_ref().map(|(picker, _, _)| picker)
    }

    /// The open MCP dialog (tests).
    fn mcp_dialog(&self) -> Option<&Entity<McpDialog>> {
        self.mcp_ref().dialog.as_ref().map(|(dialog, _, _)| dialog)
    }

    /// Fills the window again, as the settings, the answers and the chats say now.
    fn refill_mcp_servers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.mcp_picker_entity() else {
            return;
        };
        let entries = self.mcp_entries(cx);
        picker.update(cx, |picker, cx| {
            picker.delegate.set_entries(entries);
            picker.matches_updated(window, cx);
        });
    }

    /// Reads the project's `.mcp.json` for the window, in the background: nothing in a
    /// folder that is not trusted.
    fn read_mcp_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The project read for an earlier opening may be another's (the Agents window's
        // selected chat changes): it is not shown, nor answered for.
        self.mcp().project = None;
        let Some(root) = self.mcp_root(cx) else {
            return;
        };
        let root_read = root.clone();
        let read = cx.background_spawn(async move {
            let trusted = glint_agent::acp::starts_anywhere() || glint_agent::acp::starts_in(&root);
            trusted.then(|| chat_mcp::read_project(&root)).flatten()
        });
        cx.spawn_in(window, async move |this, cx| {
            let project = read.await;
            this.update_in(cx, |this, window, cx| {
                if this.mcp_root(cx).as_deref() != Some(root_read.as_path()) {
                    return;
                }
                this.mcp().project = project;
                this.refill_mcp_servers(window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// The server of Glint's list named `name` (as the list or an agent names it): one of
    /// yours, a connector's, or the project's.
    fn mcp_server_named(&self, name: &str, cx: &App) -> Option<McpServer> {
        let config = chat_mcp::config(cx);
        let matches = |server: &McpServer| server.name == name || agent_name(&server.name) == name;
        config
            .servers
            .iter()
            .chain(config.disabled.iter())
            .find(|server| matches(server))
            .cloned()
            .or_else(|| {
                self.mcp_ref()
                    .project
                    .as_ref()?
                    .servers
                    .iter()
                    .find(|server| matches(server))
                    .cloned()
            })
    }

    /// The window's rows: yours (on, then off), the project's, then the agents' own.
    fn mcp_entries(&self, cx: &App) -> Vec<McpEntry> {
        let config = chat_mcp::config(cx);
        let kept = chat_mcp::kept(cx);
        let chats = self.mcp_chats(cx);
        let mut entries = Vec::new();
        let mut yours: Vec<(McpServer, bool)> = config
            .servers
            .iter()
            .map(|server| (server.clone(), true))
            .collect();
        yours.extend(config.disabled.iter().map(|server| (server.clone(), false)));
        for (server, enabled) in yours {
            let origin = match config.store.get(&server.name) {
                Some(extension) => McpOrigin::Store {
                    enabled,
                    extension: extension.clone(),
                },
                None => McpOrigin::Yours {
                    enabled,
                    from: config.from.get(&server.name).cloned(),
                },
            };
            let mut entry = self.mcp_entry(server, origin, &chats, cx);
            if !enabled {
                entry.state.clear();
            }
            entries.push(entry);
        }
        if config.project_servers
            && let (Some(project), Some(root)) = (&self.mcp_ref().project, self.mcp_root(cx))
        {
            for server in &project.servers {
                let choice = chat_mcp::choice(&kept, &root, server);
                entries.push(self.mcp_entry(
                    server.clone(),
                    McpOrigin::Project(choice),
                    &chats,
                    cx,
                ));
            }
        }
        // The agents' own, once each.
        let mut own: Vec<(String, String, Option<String>, State)> = Vec::new();
        for chat in &chats {
            let view = chat.read(cx);
            let agent = view.agent().product().to_owned();
            for status in view.agent_mcp_servers() {
                if own
                    .iter()
                    .any(|(a, n, _, _)| *a == agent && *n == status.name)
                {
                    continue;
                }
                let scope = match &status.scope {
                    Scope::ClaudeAi => Some("claude.ai".to_owned()),
                    Scope::Own(scope) => scope.clone(),
                    Scope::Glint => None,
                };
                own.push((agent.clone(), status.name.clone(), scope, status.state));
            }
        }
        for (agent, name, scope, state) in own {
            let mut server = McpServer::local(&name, "", &[]);
            server.command = None;
            let label = glint_agent::mcp::status::ServerStatus {
                name,
                state,
                scope: Scope::Glint,
                tools: Vec::new(),
            }
            .label(&agent);
            entries.push(McpEntry {
                server,
                origin: McpOrigin::AgentOwn {
                    agent: agent.clone(),
                    scope,
                },
                state: format!("{label} in {agent}"),
                agents: vec![format!("{agent}'s settings")],
                needs_sign_in: Vec::new(),
                tools: Vec::new(),
                tools_read: None,
                why: None,
                sign_in: None,
                keeps_access: Vec::new(),
            });
        }
        entries
    }

    /// One of Glint's servers as the open chats see it.
    fn mcp_entry(
        &self,
        server: McpServer,
        origin: McpOrigin,
        chats: &[Entity<AgentView>],
        cx: &App,
    ) -> McpEntry {
        let kept = chat_mcp::kept(cx);
        let name = agent_name(&server.name);
        let mut states = Vec::new();
        let mut agents = Vec::new();
        let mut needs_sign_in = Vec::new();
        let mut tools = Vec::new();
        let mut why = None;
        for chat in chats {
            let view = chat.read(cx);
            let agent = view.agent();
            let product = agent.product().to_owned();
            let line = |text: String| format!("{product}: {text}");
            if let Some(missing) = view
                .mcp_not_given()
                .into_iter()
                .find(|missing| missing.server == server.name || missing.server == name)
            {
                let text = line(missing.reason.clone());
                if !agents.contains(&text) {
                    agents.push(text);
                }
                why.get_or_insert(missing.reason);
                continue;
            }
            let Some(status) = view
                .mcp_statuses()
                .into_iter()
                .find(|status| status.scope == Scope::Glint && status.name == name)
            else {
                continue;
            };
            if tools.is_empty() {
                tools = status
                    .tools
                    .iter()
                    .map(|tool| (tool.name.clone(), tool.description.clone()))
                    .collect();
            }
            let text = if agent.speaks_acp() {
                line("given, Glint cannot see whether it connected".to_owned())
            } else {
                line(status.label(&product).to_lowercase())
            };
            if !agents.contains(&text) {
                agents.push(text);
            }
            if status.state == State::NeedsSignIn && !needs_sign_in.contains(&product) {
                needs_sign_in.push(product.clone());
            }
            let state = format!("{} in {product}", status.label(&product));
            if !states.contains(&state) {
                states.push(state);
            }
        }
        let mut tools_read = None;
        if tools.is_empty()
            && let Some(kept_tools) = kept.tools.get(&name)
        {
            tools = kept_tools.tools.clone();
            tools_read = Some(kept_tools.read);
        }
        if states.is_empty()
            && let Some(sign_in) = kept.needs_sign_in.get(&name)
        {
            states.push(format!("Needs sign-in in {}", sign_in.agent));
        }
        // Glint's sign-in: for yours, the store's and an allowed project server; an undecided
        // project server offers none.
        let signs_in = !matches!(
            origin,
            McpOrigin::AgentOwn { .. }
                | McpOrigin::Project(chat_mcp::ProjectChoice::Waiting)
                | McpOrigin::Project(chat_mcp::ProjectChoice::NotAllowed)
        );
        let reported = !needs_sign_in.is_empty() || kept.needs_sign_in.contains_key(&name);
        let sign_in = signs_in
            .then(|| chat_mcp::sign_in_status(&server, reported, cx))
            .flatten();
        // Open ACP chats keep the header they were given until they restart.
        let keeps_access = if sign_in == Some(chat_mcp::SignInStatus::SignedIn) {
            Vec::new()
        } else {
            chats
                .iter()
                .filter_map(|chat| {
                    let view = chat.read(cx);
                    let agent = view.agent();
                    // The header its session was given, not the list as it is now:
                    // after Sign Out the list has none, but the session keeps it.
                    let address = chat_mcp::sign_in_address(&server);
                    let holds = agent.speaks_acp()
                        && address.is_some()
                        && view.mcp_given_servers().iter().any(|given| {
                            given
                                .url
                                .as_deref()
                                .and_then(glint_agent::mcp::oauth::canonical_url)
                                == address
                                && view.session().mcp_header_given(&given.name).is_some()
                        });
                    holds.then(|| agent.product().to_owned())
                })
                .fold(Vec::new(), |mut out, agent| {
                    if !out.contains(&agent) {
                        out.push(agent);
                    }
                    out
                })
        };
        McpEntry {
            server,
            origin,
            state: states.join(" · "),
            agents,
            needs_sign_in,
            tools,
            tools_read,
            why,
            sign_in,
            keeps_access,
        }
    }

    /// Does what the window asked for.
    fn apply_mcp_outcome(
        &mut self,
        outcome: McpOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            McpOutcome::Toggle(name) => self.mcp_edit_entry(&name, cx, |entry| {
                entry.enabled = !entry.enabled;
            }),
            McpOutcome::ToggleTool(name, tool) => {
                self.mcp_edit_entry(&name, cx, |entry| {
                    match entry.disabled_tools.iter().position(|t| *t == tool) {
                        Some(at) => {
                            entry.disabled_tools.remove(at);
                        }
                        None => entry.disabled_tools.push(tool.clone()),
                    }
                })
            }
            McpOutcome::Answer(name, allowed) => self.answer_mcp_project_server(&name, allowed, cx),
            McpOutcome::SignIn(name) => {
                if let Some(server) = self.mcp_server_named(&name, cx) {
                    chat_mcp::start_sign_in(&server, cx);
                }
            }
            McpOutcome::SignOut(name) => {
                if let Some(address) = self
                    .mcp_server_named(&name, cx)
                    .as_ref()
                    .and_then(chat_mcp::sign_in_address)
                {
                    chat_mcp::sign_out(&address, cx);
                }
            }
            McpOutcome::UseToken(name) => {
                self.open_mcp_dialog(McpDialogMode::UseToken { server: name }, window, cx)
            }
            McpOutcome::Edit(name) => self.edit_mcp_server(&name, window, cx),
            McpOutcome::Remove(name) => self.remove_mcp_server(&name, cx),
            McpOutcome::Import(name, agent) => self.import_agent_server(&name, &agent, cx),
            McpOutcome::AddServer => self.open_mcp_dialog(McpDialogMode::add(), window, cx),
            McpOutcome::ImportServers => self.open_mcp_import(window, cx),
            McpOutcome::OpenExtension(id) => self.mcp_open_extension_page(&id, window, cx),
            McpOutcome::BrowseConnectors => self.mcp_show_connectors(window, cx),
        }
    }

    /// The entry of `glint.mcp.servers` named `name`, or as the agent knows it (a card may name it
    /// made safe for the agent); for an installed connector's server without one, an empty partial
    /// entry that will hold the person's changes.
    fn mcp_entry_named(&self, name: &str, cx: &App) -> Option<(String, McpServerSettings)> {
        let settings = config::settings(cx);
        let servers = &settings.glint.mcp_servers;
        let found = servers.get_key_value(name).or_else(|| {
            servers
                .iter()
                .find(|(glint, _)| agent_name(glint.as_str()) == name)
        });
        if let Some((name, entry)) = found {
            return Some((name.clone(), entry.clone()));
        }
        let config = chat_mcp::config(cx);
        config
            .store
            .keys()
            .find(|glint| glint.as_str() == name || agent_name(glint.as_str()) == name)
            .map(|glint| (glint.clone(), McpServerSettings::default()))
    }

    /// Changes the entry `name` of `glint.mcp.servers`.
    fn mcp_edit_entry(
        &mut self,
        name: &str,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut McpServerSettings),
    ) {
        let Some((name, mut entry)) = self.mcp_entry_named(name, cx) else {
            self.mcp_say(
                Notification::warning(format!("Glint kept no token for {name}")).message(
                    "A token goes on one of your servers. A project's server takes its \
                         token from the project's .mcp.json.",
                ),
                cx,
            );
            return;
        };
        let name = name.as_str();
        change(&mut entry);
        let value = glint_settings::import::mcp::to_settings_value(&entry);
        if let Err(error) = config::write_user_setting_entry(KEY, name, value, cx) {
            self.mcp_say(
                Notification::error(format!("Cannot change {name}"))
                    .message(format!("settings.json was left unchanged: {error}")),
                cx,
            );
        }
    }

    /// Allow or Don't Allow a server of this window's project.
    fn answer_mcp_project_server(&mut self, name: &str, allowed: bool, cx: &mut Context<Self>) {
        let Some(root) = self.mcp_root(cx) else {
            return;
        };
        let Some(server) = self
            .mcp()
            .project
            .as_ref()
            .and_then(|project| project.servers.iter().find(|s| s.name == name))
            .cloned()
        else {
            return;
        };
        chat_mcp::update_kept(cx, |kept| kept.answer(&root, &server, allowed));
    }

    /// `glint.mcp.resetProjectChoices`: forgets every answer about this project's servers.
    fn reset_mcp_project_choices(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.mcp_root(cx) else {
            return;
        };
        chat_mcp::update_kept(cx, |kept| kept.reset_project(&root));
        self.mcp_say(
            Notification::success("This project's MCP servers will ask again"),
            cx,
        );
    }

    /// Edit in settings.json: the user settings at the entry; `.mcp.json` for a project
    /// server. The file opens as a tab of this window.
    fn edit_mcp_server(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let yours = config::settings(cx).glint.mcp_servers.contains_key(name);
        let path = if yours {
            self.mcp_user_settings(cx)
        } else {
            self.mcp_root(cx)
                .map(|root| root.join(glint_settings::settings::mcp_json::MCP_JSON))
        };
        let Some(path) = path else {
            return;
        };
        let line = entry_line(&path, name);
        self.mcp_open_file(&path, line, window, cx);
    }

    /// The user's settings.json, made from the template when there is none.
    fn mcp_user_settings(&mut self, cx: &mut Context<Self>) -> Option<std::path::PathBuf> {
        // The configuration in use; else Glint's folder, as Settings finds the user's file.
        let Some(path) = cx
            .global::<config::AppConfig>()
            .paths()
            .cloned()
            .or_else(glint_settings::ConfigPaths::user)
            .map(|paths| paths.settings())
        else {
            self.mcp_say(Notification::warning("No configuration directory"), cx);
            return None;
        };
        match config::ensure_config_file(&path, config::SETTINGS_TEMPLATE) {
            Ok(path) => Some(path),
            Err(error) => {
                self.mcp_say(
                    Notification::error(format!("Cannot open {}", path.display()))
                        .message(error.to_string()),
                    cx,
                );
                None
            }
        }
    }

    /// Remove: the entry leaves the settings, its secrets the keychain.
    fn remove_mcp_server(&mut self, name: &str, cx: &mut Context<Self>) {
        let entry = config::settings(cx).glint.mcp_servers.get(name).cloned();
        if let Err(error) = config::remove_user_setting_entry(KEY, name, cx) {
            self.mcp_say(
                Notification::error(format!("Cannot remove {name}"))
                    .message(format!("settings.json was left unchanged: {error}")),
                cx,
            );
            return;
        }
        if let Some(server) = entry.and_then(|entry| {
            let on = McpServerSettings {
                enabled: true,
                ..entry
            };
            chat_mcp::from_settings(name, &on)
        }) {
            mcp_secrets::forget(name, &chat_mcp::secret_names(&server), cx);
        }
        self.mcp_say(Notification::success(format!("Removed {name}")), cx);
    }

    /// Import from an agent's own row: the entry `name` from `agent`'s own file, read in
    /// the background. One of yours of that name is never replaced: the person removes
    /// or renames theirs first.
    fn import_agent_server(&mut self, name: &str, agent: &str, cx: &mut Context<Self>) {
        if config::settings(cx).glint.mcp_servers.contains_key(name) {
            self.mcp_say(
                Notification::warning(format!("You already have a server named {name}"))
                    .message("Glint left yours as it is. Remove or rename it to import this one."),
                cx,
            );
            return;
        }
        let Some(home) = self.mcp_home() else {
            self.mcp_say(
                Notification::warning(format!("Glint could not find {name} in {agent}'s files")),
                cx,
            );
            return;
        };
        let root = self.mcp_root(cx);
        let (name, agent) = (name.to_owned(), agent.to_owned());
        let read = {
            let (name, agent) = (name.clone(), agent.clone());
            cx.background_spawn(async move { agent_server(&home, root.as_deref(), &name, &agent) })
        };
        cx.spawn(async move |this, cx| {
            let found = read.await;
            (this.update(cx, |this, cx| {
                let Some(entry) = found else {
                    this.mcp_say(
                        Notification::warning(format!(
                            "Glint could not find {name} in {agent}'s files"
                        )),
                        cx,
                    );
                    return;
                };
                // The settings may have changed while the file was read.
                if config::settings(cx).glint.mcp_servers.contains_key(&name) {
                    this.mcp_say(
                        Notification::warning(format!("You already have a server named {name}"))
                            .message(
                                "Glint left yours as it is. Remove or rename it to import this one.",
                            ),
                        cx,
                    );
                    return;
                }
                this.add_mcp_servers(vec![(name, entry, None)], cx);
            })).ok();
        })
        .detach();
    }

    /// The home folder the agents' files are read from.
    fn mcp_home(&self) -> Option<std::path::PathBuf> {
        self.mcp_ref().home.clone().or_else(dirs::home_dir)
    }

    /// Reads the agents' files under `home` instead of the person's home (tests).
    fn set_mcp_home(&mut self, home: std::path::PathBuf) {
        self.mcp().home = Some(home);
    }

    /// Writes `servers` into `glint.mcp.servers`, each with its ticked secrets moved to
    /// the keychain first (`None`: as the secret rules tick them). A secret the keychain
    /// refuses leaves that server unwritten, and says so.
    fn add_mcp_servers(
        &mut self,
        servers: Vec<(
            String,
            McpServerSettings,
            Option<Vec<glint_settings::import::mcp::SecretPlace>>,
        )>,
        cx: &mut Context<Self>,
    ) {
        for (name, entry, ticked) in servers {
            let ticked = ticked.unwrap_or_else(|| {
                glint_settings::import::mcp::secret_values(&entry)
                    .into_iter()
                    .filter(|value| value.ticked && value.movable)
                    .map(|value| value.place)
                    .collect()
            });
            let mut secrets = Vec::new();
            let written = glint_settings::import::mcp::keep_secrets(
                &entry,
                &ticked,
                |secret, value| -> Result<(), ()> {
                    secrets.push((secret.to_owned(), value.to_owned()));
                    Ok(())
                },
            );
            let Ok(written) = written else {
                continue;
            };
            let keep = mcp_secrets::keep(&name, secrets, cx);
            cx.spawn(async move |this, cx| {
                let kept = keep.await;
                this.update(cx, |this, cx| match kept {
                    Ok(()) => {
                        let value = glint_settings::import::mcp::to_settings_value(&written);
                        match config::write_user_setting_entry(KEY, &name, value, cx) {
                            Ok(()) => {
                                this.mcp_say(Notification::success(format!("Added {name}")), cx)
                            }
                            Err(error) => this.mcp_say(
                                Notification::error(format!("Cannot add {name}"))
                                    .message(format!("settings.json was left unchanged: {error}")),
                                cx,
                            ),
                        }
                    }
                    Err(error) => this.mcp_say(
                        Notification::error(format!("Cannot add {name}")).message(format!(
                            "The keychain did not keep its secret, so settings.json was left \
                             unchanged: {error:#}"
                        )),
                        cx,
                    ),
                })
                .ok();
            })
            .detach();
        }
    }

    /// Use a Token…: the token goes to the keychain as the server's `${secret:<name>}`,
    /// the entry gets the header and `signIn: "token"`.
    fn use_mcp_token(&mut self, name: &str, header: &str, token: &str, cx: &mut Context<Self>) {
        let Some((name, mut entry)) = self.mcp_entry_named(name, cx) else {
            self.mcp_say(
                Notification::warning(format!("Glint kept no token for {name}")).message(
                    "A token goes on one of your servers. A project's server takes its \
                         token from the project's .mcp.json.",
                ),
                cx,
            );
            return;
        };
        let name = name.as_str();
        let place = glint_settings::import::mcp::SecretPlace::Header(header.to_owned());
        let secret = glint_settings::import::mcp::secret_name(&place);
        let reference = format!("${{secret:{secret}}}");
        // A connector says where the token goes in its header ("Sentry-Bearer {token}").
        let template = glint_extensions_ui::connectors::connector_of(name, cx)
            .and_then(|(_, server)| server.sign_in.and_then(|sign_in| sign_in.token))
            .filter(|token| token.header.eq_ignore_ascii_case(header))
            .map(|token| token.value);
        let value = match template {
            Some(template) => template.replace("{token}", &reference),
            None if header.eq_ignore_ascii_case("authorization") => format!("Bearer {reference}"),
            None => reference,
        };
        entry.headers.insert(header.to_owned(), value);
        entry.sign_in = Some(glint_settings::settings::McpSignIn::Token);
        let keep = mcp_secrets::keep(name, vec![(secret, token.to_owned())], cx);
        let name = name.to_owned();
        cx.spawn(async move |this, cx| {
            let kept = keep.await;
            this.update(cx, |this, cx| {
                if let Err(error) = kept {
                    this.mcp_say(
                        Notification::error(format!("Cannot keep the token for {name}"))
                            .message(format!("{error:#}")),
                        cx,
                    );
                    return;
                }
                let value = glint_settings::import::mcp::to_settings_value(&entry);
                if let Err(error) = config::write_user_setting_entry(KEY, &name, value, cx) {
                    this.mcp_say(
                        Notification::error(format!("Cannot change {name}"))
                            .message(format!("settings.json was left unchanged: {error}")),
                        cx,
                    );
                }
            })
            .ok();
        })
        .detach();
    }

    /// Opens an MCP dialog: Add Server…, Import…, Use a Token….
    fn open_mcp_dialog(
        &mut self,
        mode: McpDialogMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_mcp_servers(window, cx);
        let before = window.focused(cx);
        let dialog = cx.new(|cx| McpDialog::new(mode, window, cx));
        let done = cx.subscribe_in(
            &dialog,
            window,
            |this, _, event: &McpDialogEvent, window, cx| {
                if let Some((_, before, _)) = this.mcp().dialog.take()
                    && let Some(before) = before
                {
                    window.focus(&before, cx);
                }
                match event {
                    McpDialogEvent::Add(servers) => this.add_mcp_servers(servers.clone(), cx),
                    McpDialogEvent::Token {
                        server,
                        header,
                        token,
                    } => this.use_mcp_token(server, header, token, cx),
                    McpDialogEvent::Connector { id, values, kept } => {
                        glint_extensions_ui::connectors::set_values(
                            id,
                            values.clone(),
                            kept.clone(),
                            cx,
                        );
                        this.mcp_install(id, cx);
                    }
                    McpDialogEvent::Registry { name, install } => {
                        this.install_registry_server(name, (**install).clone(), cx)
                    }
                    McpDialogEvent::Cancelled => {}
                }
                cx.notify();
            },
        );
        dialog.update(cx, |dialog, cx| dialog.take_focus(window, cx));
        self.mcp().dialog = Some((dialog, before, done));
        cx.notify();
    }

    /// `glint.mcp.importServers`: what the other apps have, read in the background.
    fn open_mcp_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(home) = self.mcp_home() else {
            return;
        };
        let yours = config::settings(cx).glint.mcp_servers.clone();
        let root = self.mcp_root(cx);
        let found = cx.background_spawn(async move {
            glint_settings::import::mcp::find_servers(
                &home,
                glint_platform::Platform::native(),
                root.as_deref(),
                &yours,
            )
        });
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            this.update_in(cx, |this, window, cx| {
                this.open_mcp_dialog(McpDialogMode::Import(found), window, cx)
            })
            .ok();
        })
        .detach();
    }

    /// The dialog over the window, when one is open.
    fn render_mcp(&self) -> Option<gpui_kit::AnyElement> {
        use gpui_kit::IntoElement as _;
        self.mcp_ref()
            .dialog
            .as_ref()
            .map(|(dialog, _, _)| dialog.clone().into_any_element())
    }

    /// Whether the dialog is open (the window stays out of its way).
    fn mcp_picker_entity(&self) -> Option<Entity<Picker<McpPicker>>> {
        self.mcp_ref()
            .picker
            .as_ref()
            .map(|(picker, _, _)| picker.clone())
    }

    /// The commands the window's and the cards' buttons run, with the server's name.
    fn run_mcp_server_command(
        &mut self,
        command: &str,
        server: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            "glint.mcp.signIn" => {
                self.apply_mcp_outcome(McpOutcome::SignIn(server.into()), window, cx)
            }
            "glint.mcp.useToken" => self.open_mcp_dialog(
                McpDialogMode::UseToken {
                    server: server.to_owned(),
                },
                window,
                cx,
            ),
            "glint.mcp.signOut" => {
                self.apply_mcp_outcome(McpOutcome::SignOut(server.into()), window, cx)
            }
            "glint.mcp.allowProjectServer" => {
                self.mcp_answer_any(server, true, window, cx);
            }
            "glint.mcp.denyProjectServer" => {
                self.mcp_answer_any(server, false, window, cx);
            }
            "glint.mcp.toggleForChat" => {
                if let Some(chat) = self.mcp_active_chat(window, cx) {
                    chat.update(cx, |view, cx| view.toggle_mcp_for_chat(server, cx));
                }
            }
            "glint.mcp.removeServer" => self.remove_mcp_server(server, cx),
            "glint.mcp.editServer" => self.edit_mcp_server(server, window, cx),
            _ => {}
        }
    }

    /// Allow or Don't Allow through a chat of this project (it has read `.mcp.json`),
    /// else through the window's own read.
    fn mcp_answer_any(
        &mut self,
        server: &str,
        allowed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(chat) = self.mcp_active_chat(window, cx) {
            let known = chat
                .read(cx)
                .project_mcp_servers(cx)
                .iter()
                .any(|(project, _)| project.name == server);
            if known {
                chat.update(cx, |view, cx| {
                    view.answer_project_server(server, allowed, cx)
                });
                return;
            }
        }
        self.answer_mcp_project_server(server, allowed, cx);
    }
}

impl McpWindow for Workspace {
    fn mcp(&mut self) -> &mut McpState {
        &mut self.mcp
    }

    fn mcp_ref(&self) -> &McpState {
        &self.mcp
    }

    fn mcp_root(&self, cx: &App) -> Option<std::path::PathBuf> {
        self.root(cx)
    }

    fn mcp_chats(&self, cx: &App) -> Vec<Entity<AgentView>> {
        self.items_of::<AgentItem>(cx)
            .iter()
            .map(|item| item.read(cx).tool().clone())
            .collect()
    }

    fn mcp_say(&mut self, notification: Notification, cx: &mut Context<Self>) {
        self.notify(notification, cx);
    }

    fn mcp_animate(&self) -> bool {
        self.options.animate
    }

    fn mcp_clear_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_agents_picker(window, cx);
        self.close_popup(window, cx);
        self.clear_overlay(window, cx);
    }

    fn mcp_focus_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_editor(window, cx);
    }

    fn mcp_open_file(
        &mut self,
        path: &std::path::Path,
        line: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let position = line.map(|line| (line, 0));
        self.open_path(
            path,
            glint_base::item::OpenMode::Permanent,
            position,
            window,
            cx,
        );
    }

    fn mcp_open_extension_page(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_extension_page(
            glint_extensions_ui::extensions_picker::ExtensionRef::Glint(id.to_owned()),
            false,
            window,
            cx,
        );
    }

    fn mcp_show_connectors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_connectors(window, cx);
    }

    fn mcp_install(&mut self, id: &str, cx: &mut Context<Self>) {
        self.install_from_store(id, true, cx);
    }

    fn mcp_show_registry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        super::extensions_window::ExtensionsWindow::show_registry(self, window, cx);
    }

    fn mcp_retry_registry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        super::extensions_window::ExtensionsWindow::retry_registry(self, window, cx);
    }
}

/// The entry a registry server's install writes into `glint.mcp.servers`.
fn registry_entry(install: &glint_agent::mcp::registry::Install) -> McpServerSettings {
    use glint_agent::mcp::Transport;
    use glint_settings::settings::McpTransport;
    let server = &install.server;
    McpServerSettings {
        transport: match server.transport {
            Transport::Stdio => None,
            Transport::Http => Some(McpTransport::Http),
            Transport::Sse => Some(McpTransport::Sse),
        },
        command: server
            .command
            .clone()
            .filter(|_| !server.transport.is_remote()),
        args: server.args.clone(),
        env: server.env.clone(),
        url: server.url.clone(),
        headers: server.headers.clone(),
        sign_in: None,
        enabled: true,
        disabled_tools: Vec::new(),
        from: Some(install.from.clone()),
    }
}

/// The MCP side of a project window, as callers outside this module (tests, screenshots)
/// call it.
impl Workspace {
    /// `glint.mcp.showServers`: the MCP Servers window, or closes it.
    pub fn open_mcp_servers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        McpWindow::open_mcp_servers(self, window, cx)
    }

    /// Closes the MCP Servers window.
    pub fn close_mcp_servers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        McpWindow::close_mcp_servers(self, window, cx)
    }

    /// The open MCP Servers window (tests).
    pub fn mcp_servers_picker(&self) -> Option<&Entity<Picker<McpPicker>>> {
        McpWindow::mcp_servers_picker(self)
    }

    /// The open MCP dialog (tests).
    pub fn mcp_dialog(&self) -> Option<&Entity<McpDialog>> {
        McpWindow::mcp_dialog(self)
    }

    /// The window's rows: yours (on, then off), the project's, then the agents' own.
    pub fn mcp_entries(&self, cx: &App) -> Vec<McpEntry> {
        McpWindow::mcp_entries(self, cx)
    }

    /// Does what the window asked for.
    pub fn apply_mcp_outcome(
        &mut self,
        outcome: McpOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        McpWindow::apply_mcp_outcome(self, outcome, window, cx)
    }

    /// Reads the agents' files under `home` instead of the person's home (tests).
    pub fn set_mcp_home(&mut self, home: std::path::PathBuf) {
        McpWindow::set_mcp_home(self, home)
    }

    /// Opens an MCP dialog: Add Server…, Import…, Use a Token….
    pub fn open_mcp_dialog(
        &mut self,
        mode: McpDialogMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        McpWindow::open_mcp_dialog(self, mode, window, cx)
    }

    /// `glint.mcp.importServers`: what the other apps have, read in the background.
    pub fn open_mcp_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        McpWindow::open_mcp_import(self, window, cx)
    }

    /// Install of the store's connector `id`: its settings' form first when it has any.
    pub fn install_connector(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        McpWindow::mcp_install_connector(self, id, window, cx)
    }

    /// The MCP Servers window with the server `name` selected (a connector's Show in MCP
    /// Servers).
    pub fn show_mcp_server(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.mcp.picker.is_none() {
            McpWindow::open_mcp_servers(self, window, cx);
        }
        if let Some((picker, _, _)) = &self.mcp.picker {
            picker.update(cx, |picker, cx| {
                picker.delegate.select(name);
                cx.notify();
            });
        }
    }

    /// The commands the window's and the cards' buttons run, with the server's name.
    pub fn run_mcp_server_command(
        &mut self,
        command: &str,
        server: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        McpWindow::run_mcp_server_command(self, command, server, window, cx)
    }

    /// `glint.mcp.resetProjectChoices`: forgets every answer about this project's servers.
    pub fn reset_mcp_project_choices(&mut self, cx: &mut Context<Self>) {
        McpWindow::reset_mcp_project_choices(self, cx)
    }

    /// The dialog over the window, when one is open.
    pub(super) fn render_mcp(&self) -> Option<gpui_kit::AnyElement> {
        McpWindow::render_mcp(self)
    }

    /// The open MCP Servers window, to draw.
    pub(super) fn mcp_picker_entity(&self) -> Option<Entity<Picker<McpPicker>>> {
        McpWindow::mcp_picker_entity(self)
    }
}

/// The entry `name` from `agent`'s own file under `home`: the source of that name (an
/// agent Import has no source for: the first source that has `name`), with `from` set.
fn agent_server(
    home: &std::path::Path,
    project: Option<&std::path::Path>,
    name: &str,
    agent: &str,
) -> Option<McpServerSettings> {
    use glint_settings::import::mcp::McpSource;
    let platform = glint_platform::Platform::native();
    let own = McpSource::ALL
        .into_iter()
        .find(|source| source.name() == agent);
    let sources: Vec<McpSource> = match own {
        Some(source) => vec![source],
        None => McpSource::ALL.to_vec(),
    };
    sources.into_iter().find_map(|source| {
        let text = std::fs::read_to_string(source.path(home, platform)).ok()?;
        let (_, mut entry) = source
            .read(&text, project)
            .ok()?
            .into_iter()
            .find(|(found, _)| found == name)?;
        entry.from = Some(format!("import:{}", source.id()));
        Some(entry)
    })
}

/// The 0-based line of the entry `name` in a settings file or `.mcp.json`.
fn entry_line(path: &std::path::Path, name: &str) -> Option<u32> {
    let text = std::fs::read_to_string(path).ok()?;
    let quoted = format!("\"{name}\"");
    let start = text
        .find("\"glint.mcp.servers\"")
        .or_else(|| text.find("\"mcpServers\""))
        .unwrap_or(0);
    let at = text[start..].find(&quoted)? + start;
    u32::try_from(text[..at].matches('\n').count()).ok()
}
