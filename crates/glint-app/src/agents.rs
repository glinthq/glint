//! The agents a chat can talk to: Glint's own three, then the person's `glint.agent.servers`, each
//! named by its entry and the ACP registry's kept copy. The list is kept for every chat
//! ([`glint_tools::agents`]) and built again as the settings change.

use std::collections::BTreeSet;
use std::path::Path;

use glint_agent::Agent;
use glint_agent::acp::launch::{self, ServerEntry};
use glint_agent::acp::prepare::Folders;
use glint_agent::icons;
use glint_agent::registry::{self, Distribution, Registry};
use glint_settings::settings::AgentServerSettings;
use glint_tools::agents::{self, AgentInfo, Agents};
use gpui_kit::{App, AppContext as _, Global};

/// Glint's folders for agents: `<cache>/agents` (the registry's copy, icons,
/// builds) and `<state>/agents` (what Glint notes about the added agents).
pub fn folders() -> Option<Folders> {
    Some(Folders {
        cache: glint_settings::paths::cache_dir()?.join("agents"),
        state: glint_settings::paths::data_dir()?.join("agents"),
    })
}

/// Builds the list from the settings and the registry's kept copy (nothing
/// is asked of the network) and keeps it for every chat.
pub fn sync(cx: &mut App) {
    sync_in(folders(), cx);
}

/// [`sync`] with Glint's folders for agents (a test gives its own).
pub fn sync_in(folders: Option<Folders>, cx: &mut App) {
    let settings = glint_base::config::settings(cx);
    let glint = &settings.glint;
    let registry = folders
        .as_ref()
        .and_then(|folders| registry::kept(&folders.cache))
        .map(|copy| copy.registry);
    let cache = folders.as_ref().map(|folders| folders.cache.as_path());
    report_unlisted(unlisted(&glint.agent_servers, registry.as_ref()), cx);
    if let (Some(folders), Some(registry)) = (&folders, &registry) {
        read_icons(&folders.cache, registry, &glint.agent_servers, cx);
    }
    let added = glint
        .agent_servers
        .iter()
        .map(|(id, setting)| info(id, setting, registry.as_ref(), cache))
        .collect();
    agents::set_agents(
        Agents {
            added,
            folders,
            registry: glint.agent_registry.clone(),
            profiles: profiles(glint),
        },
        cx,
    );
    // The names given to the agents' default profiles.
    agents::set_default_names(default_names(glint), cx);
    // What a chat does on a usage limit, and the profiles it never goes on with.
    glint_agent_ui::agent::switch::set_mode(glint.agent_switch_on_limit, cx);
    glint_agent_ui::agent::switch::set_paused(paused(glint), cx);
}

/// The names given to Claude Code's and Codex's default profiles in `glint.agent.profiles`.
pub fn default_names(
    glint: &glint_settings::settings::GlintSettings,
) -> Vec<(glint_agent::Agent, String)> {
    use glint_settings::settings::ProfileAgent;
    [
        (ProfileAgent::Claude, glint_agent::Agent::Claude),
        (ProfileAgent::Codex, glint_agent::Agent::Codex),
    ]
    .into_iter()
    .filter_map(|(of, agent)| Some((agent, glint.default_name(of)?.to_string())))
    .collect()
}

/// The paused accounts of `glint.agent.profiles`: its profiles marked `paused`, and an agent's
/// default profile paused by an entry of its id.
pub fn paused(glint: &glint_settings::settings::GlintSettings) -> Vec<glint_agent::switch::Key> {
    use glint_settings::settings::ProfileAgent;
    let agent_of = |agent: ProfileAgent| match agent {
        ProfileAgent::Claude => glint_agent::Agent::Claude,
        ProfileAgent::Codex => glint_agent::Agent::Codex,
    };
    let defaults = [ProfileAgent::Claude, ProfileAgent::Codex]
        .into_iter()
        .filter(|agent| glint.default_paused(*agent))
        .map(|agent| glint_agent::switch::Key::new(agent_of(agent), None));
    glint
        .agent_profiles()
        .into_iter()
        .filter(|setting| setting.paused)
        .map(|setting| glint_agent::switch::Key::new(agent_of(setting.agent), Some(&setting.id)))
        .chain(defaults)
        .collect()
}

