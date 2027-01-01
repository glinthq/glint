//! Keymap presets: VS Code (default), JetBrains, Sublime Text and Zed, each as that
//! editor has it on macOS, on Windows and on Linux.
//!
//! A preset is the VS Code default keymap with a table of overrides applied on top:
//! every default binding of an overridden command is dropped, as is every default whose
//! key the preset reuses (or that would shadow, or be shadowed by, a preset chord: a
//! preset `cmd+k` drops the default `cmd+k cmd+s`), then the preset's bindings are added.

use std::collections::HashSet;
use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use glint_platform::Platform;

use super::{BindingSource, KeyBinding, KeySequence, WhenExpr};
use crate::commands::{DEFAULT_KEYBINDINGS, DefaultBinding, GO_TO_LINE_WHEN, PcKey};

/// Built-in keymap presets (`glint.keymap.preset`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum KeymapPreset {
    /// Visual Studio Code. `"fleet"`, the preset of JetBrains Fleet (discontinued,
    /// removed in 0.1.1), still reads as this one.
    #[default]
    #[serde(alias = "fleet")]
    Vscode,
    /// IntelliJ IDEA, PyCharm, RustRover... (the "macOS" keymap, and the "Windows"
    /// one on Windows and Linux).
    Jetbrains,
    /// Sublime Text.
    Sublime,
    /// Zed.
    Zed,
}

impl KeymapPreset {
    /// All presets.
    pub const ALL: [KeymapPreset; 4] = [
        KeymapPreset::Vscode,
        KeymapPreset::Jetbrains,
        KeymapPreset::Sublime,
        KeymapPreset::Zed,
    ];

    /// Display name.
    pub fn name(self) -> &'static str {
        match self {
            KeymapPreset::Vscode => "VS Code",
            KeymapPreset::Jetbrains => "JetBrains",
            KeymapPreset::Sublime => "Sublime Text",
            KeymapPreset::Zed => "Zed",
        }
    }

    /// The preset's bindings on `platform`, in priority order (later wins).
    pub fn bindings(self, platform: Platform) -> Vec<KeyBinding> {
        let defaults = || {
            DEFAULT_KEYBINDINGS
                .iter()
                .filter_map(move |d| to_binding(d, BindingSource::Default, platform))
        };
        let overrides: Vec<KeyBinding> = self
            .overrides()
            .iter()
            .filter_map(|d| to_binding(d, BindingSource::Preset(self), platform))
            .collect();
        if overrides.is_empty() {
            return defaults().collect();
        }
        // A command the preset names is the preset's on every platform, also where
        // the preset gives it no key there.
        let overridden: HashSet<&str> = self.overrides().iter().map(|d| d.command).collect();
        let clashes = |keys: &KeySequence| {
            overrides.iter().any(|taken| {
                taken.keys == *keys
                    || taken.keys.has_prefix(keys.keystrokes())
                    || keys.has_prefix(taken.keys.keystrokes())
            })
        };
        let mut out: Vec<KeyBinding> = defaults()
            .filter(|binding| !overridden.contains(binding.command.as_str()))
            .filter(|binding| !clashes(&binding.keys))
            .collect();
        out.extend(overrides);
        out
    }

    /// The preset-specific bindings (empty for VS Code).
    pub fn overrides(self) -> &'static [DefaultBinding] {
        match self {
            KeymapPreset::Vscode => &[],
            KeymapPreset::Jetbrains => JETBRAINS,
            KeymapPreset::Sublime => SUBLIME,
            KeymapPreset::Zed => ZED,
        }
    }
}

impl fmt::Display for KeymapPreset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// `d` as a binding on `platform`; `None` where it has no key there.
fn to_binding(d: &DefaultBinding, source: BindingSource, platform: Platform) -> Option<KeyBinding> {
    let key = d.key_on(platform)?;
    let keys = KeySequence::parse(&key)
        .map_err(|e| log::error!("built-in binding {}: {e}", d.command))
        .ok()?;
    let when = match d.when {
        Some(w) => Some(
            WhenExpr::parse(w)
                .map_err(|e| log::error!("built-in when `{w}`: {e}"))
                .ok()?,
        ),
        None => None,
    };
    Some(KeyBinding {
        keys,
        command: d.command.to_string(),
        when,
        args: None,
        source,
    })
}

