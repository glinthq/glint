//! Connectors: store extensions that give MCP servers. An installed, enabled connector's servers
//! join the person's list as **From the store**; their definition stays in the extension, and
//! `glint.mcp.servers.<name>` holds only what the person changes
//! ([`glint_agent_ui::agent::mcp::changes`]).
//!
//! What a connector says before and after it is installed is in [`crate::connector_words`].

use std::collections::{BTreeMap, BTreeSet};

use glint_agent::mcp::{McpServer, Origin, SignIn, Transport};
use glint_extensions::glint::manifest::{McpProgram, McpRun, McpServerContribution, McpSignInSpec};
use glint_extensions::glint::{Installed, System};
use glint_l10n::tr;
use gpui_kit::{App, Global};

use crate::connector_words::{NextStep, next_step};
use glint_base::notifications::Notification;

/// The settings' key of the person's servers.
const KEY: &str = "glint.mcp.servers";

/// A server an installed connector gives.
#[derive(Clone, Debug, PartialEq)]
pub struct StoreServer {
    /// The server as Glint's list has it, origin [`Origin::Store`].
    pub server: McpServer,
    /// The extension's id.
    pub extension: String,
}

/// The servers of every installed connector that is not turned off
/// (`glint.extensions.disabled`, the person's list: servers are the person's, in every
/// project) nor being uninstalled, in install order.
pub fn store_servers(cx: &App) -> Vec<StoreServer> {
    let off = glint_base::extensions::disabled(cx);
    let removing = glint_base::extensions::removing(cx);
    let system = System::native();
    let mut out = Vec::new();
    for listed in glint_base::extensions::glint_extensions(cx).iter() {
        let Ok(installed) = &listed.extension else {
            continue;
        };
        let id = &installed.manifest.id;
        if off.user.contains(id) || removing.contains(id) {
            continue;
        }
        for contribution in &installed.manifest.mcp_servers {
            if let Some(server) = to_server(contribution, installed, system) {
                out.push(StoreServer {
                    server,
                    extension: id.clone(),
                });
            }
        }
    }
    out
}

/// `contribution` of `installed` as a server of Glint's list, on `system`. A download
/// this system has no build of gives none.
pub fn to_server(
    contribution: &McpServerContribution,
    installed: &Installed,
    system: Option<System>,
) -> Option<McpServer> {
    let mut server = match &contribution.run {
        McpRun::Remote { url, sse } => {
            let transport = if *sse {
                Transport::Sse
            } else {
                Transport::Http
            };
            McpServer::remote(&contribution.name, transport, url)
        }
        McpRun::Local { program, args } => {
            let (command, mut first) = match program {
                McpProgram::Npx(spec) => ("npx".to_owned(), vec!["-y".to_owned(), spec.clone()]),
                McpProgram::Uvx(spec) => ("uvx".to_owned(), vec![spec.clone()]),
                McpProgram::Download(name) => {
                    let download = installed.manifest.download(name)?;
                    let resolved = glint_extensions::glint::download::resolve(
                        download,
                        system?,
                        &Default::default(),
                    )
                    .ok()?;
                    let path = resolved.program.split('/').fold(
                        installed.downloads.join(name).join(&resolved.version),
                        |path, part| path.join(part),
                    );
                    let path = path.to_string_lossy().into_owned();
                    if download.runs_with_node {
                        ("node".to_owned(), vec![path])
                    } else {
                        (path, Vec::new())
                    }
                }
            };
            first.extend(args.iter().cloned());
            McpServer {
                args: first,
                ..McpServer::local(&contribution.name, &command, &[])
            }
        }
    };
    server.origin = Origin::Store;
    server.sign_in = Some(match &contribution.sign_in {
        Some(McpSignInSpec { oauth: true, .. }) => SignIn::Oauth,
        Some(McpSignInSpec { token: Some(_), .. }) => SignIn::Token,
        _ => SignIn::None,
    });
    Some(server)
}

/// The connector of the server `name` of Glint's list, if one gives it: its extension's
/// id and the contribution.
pub fn connector_of(name: &str, cx: &App) -> Option<(Installed, McpServerContribution)> {
    glint_base::extensions::glint_extensions(cx)
        .iter()
        .filter_map(|listed| listed.extension.as_ref().ok())
        .find_map(|installed| {
            installed
                .manifest
                .mcp_servers
                .iter()
                .find(|server| server.name == name)
                .map(|server| (installed.clone(), server.clone()))
        })
}

