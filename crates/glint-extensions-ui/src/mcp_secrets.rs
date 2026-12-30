//! The secrets of the person's MCP servers, in the system keychain.
//!
//! A secret is the keychain item [`secret_item`] of its server and name, so an entry
//! reaches only its own secrets. Its value never goes into a settings file, onto a
//! command line or into a log.

use glint_agent_ui::agent::mcp;
use gpui_kit::{App, AppContext as _};

use glint_base::github;

/// The keychain item of `server`'s secret `name`.
pub fn secret_item(server: &str, name: &str) -> String {
    format!("glint-mcp://{server}/{name}")
}

/// Keeps `secrets` (name, value) of `server` in the keychain, then in the list, so the
/// next start of every agent has them. The first one the keychain refuses stops it and is
/// the error; the settings must then be left as they were.
pub fn keep(
    server: &str,
    secrets: Vec<(String, String)>,
    cx: &mut App,
) -> gpui_kit::Task<anyhow::Result<()>> {
    let keychain = github::keychain(cx);
    let writes: Vec<_> = secrets
        .into_iter()
        .map(|(name, value)| {
            let write = keychain.write(&secret_item(server, &name), &name, value.as_bytes(), cx);
            ((server.to_owned(), name), value, write)
        })
        .collect();
    cx.spawn(async move |cx| {
        let mut kept = Vec::new();
        for (key, value, write) in writes {
            write.await?;
            kept.push((key, value));
        }
        cx.update(|cx| {
            let mut config = mcp::config(cx);
            config.secrets.extend(kept);
            mcp::set_config(config, cx);
        });
        Ok(())
    })
}

/// Takes the secrets `names` of `server` out of the keychain and the list (Remove). One
/// the keychain cannot delete is logged: the entry is gone, so nothing reads it.
pub fn forget(server: &str, names: &[String], cx: &mut App) {
    let keychain = github::keychain(cx);
    let deletes: Vec<_> = names
        .iter()
        .map(|name| {
            (
                name.clone(),
                keychain.delete(&secret_item(server, name), cx),
            )
        })
        .collect();
    let mut config = mcp::config(cx);
    config
        .secrets
        .retain(|(owner, name), _| !(owner == server && names.contains(name)));
    mcp::set_config(config, cx);
    let server = server.to_owned();
    cx.background_spawn(async move {
        for (name, delete) in deletes {
            if let Err(error) = delete.await {
                log::warn!("MCP server {server}: deleting secret {name}: {error}");
            }
        }
    })
    .detach();
}