/// An override written by its macOS key (see [`DefaultBinding`] for the other systems).
const fn o(key: &'static str, command: &'static str) -> DefaultBinding {
    DefaultBinding {
        mac: Some(key),
        windows: PcKey::Derived,
        linux: PcKey::Derived,
        command,
        when: None,
    }
}

/// [`o`] with a `when` clause.
const fn ow(key: &'static str, command: &'static str, when: &'static str) -> DefaultBinding {
    DefaultBinding {
        mac: Some(key),
        windows: PcKey::Derived,
        linux: PcKey::Derived,
        command,
        when: Some(when),
    }
}

const EDIT: &str = "editorTextFocus && !editorReadonly";

/// JetBrains "macOS" keymap (IntelliJ IDEA 2023+), with the "Windows" keymap's keys
/// (also IntelliJ's default on Linux) where they are not "Ctrl for ⌘".
const JETBRAINS: &[DefaultBinding] = &[
    o("shift+cmd+o", "workbench.action.quickOpen").pc("ctrl+shift+n"),
    o("shift+cmd+a", "workbench.action.showCommands"),
    o("cmd+e", "workbench.action.openRecent"),
    o("cmd+s", "workbench.action.files.saveAll"),
    o("cmd+w", "workbench.action.closeActiveEditor").pc("ctrl+f4"),
    o("shift+cmd+]", "workbench.action.nextEditor").pc("alt+right"),
    o("ctrl+right", "workbench.action.nextEditor").mac_only(),
    o("shift+cmd+[", "workbench.action.previousEditor").pc("alt+left"),
    o("ctrl+left", "workbench.action.previousEditor").mac_only(),
    o("cmd+1", "workbench.action.toggleSidebarVisibility").pc("alt+1"),
    o("alt+f12", "workbench.action.terminal.toggleTerminal"),
    ow("cmd+l", "workbench.action.gotoLine", GO_TO_LINE_WHEN).pc("ctrl+g"),
    o("cmd+f12", "workbench.action.gotoSymbol"),
    o("alt+cmd+o", "workbench.action.showAllSymbols").pc("ctrl+shift+alt+n"),
    ow("cmd+b", "editor.action.revealDefinition", "editorTextFocus"),
    ow("alt+f7", "editor.action.goToReferences", "editorTextFocus"),
    o("cmd+[", "workbench.action.navigateBack").pc("ctrl+alt+left"),
    o("cmd+]", "workbench.action.navigateForward").pc("ctrl+alt+right"),
    o("cmd+,", "workbench.action.openSettings").pc("ctrl+alt+s"),
    ow("cmd+f", "actions.find", "editorFocus || editorIsOpen"),
    ow(
        "cmd+r",
        "editor.action.startFindReplaceAction",
        "editorFocus || editorIsOpen",
    ),
    o("shift+cmd+f", "workbench.action.findInFiles"),
    o("shift+cmd+r", "workbench.action.replaceInFiles"),
    ow("cmd+/", "editor.action.commentLine", EDIT),
    ow("alt+cmd+/", "editor.action.blockComment", EDIT).pc("ctrl+shift+/"),
    ow("cmd+d", "editor.action.copyLinesDownAction", EDIT),
    ow("cmd+backspace", "editor.action.deleteLines", EDIT).pc("ctrl+y"),
    ow("alt+shift+up", "editor.action.moveLinesUpAction", EDIT),
    ow("alt+shift+down", "editor.action.moveLinesDownAction", EDIT),
    ow(
        "alt+up",
        "editor.action.smartSelect.expand",
        "editorTextFocus",
    )
    .pc("ctrl+w"),
    ow(
        "alt+down",
        "editor.action.smartSelect.shrink",
        "editorTextFocus",
    )
    .pc("ctrl+shift+w"),
    ow(
        "ctrl+g",
        "editor.action.addSelectionToNextFindMatch",
        "editorFocus",
    )
    .pc("alt+j"),
    ow(
        "ctrl+cmd+g",
        "editor.action.selectHighlights",
        "editorFocus",
    )
    .pc("ctrl+shift+alt+j"),
    ow("shift+enter", "editor.action.insertLineAfter", EDIT),
    ow("alt+cmd+enter", "editor.action.insertLineBefore", EDIT),
    ow("alt+cmd+l", "editor.action.formatDocument", EDIT),
    ow("shift+f6", "editor.action.rename", EDIT),
    ow("alt+enter", "editor.action.quickFix", EDIT),
    ow("f1", "editor.action.showHover", "editorTextFocus").pc("ctrl+q"),
    ow("ctrl+shift+j", "editor.action.joinLines", EDIT).same(),
];

