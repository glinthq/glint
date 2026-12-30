//! The person's MCP servers for every chat: `glint.mcp.servers` as Glint's list, with the installed
//! connectors', each entry's `${secret:…}` read from the system keychain ([`crate::mcp_secrets`]),
//! its `${env:…}` as the terminal has them, and the programs the local servers run found. Kept in
//! [`McpConfig`] and built again as the settings change.

use std::collections::BTreeMap;

use glint_agent_ui::agent::mcp::{self, McpConfig};
use gpui_kit::{App, AppContext as _};

use crate::mcp_secrets::secret_item;
use glint_base::github;

/// Builds the list from the settings now, keeping what was read already; then reads the
/// secrets and finds the programs not known yet, and sets the list again with them.
pub fn sync(cx: &mut App) {
    let settings = glint_base::config::settings(cx);
    let yours: Vec<_> = settings
        .glint
        .mcp_servers
        .iter()
        .filter_map(|(name, entry)| mcp::from_settings(name, entry))
        .collect();
    // The entries that are off, for the window: they go to no agent.
    let mut disabled: Vec<_> = settings
        .glint
        .mcp_servers
        .iter()
        .filter(|(_, entry)| !entry.enabled && !entry.is_partial())
        .filter_map(|(name, entry)| {
            let on = glint_settings::settings::McpServerSettings {
                enabled: true,
                ..entry.clone()
            };
            mcp::from_settings(name, &on)
        })
        .collect();
    let from: BTreeMap<String, String> = settings
        .glint
        .mcp_servers
        .iter()
        .filter_map(|(name, entry)| Some((name.clone(), entry.from.clone()?)))
        .collect();
    // Installed connectors' servers join the list, the person's changes over them.
    let store = crate::connectors::store_servers(cx);
    let changes: BTreeMap<String, _> = settings
        .glint
        .mcp_servers
        .iter()
        .filter(|(_, entry)| entry.is_partial())
        .map(|(name, entry)| (name.clone(), mcp::changes(entry)))
        .collect();
    let off_names: Vec<String> = disabled.iter().map(|server| server.name.clone()).collect();
    let store_list: Vec<_> = store.iter().map(|s| s.server.clone()).collect();
    let joined = glint_agent::mcp::handover::join_store(&yours, &off_names, &store_list, &changes);
    let servers = joined.on;
    disabled.extend(joined.off);
    let notes: Vec<String> = joined.problems.into_iter().map(|p| p.message).collect();
    // While the extensions are still being read no connector gives anything yet: the
    // notes wait for them.
    if !glint_base::extensions::glint_extensions_pending(cx) {
        report_notes(&notes, cx);
    }
    let store: BTreeMap<String, String> = store
        .into_iter()
        .map(|s| (s.server.name, s.extension))
        .collect();
    let project_servers = settings.glint.mcp_project_servers;
    let before = mcp::config(cx);
    let wanted: Vec<(String, String)> = servers
        .iter()
        .flat_map(|server| {
            mcp::secret_names(server)
                .into_iter()
                .map(|name| (server.name.clone(), name))
        })
        .collect();
    let commands = mcp::commands_to_find(&servers);
    let mut names: Vec<String> = Vec::new();
    for name in servers.iter().flat_map(mcp::env_names) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let secrets: BTreeMap<_, _> = before
        .secrets
        .into_iter()
        .filter(|(key, _)| wanted.contains(key))
        .collect();
    let found: BTreeMap<_, _> = before
        .found
        .into_iter()
        .filter(|(command, _)| commands.contains(command))
        .collect();
    let env: BTreeMap<_, _> = before
        .env
        .into_iter()
        .filter(|(name, _)| names.contains(name))
        .collect();
    let to_ask: Vec<String> = names
        .into_iter()
        .filter(|name| !env.contains_key(name))
        .collect();
    let to_read: Vec<(String, String)> = wanted
        .into_iter()
        .filter(|key| !secrets.contains_key(key))
        .collect();
    let to_find: Vec<String> = commands
        .into_iter()
        .filter(|command| !found.contains_key(command))
        .collect();
    let loading = !(to_read.is_empty() && to_find.is_empty() && to_ask.is_empty());
    mcp::set_config(
        McpConfig {
            servers,
            secrets,
            found,
            env,
            loading,
            project_servers,
            disabled,
            from,
            store,
            notes,
            sign_ins: glint_base::mcp_oauth::sign_ins(cx),
        },
        cx,
    );
    if !loading {
        return;
    }
    let keychain = github::keychain(cx);
    let reads: Vec<_> = to_read
        .into_iter()
        .map(|(server, name)| {
            let read = keychain.read(&secret_item(&server, &name), cx);
            ((server, name), read)
        })
        .collect();
    // Finding a program, and the variables, ask the login shell: not on the UI thread.
    let finding = cx.background_spawn(async move {
        let found = to_find
            .into_iter()
            .map(|command| {
                let path = glint_agent::process::find_command(&command);
                (command, path)
            })
            .collect::<Vec<_>>();
        let env = if to_ask.is_empty() {
            BTreeMap::new()
        } else {
            glint_lint::login_vars(&to_ask)
        };
        (found, env)
    });
    cx.spawn(async move |cx| {
        let mut secrets = Vec::new();
        for (key, read) in reads {
            match read.await {
                Ok(Some((_, value))) => match String::from_utf8(value) {
                    Ok(value) => secrets.push((key, value)),
                    Err(_) => log::warn!("MCP server {}: secret {} is not text", key.0, key.1),
                },
                // Not kept: the server is left out with "<NAME> is not set".
                Ok(None) => {}
                Err(error) => {
                    log::warn!("MCP server {}: reading secret {}: {error}", key.0, key.1)
                }
            }
        }
        let (found, env) = finding.await;
        cx.update(|cx| {
            let mut config = mcp::config(cx);
            config.secrets.extend(secrets);
            config.found.extend(found);
            config.env.extend(env);
            config.loading = false;
            mcp::set_config(config, cx);
        });
    })
    .detach();
}

/// The notes [`report_notes`] put with the settings' problems last time, so each is said
/// once, not again at every change of the settings.
#[derive(Default)]
struct Noted(std::collections::BTreeSet<String>);

impl gpui_kit::Global for Noted {}

/// Puts each new note about the list (a partial entry no installed connector takes) with the
/// settings' problems, as a quiet warning.
fn report_notes(notes: &[String], cx: &mut App) {
    let now: std::collections::BTreeSet<String> = notes.iter().cloned().collect();
    let before = cx.default_global::<Noted>();
    let new: Vec<String> = now.difference(&before.0).cloned().collect();
    before.0 = now;
    if new.is_empty() || !cx.has_global::<glint_base::config::AppConfig>() {
        return;
    }
    let config = cx.global_mut::<glint_base::config::AppConfig>();
    for message in new {
        config.report(glint_base::config::ConfigProblem {
            file: "settings.json".into(),
            message,
            error: false,
        });
    }
}
