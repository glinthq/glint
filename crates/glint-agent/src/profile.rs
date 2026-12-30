//! Profiles: several accounts of one agent side by side.
//!
//! A profile is an account of Claude Code or Codex kept apart from the others by a config
//! folder of its own, the way people run two accounts by hand: the agent's own variable
//! (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`) names the folder for every process Glint starts
//! for it, and the CLI keeps the account there. Glint keeps no token itself.
//!
//! Every agent also has its default profile: the account its CLI uses today. It sets no
//! variable and leaves an inherited one as it is, so nothing changes for a person who adds
//! no profile; in this crate it is `None` where a profile is asked for.

use std::path::{Path, PathBuf};

use crate::agent::Agent;

/// An account of an agent, with the folder that keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Profile {
    /// Its stable id (`glint.agent.profiles`): what settings, tasks and chats keep.
    pub id: String,
    /// What every picker shows ("Claude · work").
    pub name: String,
    /// Claude Code or Codex.
    pub agent: Agent,
    /// The config folder every process of this profile is started with.
    pub folder: PathBuf,
    /// The model a new chat of this profile starts with (`None`: the agent's default).
    pub model: Option<String>,
}

/// The variable `agent` reads its config folder from: `CLAUDE_CONFIG_DIR` for Claude Code,
/// `CODEX_HOME` for Codex. `None`: an agent that has no profiles.
pub fn variable(agent: Agent) -> Option<&'static str> {
    match agent {
        Agent::Claude => Some("CLAUDE_CONFIG_DIR"),
        Agent::Codex => Some("CODEX_HOME"),
        Agent::Cursor | Agent::Added(_) => None,
    }
}

/// Whether `agent` can have profiles: Claude Code and Codex.
pub fn has_profiles(agent: Agent) -> bool {
    variable(agent).is_some()
}

/// The folder of a profile with no `folder` set: `<data dir>/profiles/<id>`.
pub fn default_folder(data_dir: &Path, id: &str) -> PathBuf {
    data_dir.join("profiles").join(id)
}

/// A profile's folder as settings write it: `~/…` is the home folder, a missing one is
/// Glint's own ([`default_folder`]).
pub fn folder_of(written: Option<&str>, data_dir: &Path, id: &str) -> PathBuf {
    match written.map(str::trim).filter(|folder| !folder.is_empty()) {
        Some(folder) => expand_home(folder),
        None => default_folder(data_dir, id),
    }
}

fn expand_home(folder: &str) -> PathBuf {
    let rest = folder
        .strip_prefix("~/")
        .or_else(|| folder.strip_prefix("~\\"));
    match (rest, dirs::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ if folder == "~" => dirs::home_dir().unwrap_or_else(|| PathBuf::from(folder)),
        _ => PathBuf::from(folder),
    }
}

impl Profile {
    /// The variable and its value that every process of this profile is started with.
    pub fn env(&self) -> Vec<(String, String)> {
        variable(self.agent)
            .map(|name| vec![(name.to_string(), self.folder.display().to_string())])
            .unwrap_or_default()
    }

    /// Makes the folder if it is not there yet (a profile's first use). Blocking: call it
    /// off the UI thread, as a process starts.
    pub fn make_folder(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.folder)
    }
}

/// The variables of a process started for `profile` (`None`: the agent's default profile,
/// which sets none and keeps an inherited one).
pub fn env(profile: Option<&Profile>) -> Vec<(String, String)> {
    profile.map(Profile::env).unwrap_or_default()
}

/// Makes the folder each profile variable of `env` names, before a process starts with it:
/// a CLI may refuse a config folder that is not there. Blocking.
pub fn make_folders(env: &[(String, String)]) {
    for (name, value) in env {
        if (name == "CLAUDE_CONFIG_DIR" || name == "CODEX_HOME")
            && !value.is_empty()
            && let Err(error) = std::fs::create_dir_all(value)
        {
            log::warn!("profile folder {value}: {error}");
        }
    }
}

/// Where Claude Code keeps its data for `profile`: the profile's folder, else
/// `CLAUDE_CONFIG_DIR`, else `~/.claude`.
pub fn claude_dir(profile: Option<&Profile>) -> Option<PathBuf> {
    match profile {
        Some(profile) => Some(profile.folder.clone()),
        None => config_dir(),
    }
}

/// Where the CLI keeps its data (`CLAUDE_CONFIG_DIR`, else `~/.claude`).
pub(crate) fn config_dir() -> Option<PathBuf> {
    match std::env::var_os("CLAUDE_CONFIG_DIR").filter(|dir| !dir.is_empty()) {
        Some(dir) => Some(PathBuf::from(dir)),
        None => dirs::home_dir().map(|home| home.join(".claude")),
    }
}

/// The macOS Keychain item Claude Code keeps the account of `config` in: "Claude Code-credentials"
/// for its own folder, with the first eight hex digits of the SHA-256 of the folder after it when
/// `CLAUDE_CONFIG_DIR` names one (what keeps two profiles' accounts apart).
pub fn keychain_service(config: Option<&Path>) -> String {
    match config {
        None => "Claude Code-credentials".to_string(),
        Some(folder) => {
            let digest = ring::digest::digest(
                &ring::digest::SHA256,
                folder.display().to_string().as_bytes(),
            );
            let hex: String = digest
                .as_ref()
                .iter()
                .take(4)
                .map(|byte| format!("{byte:02x}"))
                .collect();
            format!("Claude Code-credentials-{hex}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_written_or_glints_own() {
        let data = Path::new("data");
        assert_eq!(
            folder_of(None, data, "work"),
            data.join("profiles").join("work")
        );
        assert_eq!(
            folder_of(Some("  "), data, "work"),
            data.join("profiles").join("work")
        );
        assert_eq!(
            folder_of(Some("/x/claude-work"), data, "work"),
            PathBuf::from("/x/claude-work")
        );
        if let Some(home) = dirs::home_dir() {
            assert_eq!(
                folder_of(Some("~/.claude-work"), data, "work"),
                home.join(".claude-work")
            );
        }
    }

    /// The item's name is Claude Code's own: another one, and a profile's token is not found.
    #[test]
    fn the_keychain_item_names_the_folder() {
        assert_eq!(keychain_service(None), "Claude Code-credentials");
        assert_eq!(
            keychain_service(Some(Path::new("/Users/me/.claude-work"))),
            "Claude Code-credentials-1e91dd84"
        );
    }
}
