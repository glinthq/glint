//! Detection of other editors' configuration.
//!
//! Detection only looks at the well-known configuration folders of each platform
//! ([`EditorRoots`]; under a home directory passed explicitly, so tests can use
//! fixtures of any system); it never reads file contents.
//!
//! | | macOS | Linux | Windows |
//! |---|---|---|---|
//! | VS Code and forks | `~/Library/Application Support/Code/User` | `~/.config/Code/User` | `%APPDATA%\Code\User` |
//! | Zed | `~/.config/zed` | `~/.config/zed` | `%APPDATA%\Zed` |
//! | JetBrains | `~/Library/Application Support/JetBrains` | `~/.config/JetBrains` | `%APPDATA%\JetBrains` |
//! | Sublime Text | `~/Library/Application Support/Sublime Text` | `~/.config/sublime-text` | `%APPDATA%\Sublime Text` |

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use glint_platform::Platform;

/// Editors Glint can import from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EditorKind {
    /// Visual Studio Code.
    VsCode,
    /// Cursor (VS Code fork).
    Cursor,
    /// Windsurf (VS Code fork).
    Windsurf,
    /// VSCodium (VS Code build).
    VsCodium,
    /// Zed.
    Zed,
    /// A JetBrains IDE (IntelliJ IDEA, PyCharm, RustRover, ...).
    JetBrains,
    /// Sublime Text.
    Sublime,
}

impl EditorKind {
    /// Display name.
    pub fn name(self) -> &'static str {
        match self {
            EditorKind::VsCode => "Visual Studio Code",
            EditorKind::Cursor => "Cursor",
            EditorKind::Windsurf => "Windsurf",
            EditorKind::VsCodium => "VSCodium",
            EditorKind::Zed => "Zed",
            EditorKind::JetBrains => "JetBrains",
            EditorKind::Sublime => "Sublime Text",
        }
    }

    /// `true` for VS Code and its forks (identical file formats).
    pub fn is_vscode_family(self) -> bool {
        matches!(
            self,
            EditorKind::VsCode | EditorKind::Cursor | EditorKind::Windsurf | EditorKind::VsCodium
        )
    }
}

impl fmt::Display for EditorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// An editor whose configuration was found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedEditor {
    /// Which editor.
    pub kind: EditorKind,
    /// Display name, with product and version for JetBrains ("RustRover 2025.2").
    pub name: String,
    /// The configuration directory that was found.
    pub config_dir: PathBuf,
    /// Settings file, when present.
    pub settings: Option<PathBuf>,
    /// Keybindings / keymap file, when present.
    pub keybindings: Option<PathBuf>,
    /// JetBrains custom keymaps (`keymaps/*.xml`).
    pub keymaps: Vec<PathBuf>,
}

impl DetectedEditor {
    /// Builds a detection result for explicit files (tests, "import from file...").
    pub fn from_files(
        kind: EditorKind,
        settings: Option<PathBuf>,
        keybindings: Option<PathBuf>,
    ) -> Self {
        let config_dir = settings
            .as_deref()
            .or(keybindings.as_deref())
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or_default();
        DetectedEditor {
            kind,
            name: kind.name().to_string(),
            config_dir,
            settings,
            keybindings,
            keymaps: Vec::new(),
        }
    }

    /// `true` when there is at least one file to import (JetBrains: the IDE itself is
    /// enough, since its preset is imported).
    pub fn has_importable_files(&self) -> bool {
        self.settings.is_some()
            || self.keybindings.is_some()
            || !self.keymaps.is_empty()
            || self.kind == EditorKind::JetBrains
    }

    /// Short summary for the onboarding list ("settings.json · keybindings.json").
    pub fn files_summary(&self) -> String {
        let mut names: Vec<String> = [&self.settings, &self.keybindings]
            .into_iter()
            .flatten()
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();
        if !self.keymaps.is_empty() {
            names.push(format!("{} keymap(s)", self.keymaps.len()));
        }
        names.join(" · ")
    }
}

/// Where other editors keep their configuration on one platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorRoots {
    /// The platform whose layout and file names apply.
    pub platform: Platform,
    /// The folder applications keep their configuration in: `~/Library/Application
    /// Support`, `~/.config` (`$XDG_CONFIG_HOME`), `%APPDATA%`.
    pub app_config: PathBuf,
    /// Zed's own folder.
    pub zed: PathBuf,
}

