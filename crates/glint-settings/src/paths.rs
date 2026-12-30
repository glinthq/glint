//! Where Glint keeps its files: the configuration a person writes, the state Glint
//! writes itself, and what it can fetch again.
//!
//! | | macOS | Linux | Windows |
//! |---|---|---|---|
//! | configuration ([`ConfigPaths::user`]) | `~/.config/glint` | `$XDG_CONFIG_HOME/glint` (`~/.config/glint`) | `~\.config\glint` |
//! | state ([`data_dir`]) | `~/Library/Application Support/Glint` | `$XDG_DATA_HOME/glint` (`~/.local/share/glint`) | `%LOCALAPPDATA%\Glint` |
//! | cache ([`cache_dir`]) | `~/Library/Caches/Glint` | `$XDG_CACHE_HOME/glint` (`~/.cache/glint`) | `%LOCALAPPDATA%\Glint\Cache` |
//!
//! `GLINT_CONFIG_DIR` replaces the first, `GLINT_DATA_DIR` the second (and the cache
//! moves inside it): tests, screenshots and portable copies use them.

use std::path::{Path, PathBuf};

use glint_platform::Platform;

/// Name of the per-project configuration directory (`<root>/.glint`).
pub const PROJECT_DIR_NAME: &str = ".glint";

/// The folders of the person's account that Glint's own are placed in, as the
/// system reports them. A value, so each platform's layout is tested on any machine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BaseDirs {
    /// The home folder.
    pub home: Option<PathBuf>,
    /// Where applications keep configuration (`$XDG_CONFIG_HOME` or `~/.config` on
    /// Linux).
    pub config: Option<PathBuf>,
    /// Where they keep data for this machine (`~/Library/Application Support`,
    /// `$XDG_DATA_HOME`, `%LOCALAPPDATA%`).
    pub data: Option<PathBuf>,
    /// Where they keep what can be fetched again (`~/Library/Caches`,
    /// `$XDG_CACHE_HOME`, `%LOCALAPPDATA%`).
    pub cache: Option<PathBuf>,
}

impl BaseDirs {
    /// This account's folders.
    pub fn system() -> Self {
        BaseDirs {
            home: dirs::home_dir(),
            config: dirs::config_dir(),
            data: dirs::data_local_dir(),
            cache: dirs::cache_dir(),
        }
    }
}

/// Glint's configuration folder on `platform`.
///
/// `~/.config/glint` everywhere it can be, so one dotfiles repository serves every
/// machine: macOS and Windows included, although neither puts configuration there
/// by itself. Linux follows `$XDG_CONFIG_HOME`, which is `~/.config` unless the
/// person moved it.
pub fn config_dir_on(platform: Platform, base: &BaseDirs) -> Option<PathBuf> {
    let parent = match platform {
        Platform::Linux => base.config.clone(),
        Platform::Mac | Platform::Windows => base.home.as_ref().map(|home| home.join(".config")),
    };
    parent.map(|dir| dir.join("glint"))
}

/// Glint's state folder on `platform`: layouts, recent workspaces, agent chats,
/// trusted folders. Capitalized where the system's own folders are, lowercase in
/// the XDG folders.
pub fn data_dir_on(platform: Platform, base: &BaseDirs) -> Option<PathBuf> {
    let name = platform.pick3("Glint", "Glint", "glint");
    base.data.as_ref().map(|dir| dir.join(name))
}

/// Glint's cache folder on `platform`: downloads of an update, nothing that cannot
/// be fetched again. Windows has one folder for local data and caches, so the
/// cache is a folder inside Glint's.
pub fn cache_dir_on(platform: Platform, base: &BaseDirs) -> Option<PathBuf> {
    let dir = base.cache.as_ref()?;
    Some(match platform {
        Platform::Mac => dir.join("Glint"),
        Platform::Linux => dir.join("glint"),
        Platform::Windows => dir.join("Glint").join("Cache"),
    })
}

/// A folder named by an environment variable, when it is set to something.
fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