/// The settings a connector's form gives, as its partial entry keeps them: a local
/// server's variables and a remote one's headers, each secret one in `kept` as
/// `${secret:<id>}` (its value goes to the keychain). `values` are by setting id.
pub fn entry_of_settings(
    server: &McpServerContribution,
    values: &BTreeMap<String, String>,
    kept: &BTreeSet<String>,
) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let mut env = BTreeMap::new();
    let mut headers = BTreeMap::new();
    for setting in &server.settings {
        let Some(value) = values.get(&setting.id).filter(|v| !v.is_empty()) else {
            continue;
        };
        let value = if setting.secret && kept.contains(&setting.id) {
            format!("${{secret:{}}}", setting.id)
        } else {
            value.clone()
        };
        if let Some(name) = &setting.env {
            env.insert(name.clone(), value);
        } else if let Some(name) = &setting.header {
            headers.insert(name.clone(), value);
        }
    }
    (env, headers)
}

/// The installed extension `id`, to [`forget`] once its uninstall has ended.
pub fn installed_extension(id: &str, cx: &App) -> Option<Installed> {
    glint_base::extensions::glint_extensions(cx)
        .iter()
        .filter_map(|listed| listed.extension.as_ref().ok())
        .find(|installed| installed.manifest.id == id)
        .cloned()
}