impl EditorRoots {
    /// The usual places under `home` on `platform`.
    pub fn under_home(home: &Path, platform: Platform) -> Self {
        let app_config = match platform {
            Platform::Mac => home.join("Library").join("Application Support"),
            Platform::Linux => home.join(".config"),
            Platform::Windows => home.join("AppData").join("Roaming"),
        };
        let zed = match platform {
            Platform::Mac | Platform::Linux => home.join(".config").join("zed"),
            Platform::Windows => app_config.join("Zed"),
        };
        EditorRoots {
            platform,
            app_config,
            zed,
        }
    }

    /// This account's folders, as the system reports them (a moved
    /// `$XDG_CONFIG_HOME` or a redirected `%APPDATA%` included).
    pub fn system() -> Option<Self> {
        let platform = Platform::native();
        let home = dirs::home_dir()?;
        let mut roots = Self::under_home(&home, platform);
        if !platform.is_mac()
            && let Some(config) = dirs::config_dir()
        {
            roots.zed = config.join(if platform.is_windows() { "Zed" } else { "zed" });
            roots.app_config = config;
        }
        Some(roots)
    }
}

/// Detects editors under `home` (normally the user's home directory) as this
/// machine's platform lays them out.
pub fn detect_editors(home: &Path) -> Vec<DetectedEditor> {
    detect_editors_on(home, Platform::native())
}

/// Detects editors under `home` as `platform` lays them out.
pub fn detect_editors_on(home: &Path, platform: Platform) -> Vec<DetectedEditor> {
    detect_editors_in(&EditorRoots::under_home(home, platform))
}

/// Detects editors in `roots`.
pub fn detect_editors_in(roots: &EditorRoots) -> Vec<DetectedEditor> {
    let platform = roots.platform;
    let support = &roots.app_config;
    let mut found = Vec::new();

    let mut vscode_family = vec![
        (EditorKind::VsCode, "Code", None),
        (
            EditorKind::VsCode,
            "Code - Insiders",
            Some("Visual Studio Code - Insiders"),
        ),
    ];
    if platform.is_linux() {
        // The open-source build distributions package.
        vscode_family.push((EditorKind::VsCode, "Code - OSS", Some("Code - OSS")));
    }
    vscode_family.extend([
        (EditorKind::Cursor, "Cursor", None),
        (EditorKind::Windsurf, "Windsurf", None),
        (EditorKind::VsCodium, "VSCodium", None),
    ]);
    for (kind, dir, name) in vscode_family {
        let user = support.join(dir).join("User");
        if user.is_dir() {
            found.push(DetectedEditor {
                kind,
                name: name.unwrap_or(kind.name()).to_string(),
                settings: existing_file(user.join("settings.json")),
                keybindings: existing_file(user.join("keybindings.json")),
                config_dir: user,
                keymaps: Vec::new(),
            });
        }
    }

    let zed = roots.zed.clone();
    if zed.is_dir() {
        found.push(DetectedEditor {
            kind: EditorKind::Zed,
            name: EditorKind::Zed.name().to_string(),
            settings: existing_file(zed.join("settings.json")),
            keybindings: existing_file(zed.join("keymap.json")),
            config_dir: zed,
            keymaps: Vec::new(),
        });
    }

    found.extend(detect_jetbrains(&support.join("JetBrains")));

    // Sublime Text names its folder and its keymap after the system.
    let (sublime_dirs, sublime_keymap): (&[&str], &str) = match platform {
        Platform::Mac => (
            &["Sublime Text", "Sublime Text 3"],
            "Default (OSX).sublime-keymap",
        ),
        Platform::Linux => (
            &["sublime-text", "sublime-text-3"],
            "Default (Linux).sublime-keymap",
        ),
        Platform::Windows => (
            &["Sublime Text", "Sublime Text 3"],
            "Default (Windows).sublime-keymap",
        ),
    };
    for dir in sublime_dirs {
        let user = support.join(dir).join("Packages").join("User");
        if user.is_dir() {
            found.push(DetectedEditor {
                kind: EditorKind::Sublime,
                name: EditorKind::Sublime.name().to_string(),
                settings: existing_file(user.join("Preferences.sublime-settings")),
                keybindings: existing_file(user.join(sublime_keymap)),
                config_dir: user,
                keymaps: Vec::new(),
            });
            break;
        }
    }
    found
}

