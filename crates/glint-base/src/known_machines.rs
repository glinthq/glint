//! What Glint remembers of other machines: the system and the shell each one answered with, one
//! file a machine.

use std::path::{Path, PathBuf};

use glint_platform::Platform;
use glint_platform::remote::Shell;
use serde::{Deserialize, Serialize};

/// What Glint remembers of a machine: its system and shell.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    /// The address it was reached at.
    pub target: String,
    /// Its system, as [`platform_name`] writes it.
    pub platform: String,
    /// Its shell, as [`Shell::as_str`] writes it.
    pub shell: String,
}

/// How a system is written in the file.
pub fn platform_name(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "mac",
        Platform::Windows => "windows",
        Platform::Linux => "linux",
    }
}

/// The system written as `name`; none for a name Glint does not write.
pub fn platform_of(name: &str) -> Option<Platform> {
    match name {
        "mac" => Some(Platform::Mac),
        "windows" => Some(Platform::Windows),
        "linux" => Some(Platform::Linux),
        _ => None,
    }
}

/// The folder Glint keeps what it knows of machines in.
pub fn machines_dir(data: &Path) -> PathBuf {
    data.join("machines")
}

/// Remembers that the machine `id`, reached at `target`, runs `platform` with `shell`.
pub fn remember(data: &Path, id: &str, target: &str, platform: Platform, shell: Shell) {
    let file = machines_dir(data).join(format!("{id}.json"));
    let known = Known {
        target: target.to_string(),
        platform: platform_name(platform).into(),
        shell: shell.as_str().into(),
    };
    if let Ok(text) = serde_json::to_string_pretty(&known)
        && let Err(error) =
            std::fs::create_dir_all(machines_dir(data)).and_then(|()| std::fs::write(&file, text))
    {
        log::warn!("machines: could not remember {id}: {error}");
    }
}