/// Sublime Text "Default (OSX).sublime-keymap", with the keys of "Default (Windows)"
/// and "Default (Linux)" where they differ.
const SUBLIME: &[DefaultBinding] = &[
    o("cmd+p", "workbench.action.quickOpen"),
    o("cmd+t", "workbench.action.quickOpen").mac_only(),
    o("shift+cmd+p", "workbench.action.showCommands"),
    o("cmd+r", "workbench.action.gotoSymbol"),
    o("shift+cmd+r", "workbench.action.showAllSymbols"),
    ow("ctrl+g", "workbench.action.gotoLine", GO_TO_LINE_WHEN).same(),
    o("cmd+k cmd+b", "workbench.action.toggleSidebarVisibility"),
    o("cmd+1", "workbench.action.toggleSidebarVisibility").mac_only(),
    o("alt+cmd+right", "workbench.action.nextEditor").pc("ctrl+pagedown"),
    o("ctrl+tab", "workbench.action.nextEditor").same(),
    o("alt+cmd+left", "workbench.action.previousEditor").pc("ctrl+pageup"),
    o("ctrl+shift+tab", "workbench.action.previousEditor").same(),
    o("alt+cmd+2", "workbench.action.splitEditor").pc("shift+alt+2"),
    ow("f12", "editor.action.revealDefinition", "editorTextFocus"),
    ow(
        "alt+cmd+down",
        "editor.action.revealDefinition",
        "editorTextFocus",
    )
    .mac_only(),
    ow("shift+cmd+d", "editor.action.copyLinesDownAction", EDIT),
    ow("ctrl+shift+k", "editor.action.deleteLines", EDIT).same(),
    ow("ctrl+cmd+up", "editor.action.moveLinesUpAction", EDIT).pc("ctrl+shift+up"),
    ow("ctrl+cmd+down", "editor.action.moveLinesDownAction", EDIT).pc("ctrl+shift+down"),
    ow(
        "ctrl+cmd+g",
        "editor.action.selectHighlights",
        "editorFocus",
    )
    .pc("alt+f3"),
    ow(
        "ctrl+shift+up",
        "editor.action.insertCursorAbove",
        "editorTextFocus",
    )
    .win("ctrl+alt+up")
    .linux("shift+alt+up"),
    ow(
        "ctrl+shift+down",
        "editor.action.insertCursorBelow",
        "editorTextFocus",
    )
    .win("ctrl+alt+down")
    .linux("shift+alt+down"),
    ow(
        "shift+cmd+space",
        "editor.action.smartSelect.expand",
        "editorTextFocus",
    ),
    ow(
        "shift+cmd+a",
        "editor.action.smartSelect.expand",
        "editorTextFocus",
    ),
    ow("cmd+j", "editor.action.joinLines", EDIT),
    ow("alt+cmd+/", "editor.action.blockComment", EDIT).pc("ctrl+shift+/"),
];