/// The state folder: `$GLINT_DATA_DIR` when set, else the platform's
/// ([`data_dir_on`]). `None` when the account's folders cannot be determined.
pub fn data_dir() -> Option<PathBuf> {
    env_dir("GLINT_DATA_DIR").or_else(|| data_dir_on(Platform::native(), &BaseDirs::system()))
}

/// The cache folder: inside `$GLINT_DATA_DIR` when that is set (a sandboxed run
/// keeps everything in one place), else the platform's ([`cache_dir_on`]).
pub fn cache_dir() -> Option<PathBuf> {
    match env_dir("GLINT_DATA_DIR") {
        Some(dir) => Some(dir.join("cache")),
        None => cache_dir_on(Platform::native(), &BaseDirs::system()),
    }
}

/// Locations of the user configuration files.
///
/// Glint keeps the XDG-style `~/.config/glint` layout on every platform (like Zed on
/// macOS), so dotfile repositories work unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigPaths {
    dir: PathBuf,
}

impl ConfigPaths {
    /// Uses `dir` as the configuration directory (tests, portable installs).
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        ConfigPaths { dir: dir.into() }
    }

    /// `$GLINT_CONFIG_DIR` when set, otherwise the platform's folder
    /// ([`config_dir_on`]). `None` when the home directory cannot be determined.
    pub fn user() -> Option<Self> {
        env_dir("GLINT_CONFIG_DIR")
            .or_else(|| config_dir_on(Platform::native(), &BaseDirs::system()))
            .map(Self::new)
    }

    /// The configuration directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// `settings.json`.
    pub fn settings(&self) -> PathBuf {
        self.dir.join("settings.json")
    }

    /// `keymap.json`.
    pub fn keymap(&self) -> PathBuf {
        self.dir.join("keymap.json")
    }
}

/// `<root>/.glint/settings.json`.
pub fn project_settings_path(root: &Path) -> PathBuf {
    root.join(PROJECT_DIR_NAME).join("settings.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_platform_has_its_folders() {
        let dirs = |home: &str, config: &str, data: &str, cache: &str| {
            let below = |folder: &str| Some(Path::new(home).join(folder));
            BaseDirs {
                home: Some(home.into()),
                config: below(config),
                data: below(data),
                cache: below(cache),
            }
        };
        let linux = dirs("/home/me", ".config", ".local/share", ".cache");
        let elsewhere = BaseDirs {
            config: Some("/data/config".into()),
            ..linux.clone()
        };
        let library = "Library/Application Support";
        // Settings are where people keep their dotfiles, on a Mac and on Windows too.
        for (platform, base, [config, data, cache]) in [
            (
                Platform::Mac,
                dirs("/Users/me", library, library, "Library/Caches"),
                [
                    "/Users/me/.config/glint",
                    "/Users/me/Library/Application Support/Glint",
                    "/Users/me/Library/Caches/Glint",
                ],
            ),
            (
                Platform::Linux,
                linux,
                [
                    "/home/me/.config/glint",
                    "/home/me/.local/share/glint",
                    "/home/me/.cache/glint",
                ],
            ),
            // `XDG_CONFIG_HOME` is set.
            (
                Platform::Linux,
                elsewhere,
                [
                    "/data/config/glint",
                    "/home/me/.local/share/glint",
                    "/home/me/.cache/glint",
                ],
            ),
            (
                Platform::Windows,
                dirs(
                    "C:/Users/me",
                    "AppData/Roaming",
                    "AppData/Local",
                    "AppData/Local",
                ),
                [
                    "C:/Users/me/.config/glint",
                    "C:/Users/me/AppData/Local/Glint",
                    "C:/Users/me/AppData/Local/Glint/Cache",
                ],
            ),
        ] {
            assert_eq!(config_dir_on(platform, &base), Some(config.into()));
            assert_eq!(data_dir_on(platform, &base), Some(data.into()));
            assert_eq!(cache_dir_on(platform, &base), Some(cache.into()));
        }
        // An account with no folders has none of Glint's.
        for platform in Platform::ALL {
            let none = BaseDirs::default();
            assert_eq!(config_dir_on(platform, &none), None);
            assert_eq!(data_dir_on(platform, &none), None);
            assert_eq!(cache_dir_on(platform, &none), None);
        }
    }
}