/// Detects editors in the current user's account.
pub fn detect_installed_editors() -> Vec<DetectedEditor> {
    EditorRoots::system()
        .map(|roots| detect_editors_in(&roots))
        .unwrap_or_default()
}

fn existing_file(path: PathBuf) -> Option<PathBuf> {
    path.is_file().then_some(path)
}

/// Known JetBrains configuration directory prefixes → product names.
const JETBRAINS_PRODUCTS: &[(&str, &str)] = &[
    ("IntelliJIdea", "IntelliJ IDEA"),
    ("IdeaIC", "IntelliJ IDEA Community"),
    ("PyCharm", "PyCharm"),
    ("PyCharmCE", "PyCharm Community"),
    ("RustRover", "RustRover"),
    ("WebStorm", "WebStorm"),
    ("GoLand", "GoLand"),
    ("CLion", "CLion"),
    ("PhpStorm", "PhpStorm"),
    ("Rider", "Rider"),
    ("RubyMine", "RubyMine"),
    ("DataGrip", "DataGrip"),
    ("DataSpell", "DataSpell"),
    ("AppCode", "AppCode"),
    ("Aqua", "Aqua"),
    ("Writerside", "Writerside"),
];

/// Splits `"RustRover2025.2"` into `("RustRover", [2025, 2])`.
fn split_product_version(dir_name: &str) -> Option<(&str, Vec<u32>)> {
    let idx = dir_name.find(|c: char| c.is_ascii_digit())?;
    let (product, version) = dir_name.split_at(idx);
    let parts: Option<Vec<u32>> = version.split('.').map(|p| p.parse().ok()).collect();
    let parts = parts?;
    (!product.is_empty() && !parts.is_empty()).then_some((product, parts))
}