/// The profiles of `glint.agent.profiles` with their folders: one with none set is in Glint's data
/// folder (`profiles/<id>`).
pub fn profiles(glint: &glint_settings::settings::GlintSettings) -> Vec<glint_agent::Profile> {
    let data = glint_settings::paths::data_dir().unwrap_or_default();
    glint
        .agent_profiles()
        .into_iter()
        // Without Glint's data folder (no home folder) a profile with no folder of its own
        // has none: a relative one would be read against each project.
        .filter(|setting| setting.folder.is_some() || data.is_absolute())
        .map(|setting| glint_agent::Profile {
            id: setting.id.clone(),
            name: setting.shown_name().to_string(),
            agent: match setting.agent {
                glint_settings::settings::ProfileAgent::Claude => glint_agent::Agent::Claude,
                glint_settings::settings::ProfileAgent::Codex => glint_agent::Agent::Codex,
            },
            folder: glint_agent::profile::folder_of(setting.folder.as_deref(), &data, &setting.id),
            model: setting
                .model
                .clone()
                .filter(|model| !model.trim().is_empty()),
        })
        .collect()
}

/// The entries of `glint.agent.servers` without a `command` that the
/// registry's copy does not list. Without a copy nothing can be said yet.
pub fn unlisted(
    servers: &std::collections::BTreeMap<String, AgentServerSettings>,
    registry: Option<&Registry>,
) -> BTreeSet<String> {
    let Some(registry) = registry else {
        return BTreeSet::new();
    };
    servers
        .iter()
        .filter(|(id, setting)| setting.command.is_none() && registry.get(id).is_none())
        .map(|(id, _)| id.clone())
        .collect()
}

/// The entries [`unlisted`] named last time, so a warning is shown once for
/// each, not again at every change of the settings.
#[derive(Default)]
struct Unlisted(BTreeSet<String>);

impl Global for Unlisted {}

/// Puts a warning about each newly unlisted entry with the settings' problems,
/// which the workspace shows as "settings.json has warnings".
fn report_unlisted(now: BTreeSet<String>, cx: &mut App) {
    let before = cx.default_global::<Unlisted>();
    let new: Vec<String> = now.difference(&before.0).cloned().collect();
    before.0 = now;
    if new.is_empty() || !cx.has_global::<glint_base::config::AppConfig>() {
        return;
    }
    let config = cx.global_mut::<glint_base::config::AppConfig>();
    for id in new {
        config.report(glint_base::config::ConfigProblem {
            file: "settings.json".into(),
            message: unlisted_message(&id),
            error: false,
        });
    }
}

/// What the settings' warning says about the unlisted entry `id`.
pub fn unlisted_message(id: &str) -> String {
    format!(
        "glint.agent.servers.{id}: \"{id}\" is no agent of the ACP registry; give it a \"command\""
    )
}

/// The added agents whose icon was asked for in this run (once each).
#[derive(Default)]
struct IconsAsked(BTreeSet<String>);

impl Global for IconsAsked {}

/// Reads the registry's icon of each added agent that has none kept, once a
/// run, in the background; the list is built again when one arrives.
fn read_icons(
    cache: &Path,
    registry: &Registry,
    servers: &std::collections::BTreeMap<String, AgentServerSettings>,
    cx: &mut App,
) {
    let asked = cx.default_global::<IconsAsked>();
    let wanted: Vec<(String, String)> = servers
        .keys()
        .filter(|id| icons::kept(cache, id).is_none() && !asked.0.contains(*id))
        .filter_map(|id| Some((id.clone(), registry.get(id)?.icon.clone()?)))
        .collect();
    if wanted.is_empty() {
        return;
    }
    asked.0.extend(wanted.iter().map(|(id, _)| id.clone()));
    let cache = cache.to_path_buf();
    let read = cx.background_spawn(async move {
        wanted
            .into_iter()
            .filter(|(id, address)| icons::fetch(&cache, id, address).is_ok())
            .count()
    });
    cx.spawn(async move |cx| {
        if read.await > 0 {
            cx.update(sync);
        }
    })
    .detach();
}

/// One added agent, as its entry and the registry's copy name it.
pub fn info(
    id: &str,
    setting: &AgentServerSettings,
    registry: Option<&Registry>,
    cache: Option<&Path>,
) -> AgentInfo {
    let listed = registry.and_then(|registry| registry.get(id));
    let name = setting
        .name
        .clone()
        .filter(|name| !name.trim().is_empty())
        .or_else(|| listed.map(|agent| agent.name.clone()))
        .unwrap_or_else(|| id.to_string());
    // A custom agent's maker line is its program's file name.
    let maker = match &setting.command {
        Some(command) => Path::new(command.trim())
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        None => listed.and_then(|agent| agent.maker.clone()),
    };
    let entry = ServerEntry {
        name: setting.name.clone(),
        command: setting.command.clone(),
        args: setting.args.clone(),
        env: setting.env.clone(),
    };
    let runs = runs(&entry, listed, cache);
    // The registry's icon once it was read, else the first letter.
    let mark = cache
        .and_then(|cache| icons::kept(cache, id))
        .map(|path| agents::Mark::Icon(path.display().to_string().into()))
        .unwrap_or_else(|| agents::monogram(&name));
    let mut info = AgentInfo::added(Agent::added(id, &name), maker.map(Into::into), mark, entry);
    info.runs = runs.into();
    info
}