/// Takes an uninstalled connector's servers away: the keychain's secrets their partial
/// entries name and its settings keep, then the partial entries themselves. A whole
/// entry of the person's own of the same name is theirs, not the connector's: it stays,
/// with its secrets.
pub fn forget(installed: &Installed, cx: &mut App) {
    let id = &installed.manifest.id;
    let settings = glint_base::config::settings(cx);
    for server in &installed.manifest.mcp_servers {
        let entry = settings.glint.mcp_servers.get(&server.name);
        if entry.is_some_and(|entry| !entry.is_partial()) {
            continue;
        }
        let mut names: Vec<String> = server
            .settings
            .iter()
            .filter(|setting| setting.secret)
            .map(|setting| setting.id.clone())
            .collect();
        if server.sign_in.as_ref().is_some_and(|s| s.token.is_some()) {
            names.push(TOKEN_SECRET.to_owned());
        }
        if let Some(entry) = entry {
            let partial = glint_agent_ui::agent::mcp::from_partial(&server.name, entry);
            for name in glint_agent_ui::agent::mcp::secret_names(&partial) {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        crate::mcp_secrets::forget(&server.name, &names, cx);
        if entry.is_some()
            && let Err(error) = glint_base::config::remove_user_setting_entry(KEY, &server.name, cx)
        {
            log::warn!("uninstalling {id}: leaving {}: {error}", server.name);
        }
    }
}

/// The name of the secret a connector's token is kept under.
pub const TOKEN_SECRET: &str = "token";

/// What a connector's form gave, waiting for its install to end, and the token dialog a
/// token-only connector's install asks a window to open.
#[derive(Default)]
struct Waiting {
    /// By extension id: the values typed, by setting id, and the secret ones kept.
    values: BTreeMap<String, (BTreeMap<String, String>, BTreeSet<String>)>,
    /// The server whose token the window that asked should ask for.
    token: Option<String>,
}

impl Global for Waiting {}

fn waiting(cx: &mut App) -> &mut Waiting {
    cx.default_global::<Waiting>()
}

/// The store's connector `id`, as this Glint would install it: its name and its first
/// server. `None` when the store's list does not have it, or it is no connector.
pub fn store_connector(id: &str, cx: &App) -> Option<(String, McpServerContribution)> {
    let index = crate::extensions_store::peek(cx)?
        .lookup
        .as_ref()?
        .index
        .as_ref()?;
    let system = System::native()?;
    match index.choose(id, &glint_base::extensions::host(), system) {
        glint_extensions::store::Choice::Install { manifest, .. } => {
            let name = manifest.name.clone();
            manifest
                .mcp_servers
                .into_iter()
                .next()
                .map(|server| (name, server))
        }
        _ => None,
    }
}

/// Whether the extension `id` is installed (an update is no connector's Install).
pub fn is_installed(id: &str, cx: &App) -> bool {
    glint_base::extensions::glint_extensions(cx)
        .iter()
        .filter_map(|listed| listed.extension.as_ref().ok())
        .any(|installed| installed.manifest.id == id)
}

/// Keeps what the form of connector `id` gave until its install ends.
pub fn set_values(
    id: &str,
    values: BTreeMap<String, String>,
    kept: BTreeSet<String>,
    cx: &mut App,
) {
    waiting(cx).values.insert(id.to_owned(), (values, kept));
}

/// Drops what the form of connector `id` gave: its install did not end in an install.
pub fn drop_values(id: &str, cx: &mut App) {
    waiting(cx).values.remove(id);
}

/// The server whose token a window should ask for now, taken: a token-only connector was
/// just installed.
pub fn take_token_ask(cx: &mut App) -> Option<String> {
    waiting(cx).token.take()
}

/// A connector was installed: what its form gave goes to its partial entries and the keychain, and
/// the notification says what comes next. `None` for an extension that is no connector.
pub fn installed(installed: &Installed, cx: &mut App) -> Option<Notification> {
    if !installed.manifest.is_connector() {
        return None;
    }
    // Only an install a connector's Install started (not an update) says what comes next.
    let (values, kept) = waiting(cx).values.remove(&installed.manifest.id)?;
    for server in &installed.manifest.mcp_servers {
        write_settings(server, &values, &kept, cx);
    }
    let server = installed.manifest.mcp_servers.first()?;
    let locale = glint_ui::locale(cx);
    let name = &installed.manifest.name;
    let title = tr!(
        locale,
        "{name} {version} is installed.",
        name = name,
        version = installed.manifest.version
    );
    let show = tr!(locale, "Show in MCP Servers");
    let use_token = tr!(locale, "Use a Token…");
    Some(match next_step(server, name, locale) {
        NextStep::OauthOrToken(text) => Notification::success(title)
            .message(text)
            .action_with(show, "glint.mcp.showServers", server.name.clone())
            .secondary_with(use_token, "glint.mcp.useToken", server.name.clone()),
        NextStep::OauthOnly(text) => Notification::success(title).message(text).action_with(
            show,
            "glint.mcp.showServers",
            server.name.clone(),
        ),
        NextStep::Token => {
            waiting(cx).token = Some(server.name.clone());
            Notification::success(title)
                .message(tr!(locale, "It signs in with a token."))
                .action_with(use_token, "glint.mcp.useToken", server.name.clone())
                .secondary_with(show, "glint.mcp.showServers", server.name.clone())
        }
        NextStep::Nothing => Notification::success(title).action_with(
            show,
            "glint.mcp.showServers",
            server.name.clone(),
        ),
    })
}

/// Writes what the form gave for `server` into its partial entry, the secret values kept
/// to the keychain first; nothing when the form gave nothing.
fn write_settings(
    server: &McpServerContribution,
    values: &BTreeMap<String, String>,
    kept: &BTreeSet<String>,
    cx: &mut App,
) {
    let (env, headers) = entry_of_settings(server, values, kept);
    if env.is_empty() && headers.is_empty() {
        return;
    }
    let mut entry = glint_base::config::settings(cx)
        .glint
        .mcp_servers
        .get(&server.name)
        .cloned()
        .unwrap_or_default();
    entry.env.extend(env);
    entry.headers.extend(headers);
    let secrets: Vec<(String, String)> = server
        .settings
        .iter()
        .filter(|setting| setting.secret && kept.contains(&setting.id))
        .filter_map(|setting| {
            values
                .get(&setting.id)
                .map(|value| (setting.id.clone(), value.clone()))
        })
        .collect();
    let name = server.name.clone();
    let keep = crate::mcp_secrets::keep(&name, secrets, cx);
    cx.spawn(async move |cx| {
        let kept = keep.await;
        cx.update(|cx| {
            // A refused secret leaves the settings as they were: the entry would name a
            // secret the keychain does not have.
            let written = kept.and_then(|()| {
                let value = glint_settings::import::mcp::to_settings_value(&entry);
                glint_base::config::write_user_setting_entry(KEY, &name, value, cx)
            });
            if let Err(error) = written {
                let locale = glint_ui::locale(cx);
                let state = crate::extensions_store::state(cx);
                state.notices.push(
                    Notification::error(tr!(
                        locale,
                        "Cannot keep the settings of {name}",
                        name = name
                    ))
                    .message(format!("{error:#}")),
                );
                crate::extensions_store::changed(cx);
            }
        });
    })
    .detach();
}
