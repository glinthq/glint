//! The agents' accounts as `glint.agent.profiles` has them: the named profiles, the names given to
//! the agents' default ones, and which are paused.

use glint_agent::switch::Key;
use glint_agent::{Agent, Profile};
use glint_settings::settings::{GlintSettings, ProfileAgent};

/// The names given to Claude Code's and Codex's default profiles in `glint.agent.profiles`.
pub fn default_names(glint: &GlintSettings) -> Vec<(Agent, String)> {
    [
        (ProfileAgent::Claude, Agent::Claude),
        (ProfileAgent::Codex, Agent::Codex),
    ]
    .into_iter()
    .filter_map(|(of, agent)| Some((agent, glint.default_name(of)?.to_string())))
    .collect()
}

/// The paused accounts of `glint.agent.profiles`: its profiles marked `paused`, and an agent's
/// default profile paused by an entry of its id.
pub fn paused(glint: &GlintSettings) -> Vec<Key> {
    let agent_of = |agent: ProfileAgent| match agent {
        ProfileAgent::Claude => Agent::Claude,
        ProfileAgent::Codex => Agent::Codex,
    };
    let defaults = [ProfileAgent::Claude, ProfileAgent::Codex]
        .into_iter()
        .filter(|agent| glint.default_paused(*agent))
        .map(|agent| Key::new(agent_of(agent), None));
    glint
        .agent_profiles()
        .into_iter()
        .filter(|setting| setting.paused)
        .map(|setting| Key::new(agent_of(setting.agent), Some(&setting.id)))
        .chain(defaults)
        .collect()
}

/// The profiles of `glint.agent.profiles` with their folders: one with none set is in Glint's data
/// folder (`profiles/<id>`).
pub fn profiles(glint: &GlintSettings) -> Vec<Profile> {
    let data = glint_settings::paths::data_dir().unwrap_or_default();
    glint
        .agent_profiles()
        .into_iter()
        // Without Glint's data folder (no home folder) a profile with no folder of its own
        // has none: a relative one would be read against each project.
        .filter(|setting| setting.folder.is_some() || data.is_absolute())
        .map(|setting| Profile {
            id: setting.id.clone(),
            name: setting.shown_name().to_string(),
            agent: match setting.agent {
                ProfileAgent::Claude => Agent::Claude,
                ProfileAgent::Codex => Agent::Codex,
            },
            folder: glint_agent::profile::folder_of(setting.folder.as_deref(), &data, &setting.id),
            model: setting
                .model
                .clone()
                .filter(|model| !model.trim().is_empty()),
        })
        .collect()
}