/// How an added agent runs, as the Agents picker says it: "node
/// ~/agent/index.js", "npx @github/copilot 1.0.116", "OpenCode 2.4.2 ·
/// downloaded".
fn runs(
    entry: &ServerEntry,
    listed: Option<&registry::RegistryAgent>,
    cache: Option<&Path>,
) -> String {
    if let Some(command) = &entry.command {
        let mut words = vec![command.trim().to_string()];
        words.extend(entry.args.iter().flatten().cloned());
        return words.join(" ");
    }
    let Some(agent) = listed else {
        return "not in the ACP registry".into();
    };
    match agent.distribution(registry::this_system()) {
        Some(Distribution::Npx(package)) => format!(
            "npx {} {}",
            registry::package_name(&package.package),
            agent.version
        ),
        Some(Distribution::Uvx(package)) => format!(
            "uvx {} {}",
            registry::package_name(&package.package),
            agent.version
        ),
        Some(Distribution::Build(_)) => {
            let there = cache.is_some_and(|cache| launch::build_folder(cache, agent).is_dir());
            format!(
                "{} {} · {}",
                agent.name,
                agent.version,
                if there {
                    "downloaded"
                } else {
                    "not downloaded"
                }
            )
        }
        None => "no build for this system".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An entry without `command` that the registry's copy does not list is named; one with
    /// `command`, or with no copy yet, is not.
    #[test]
    fn unlisted_entries() {
        let registry = Registry::parse(include_str!(
            "../../glint-agent/tests/fixtures/registry.json"
        ))
        .expect("the registry's copy");
        let mut servers = std::collections::BTreeMap::new();
        servers.insert(
            "github-copilot-cli".to_string(),
            AgentServerSettings::default(),
        );
        servers.insert("nobody".to_string(), AgentServerSettings::default());
        servers.insert(
            "my-agent".to_string(),
            AgentServerSettings {
                command: Some("node".into()),
                ..AgentServerSettings::default()
            },
        );
        assert_eq!(
            unlisted(&servers, Some(&registry))
                .into_iter()
                .collect::<Vec<_>>(),
            ["nobody"]
        );
        assert!(unlisted(&servers, None).is_empty());
        assert!(unlisted_message("nobody").contains("glint.agent.servers.nobody"));
    }

    /// An added agent shows its name, who makes it and how it runs: as its entry says, else as the
    /// registry does. It is drawn by the registry's icon once Glint keeps that, else by its first
    /// letter.
    #[test]
    fn an_added_agent_in_the_list() {
        let registry = include_str!("../../glint-agent/tests/fixtures/registry.json");
        let registry = Registry::parse(registry).expect("the registry's copy");
        let cache = glint_platform::temp::run_dir("glint-app-icons");
        std::fs::remove_dir_all(&cache).ok();
        let own = AgentServerSettings {
            name: Some("My Agent".into()),
            command: Some("node".into()),
            args: Some(vec!["~/agent/index.js".into(), "--acp".into()]),
            ..AgentServerSettings::default()
        };
        let listed = AgentServerSettings::default();
        let copilot = "github-copilot-cli";
        #[rustfmt::skip]
        let rows = [
            ("my-agent", &own, "My Agent", Some("node"), "node ~/agent/index.js --acp"),
            (copilot, &listed, "GitHub Copilot", Some("GitHub"), "npx @github/copilot 1.0.116"),
            ("nobody", &listed, "nobody", None, "not in the ACP registry"),
        ];
        for (id, setting, name, maker, runs) in rows {
            let info = info(id, setting, Some(&registry), Some(&cache));
            assert_eq!(info.agent, Agent::added(id, name));
            assert_eq!(info.maker.as_deref(), maker, "{id}");
            assert_eq!(info.runs.as_ref(), runs);
        }

        let mark = || info("my-agent", &own, None, Some(&cache)).mark;
        assert_eq!(mark(), agents::Mark::Monogram('M'));
        let icon = icons::path(&cache, "my-agent").expect("an id");
        std::fs::create_dir_all(icon.parent().expect("its folder")).expect("icons");
        std::fs::write(&icon, "<svg/>").expect("an icon");
        let kept = icon.display().to_string();
        assert_eq!(mark(), agents::Mark::Icon(kept.into()));
        std::fs::remove_dir_all(&cache).ok();
    }
}