/// Zed "default-macos" keymap, with the keys of "default-linux" (Zed's Windows keymap
/// follows it) where they differ.
const ZED: &[DefaultBinding] = &[
    o("cmd+t", "workbench.action.showAllSymbols"),
    o("cmd+r", "workbench.action.toggleAuxiliaryBar").pc("ctrl+alt+b"),
    o("cmd+3", "workbench.action.toggleAuxiliaryBar").mac_only(),
    o("ctrl+~", "workbench.action.terminal.new").same(),
    o("cmd+}", "workbench.action.nextEditor").pc("ctrl+pagedown"),
    o("cmd+{", "workbench.action.previousEditor").pc("ctrl+pageup"),
    o("cmd+k right", "workbench.action.splitEditor"),
    ow(
        "alt+shift+f12",
        "editor.action.goToReferences",
        "editorTextFocus",
    ),
    ow("ctrl+shift+k", "editor.action.deleteLines", EDIT).same(),
    ow(
        "ctrl+shift+right",
        "editor.action.smartSelect.expand",
        "editorTextFocus",
    )
    .pc("shift+alt+right"),
    ow(
        "ctrl+shift+left",
        "editor.action.smartSelect.shrink",
        "editorTextFocus",
    )
    .pc("shift+alt+left"),
    ow("cmd+shift+i", "editor.action.formatDocument", EDIT),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::CommandRegistry;
    use crate::keymap::{KeySyntax, Modifiers};

    /// Every preset as each system has it.
    fn presets() -> impl Iterator<Item = (KeymapPreset, Platform, Vec<KeyBinding>)> {
        KeymapPreset::ALL.into_iter().flat_map(|preset| {
            Platform::ALL.map(|platform| (preset, platform, preset.bindings(platform)))
        })
    }

    /// The tables are written by hand. Each problem names its row.
    #[test]
    fn every_default_key_is_valid_on_each_system() {
        let mut problems = Vec::new();
        let tables = KeymapPreset::ALL.map(|preset| (preset.name(), preset.overrides()));
        for (table, rows) in [("default", DEFAULT_KEYBINDINGS)].into_iter().chain(tables) {
            for row in rows {
                let mut wrong = |what| problems.push(format!("{table}: {} {what}", row.command));
                if !CommandRegistry::global().contains(row.command) {
                    wrong("is no command".to_string());
                }
                if let Some(Err(error)) = row.when.map(WhenExpr::parse) {
                    wrong(format!("has a condition with {error}"));
                }
                if Platform::ALL.iter().all(|on| row.key_on(*on).is_none()) {
                    wrong("has no key".to_string());
                }
                for platform in Platform::ALL {
                    let Some(key) = row.key_on(platform) else {
                        continue;
                    };
                    let Ok(keys) = KeySequence::parse(&key) else {
                        wrong(format!("has {key} on {platform}, which is no key"));
                        continue;
                    };
                    let holds = |modifier: fn(&Modifiers) -> bool| {
                        keys.keystrokes().iter().any(|key| modifier(&key.modifiers))
                    };
                    // The system keeps the Windows / Super key for itself.
                    if !platform.is_mac() && holds(|held| held.cmd) {
                        wrong(format!("asks for the logo key on {platform}: {key}"));
                    }
                    // Ctrl in place of ⌘ is right for a ⌘ key. A key with Ctrl means something
                    // else on a Mac (⌃A is the line's start), so its row says what the others get.
                    let derived = [row.windows, row.linux].contains(&PcKey::Derived);
                    if platform.is_mac() && holds(|held| held.ctrl) && derived {
                        wrong(format!("does not say what {key} is off macOS"));
                    }
                    if KeySequence::parse_with(&keys.to_gpui(), KeySyntax::Zed) != Ok(keys) {
                        wrong(format!("has {key}, which GPUI gets as another key"));
                    }
                }
            }
        }
        // Their key is another's while a list, the terminal, Chats, the board or an extension's
        // panel has the keyboard.
        let shared = [
            "workbench.action.files.newUntitledFile",
            "workbench.action.openRecent",
            "workbench.action.navigateBack",
            "workbench.action.navigateForward",
            "editor.action.clipboardCutAction",
            "editor.action.clipboardCopyAction",
            "editor.action.clipboardPasteAction",
            "editor.action.selectAll",
            "undo",
        ];
        for (preset, platform, bindings) in presets() {
            for one in &bindings {
                for other in bindings.iter().filter(|other| other.command != one.command) {
                    let (start, whole) = (one.keys.keystrokes(), other.keys.keystrokes());
                    let what = if whole.len() > start.len() && whole.starts_with(start) {
                        // GPUI would wait for the rest of the chord. The app keeps the terminal's
                        // ⌘K apart from the chords.
                        (one.command != "workbench.action.terminal.clear").then_some("starts")
                    } else if other.keys != one.keys {
                        None
                    } else if other.when == one.when {
                        Some("hides, or is hidden by,")
                    } else {
                        let everywhere = one.when.is_none();
                        (everywhere && !shared.contains(&&*one.command)).then_some("is, somewhere,")
                    };
                    problems.extend(what.map(|what| {
                        let (keys, one, other) = (&one.keys, &one.command, &other.command);
                        format!("{preset} on {platform}: {keys} of {one} {what} the key of {other}")
                    }));
                }
            }
        }
        assert_eq!(problems, [""; 0]);
    }

    /// The commands on a key: a preset has its editor's own keys, on Windows and Linux too, and
    /// VS Code's for the rest. A key it gives to a command is no other's.
    #[test]
    fn presets_have_their_own_keys_on_each_system() {
        use KeymapPreset::{Jetbrains, Sublime, Zed};
        use Platform::{Linux, Mac, Windows};
        let on = |bindings: &[KeyBinding], keys: &str| {
            let keys = KeySequence::parse(keys).expect("keys");
            let on = bindings.iter().filter(|b| b.keys == keys);
            on.map(|b| b.command.clone()).collect::<Vec<_>>().join(", ")
        };
        for (preset, platform, keys, commands) in [
            (Jetbrains, Mac, "cmd+d", "editor.action.copyLinesDownAction"),
            (Jetbrains, Mac, "cmd+p", ""),
            (
                Jetbrains,
                Mac,
                "cmd+z",
                "glint.extensions.undoPanelReply, undo",
            ),
            (
                Jetbrains,
                Windows,
                "ctrl+shift+n",
                "workbench.action.quickOpen",
            ),
            (
                Jetbrains,
                Windows,
                "ctrl+f4",
                "workbench.action.closeActiveEditor",
            ),
            (
                Jetbrains,
                Windows,
                "alt+right",
                "workbench.action.nextEditor",
            ),
            (Jetbrains, Windows, "ctrl+g", "workbench.action.gotoLine"),
            (
                Jetbrains,
                Windows,
                "ctrl+alt+s",
                "workbench.action.openSettings",
            ),
            (Jetbrains, Windows, "ctrl+y", "editor.action.deleteLines"),
            (Jetbrains, Windows, "ctrl+shift+z", "redo"),
            (
                Jetbrains,
                Windows,
                "ctrl+w",
                "editor.action.smartSelect.expand",
            ),
            (
                Jetbrains,
                Windows,
                "ctrl+d",
                "editor.action.copyLinesDownAction",
            ),
            (
                Sublime,
                Windows,
                "ctrl+alt+up",
                "editor.action.insertCursorAbove",
            ),
            (
                Sublime,
                Linux,
                "shift+alt+up",
                "editor.action.insertCursorAbove",
            ),
            (
                Sublime,
                Linux,
                "ctrl+shift+up",
                "editor.action.moveLinesUpAction",
            ),
            (Sublime, Linux, "ctrl+p", "workbench.action.quickOpen"),
            (
                Zed,
                Linux,
                "ctrl+alt+b",
                "workbench.action.toggleAuxiliaryBar",
            ),
            (Zed, Linux, "ctrl+pagedown", "workbench.action.nextEditor"),
            (Zed, Linux, "ctrl+shift+i", "editor.action.formatDocument"),
        ] {
            let bindings = preset.bindings(platform);
            assert_eq!(
                on(&bindings, keys),
                commands,
                "{keys} in {preset} on {platform}"
            );
        }
        // The terminal's Ctrl+Shift+V pastes in the terminal only.
        for (preset, platform, bindings) in presets() {
            let (preview, to_side, terminal) = if platform.is_mac() {
                ("shift+cmd+v", "cmd+k v", "")
            } else {
                (
                    "ctrl+shift+v",
                    "ctrl+k v",
                    ", workbench.action.terminal.paste",
                )
            };
            let previews = format!("markdown.showPreview{terminal}");
            assert_eq!(on(&bindings, preview), previews, "{preset} on {platform}");
            let side = "markdown.showPreviewToSide";
            assert_eq!(on(&bindings, to_side), side, "{preset} on {platform}");
        }
    }
}