fn detect_jetbrains(root: &Path) -> Vec<DetectedEditor> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    // Latest version per product.
    let mut latest: Vec<(String, Vec<u32>, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some((product, version)) = split_product_version(&name) else {
            continue;
        };
        if !JETBRAINS_PRODUCTS.iter().any(|(p, _)| *p == product) {
            continue;
        }
        match latest.iter_mut().find(|(p, _, _)| p == product) {
            Some(slot) if slot.1 < version => *slot = (product.to_string(), version, path),
            Some(_) => {}
            None => latest.push((product.to_string(), version, path)),
        }
    }
    latest.sort_by(|a, b| a.0.cmp(&b.0));
    latest
        .into_iter()
        .map(|(product, version, dir)| {
            let display = JETBRAINS_PRODUCTS
                .iter()
                .find(|(p, _)| *p == product)
                .map_or(product.as_str(), |(_, d)| d);
            let version = version
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(".");
            let mut keymaps: Vec<PathBuf> = fs::read_dir(dir.join("keymaps"))
                .map(|entries| {
                    entries
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| p.extension().is_some_and(|e| e == "xml"))
                        .collect()
                })
                .unwrap_or_default();
            keymaps.sort();
            DetectedEditor {
                kind: EditorKind::JetBrains,
                name: format!("{display} {version}"),
                config_dir: dir,
                settings: None,
                keybindings: None,
                keymaps,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    /// Each system keeps them in a folder of its own, and names Sublime's keymap after
    /// itself. Only the newest version of a JetBrains product counts. `files` are the
    /// home folder's; one that ends with a slash is an empty folder.
    #[test]
    fn editors_are_found_where_each_system_keeps_them() {
        let found = |platform: Platform, files: &[&str]| -> Vec<String> {
            let home = TempDir::new("detect");
            for file in files {
                if file.ends_with('/') {
                    std::fs::create_dir_all(home.path().join(file)).expect("a folder");
                } else {
                    home.write(file, "");
                }
            }
            let editors = detect_editors_on(home.path(), platform);
            let line = |editor: &DetectedEditor| {
                let folder = editor
                    .config_dir
                    .strip_prefix(home.path())
                    .expect("at home");
                let folder = folder.to_string_lossy().replace('\\', "/");
                let nothing = if editor.has_importable_files() {
                    ""
                } else {
                    " - nothing to import"
                };
                format!(
                    "{} in {folder}: {}{nothing}",
                    editor.name,
                    editor.files_summary()
                )
            };
            editors.iter().map(line).collect()
        };

        let mac = [
            "Library/Application Support/Code/User/settings.json",
            "Library/Application Support/Code/User/keybindings.json",
            "Library/Application Support/Code - Insiders/User/keybindings.json",
            "Library/Application Support/Cursor/User/settings.json",
            "Library/Application Support/Windsurf/User/settings.json",
            "Library/Application Support/VSCodium/User/",
            ".config/zed/settings.json",
            "Library/Application Support/JetBrains/RustRover2024.3/options/x.xml",
            "Library/Application Support/JetBrains/RustRover2025.2/keymaps/Mine.xml",
            "Library/Application Support/JetBrains/RustRover2025.2/keymaps/notes.txt",
            "Library/Application Support/JetBrains/RustRover2025.1/options/x.xml",
            "Library/Application Support/JetBrains/PyCharmCE2025.1/",
            "Library/Application Support/JetBrains/GoLand2025.x/",
            "Library/Application Support/JetBrains/Fleet2025.1/",
            "Library/Application Support/JetBrains/2025.1/",
            "Library/Application Support/JetBrains/consentOptions/accepted",
            "Library/Application Support/Sublime Text/Packages/User/Preferences.sublime-settings",
        ];
        let linux = [
            ".config/Code/User/settings.json",
            ".config/Code/User/keybindings.json",
            ".config/Code - OSS/User/settings.json",
            ".config/Cursor/User/settings.json",
            ".config/zed/keymap.json",
            ".config/JetBrains/RustRover2025.2/keymaps/Mine.xml",
            ".config/sublime-text/Packages/User/Default (Linux).sublime-keymap",
            // Left there by a folder that is kept the same on a Mac.
            ".config/sublime-text/Packages/User/Default (OSX).sublime-keymap",
        ];
        let windows = [
            "AppData/Roaming/Code/User/settings.json",
            "AppData/Roaming/Cursor/User/keybindings.json",
            "AppData/Roaming/Zed/settings.json",
            ".config/zed/settings.json",
            "AppData/Roaming/JetBrains/IntelliJIdea2025.1/",
            "AppData/Roaming/Sublime Text/Packages/User/Default (Windows).sublime-keymap",
            // Its older version left a folder too.
            "AppData/Roaming/Sublime Text 3/Packages/User/Preferences.sublime-settings",
        ];
        assert_eq!(
            found(Platform::Mac, &mac),
            [
                "Visual Studio Code in Library/Application Support/Code/User: settings.json · keybindings.json",
                "Visual Studio Code - Insiders in Library/Application Support/Code - Insiders/User: keybindings.json",
                "Cursor in Library/Application Support/Cursor/User: settings.json",
                "Windsurf in Library/Application Support/Windsurf/User: settings.json",
                "VSCodium in Library/Application Support/VSCodium/User:  - nothing to import",
                "Zed in .config/zed: settings.json",
                "PyCharm Community 2025.1 in Library/Application Support/JetBrains/PyCharmCE2025.1: ",
                "RustRover 2025.2 in Library/Application Support/JetBrains/RustRover2025.2: 1 keymap(s)",
                "Sublime Text in Library/Application Support/Sublime Text/Packages/User: Preferences.sublime-settings",
            ]
        );
        assert_eq!(
            found(Platform::Linux, &linux),
            [
                "Visual Studio Code in .config/Code/User: settings.json · keybindings.json",
                "Code - OSS in .config/Code - OSS/User: settings.json",
                "Cursor in .config/Cursor/User: settings.json",
                "Zed in .config/zed: keymap.json",
                "RustRover 2025.2 in .config/JetBrains/RustRover2025.2: 1 keymap(s)",
                "Sublime Text in .config/sublime-text/Packages/User: Default (Linux).sublime-keymap",
            ]
        );
        assert_eq!(
            found(Platform::Windows, &windows),
            [
                "Visual Studio Code in AppData/Roaming/Code/User: settings.json",
                "Cursor in AppData/Roaming/Cursor/User: keybindings.json",
                "Zed in AppData/Roaming/Zed: settings.json",
                "IntelliJ IDEA 2025.1 in AppData/Roaming/JetBrains/IntelliJIdea2025.1: ",
                "Sublime Text in AppData/Roaming/Sublime Text/Packages/User: Default (Windows).sublime-keymap",
            ]
        );
        // Of a Linux home folder a Mac knows Zed's only.
        assert_eq!(
            found(Platform::Mac, &linux),
            ["Zed in .config/zed: keymap.json"]
        );
        for platform in Platform::ALL {
            assert!(found(platform, &[]).is_empty(), "{platform:?}");
        }
    }
}
