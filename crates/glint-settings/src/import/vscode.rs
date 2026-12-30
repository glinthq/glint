//! VS Code, Cursor, Windsurf and VSCodium (`settings.json`, `keybindings.json`).
//!
//! Glint reuses VS Code keys and command ids, so most items map directly; the tables
//! below cover keys and commands whose Glint equivalent differs.

use serde_json::{Value, json};

use glint_platform::Platform;

use super::{DetectedEditor, ImportOptions, ItemKind, PlanBuilder, approximate_theme, is_command};
use crate::keymap::{KeymapEntry, KeymapPreset};
use crate::settings::{is_known_key, parse_language_key};

/// VS Code commands with a different (or approximate) Glint id.
const COMMAND_ALIASES: &[(&str, &str)] = &[
    (
        "workbench.files.action.focusFilesExplorer",
        "workbench.view.explorer",
    ),
    (
        "workbench.explorer.fileView.focus",
        "workbench.view.explorer",
    ),
    ("workbench.action.focusSideBar", "workbench.view.explorer"),
    ("workbench.view.search", "workbench.action.findInFiles"),
    (
        "workbench.action.focusFirstEditorGroup",
        "workbench.action.focusActiveEditorGroup",
    ),
    (
        "workbench.action.files.openFile",
        "workbench.action.files.openFileFolder",
    ),
    (
        "workbench.action.files.openFolder",
        "workbench.action.files.openFileFolder",
    ),
    (
        "workbench.action.splitEditorRight",
        "workbench.action.splitEditor",
    ),
    (
        "workbench.action.nextEditorInGroup",
        "workbench.action.nextEditor",
    ),
    (
        "workbench.action.previousEditorInGroup",
        "workbench.action.previousEditor",
    ),
    (
        "workbench.action.terminal.newInActiveWorkspace",
        "workbench.action.terminal.new",
    ),
    (
        "workbench.action.openGlobalSettings",
        "workbench.action.openSettings",
    ),
    (
        "workbench.action.openSettings2",
        "workbench.action.openSettings",
    ),
    (
        "workbench.action.closeEditorsInGroup",
        "workbench.action.closeAllEditors",
    ),
    (
        "workbench.action.quickOpenView",
        "workbench.action.quickOpen",
    ),
    (
        "editor.action.goToDeclaration",
        "editor.action.revealDefinition",
    ),
    (
        "editor.action.referenceSearch.trigger",
        "editor.action.goToReferences",
    ),
    ("actions.findWithSelection", "actions.find"),
    (
        "editor.action.duplicateSelection",
        "editor.action.copyLinesDownAction",
    ),
    ("cursorWordRight", "cursorWordEndRight"),
    ("cursorWordRightSelect", "cursorWordEndRightSelect"),
    ("cursorWordStartLeft", "cursorWordLeft"),
    ("cursorWordStartLeftSelect", "cursorWordLeftSelect"),
    ("cursorLineStart", "cursorHome"),
    ("cursorLineEnd", "cursorEnd"),
];

/// VS Code extension ids of formatters → Glint formatter names.
const FORMATTERS: &[(&str, &str)] = &[
    ("rust-lang.rust-analyzer", "rust-analyzer"),
    ("esbenp.prettier-vscode", "prettier"),
    ("biomejs.biome", "biome"),
    ("dbaeumer.vscode-eslint", "eslint"),
    ("ms-python.black-formatter", "black"),
    ("ms-python.autopep8", "autopep8"),
    ("charliermarsh.ruff", "ruff"),
    ("golang.go", "gopls"),
    ("llvm-vs-code-extensions.vscode-clangd", "clangd"),
    ("xaver.clang-format", "clang-format"),
    ("ms-vscode.cpptools", "clang-format"),
    ("tamasfe.even-better-toml", "taplo"),
    ("redhat.vscode-yaml", "yaml-language-server"),
    (
        "vscode.json-language-features",
        "vscode-json-language-server",
    ),
    ("sumneko.lua", "lua-language-server"),
    ("johnnymorganz.stylua", "stylua"),
    ("foxundermoon.shell-format", "shfmt"),
    ("vscode.markdown-language-features", "markdown"),
    (
        "vscode.html-language-features",
        "vscode-html-language-server",
    ),
    ("vscode.css-language-features", "vscode-css-language-server"),
];

/// How one VS Code setting maps.
enum Mapping {
    Direct,
    Mapped {
        key: &'static str,
        value: Value,
        note: Option<String>,
    },
    Unmapped(String),
}

fn map_setting(key: &str, value: &Value, source: &str, platform: Platform) -> Mapping {
    // VS Code keeps a setting per system (`….osx`, `.linux`, `.windows`); only the
    // one of the system the file was written on says anything here.
    if let Some(os) = key.strip_prefix("terminal.integrated.shell.") {
        return if os == platform.settings_suffix() {
            Mapping::Mapped {
                key: "glint.terminal.shell",
                value: value.clone(),
                note: None,
            }
        } else {
            Mapping::Unmapped(format!("a setting for another system ({os})"))
        };
    }
    if key.starts_with("terminal.integrated.defaultProfile.")
        || key.starts_with("terminal.integrated.profiles.")
    {
        return Mapping::Unmapped(
            "terminal profiles are not imported; set glint.terminal.shell".into(),
        );
    }
    match key {
        "workbench.colorTheme" => match value.as_str() {
            Some(name) if name.starts_with("Nova Emerald") => Mapping::Direct,
            Some(name) => {
                let (theme, note) = approximate_theme(name);
                Mapping::Mapped {
                    key: "workbench.colorTheme",
                    value: json!(theme),
                    note: Some(note),
                }
            }
            None => Mapping::Unmapped("theme name must be a string".into()),
        },
        // Icon themes are read from the extensions VS Code has installed.
        "workbench.iconTheme" => Mapping::Direct,
        "workbench.preferredDarkColorTheme" | "workbench.preferredLightColorTheme" => {
            match value.as_str() {
                Some(name) if name.starts_with("Nova Emerald") => Mapping::Direct,
                _ => Mapping::Unmapped(format!("{source} themes are not available in Glint")),
            }
        }
        "editor.defaultFormatter" => match value.as_str() {
            None => Mapping::Direct,
            Some(id) => match FORMATTERS
                .iter()
                .find(|(ext, _)| ext.eq_ignore_ascii_case(id))
            {
                Some((_, name)) => Mapping::Mapped {
                    key: "editor.defaultFormatter",
                    value: json!(name),
                    note: Some(format!("extension {id} → {name}")),
                },
                None => Mapping::Unmapped(format!(
                    "formatter extension `{id}` has no Glint equivalent"
                )),
            },
        },
        "workbench.sideBar.location" | "workbench.panel.defaultLocation" => Mapping::Unmapped(
            "island contents are configured with glint.layout.left/bottom/right".into(),
        ),
        k if k.starts_with("editor.minimap.") => Mapping::Unmapped(
            "Glint has no minimap; the scrollbar shows change and problem markers".into(),
        ),
        k if k.starts_with("vim.") => Mapping::Unmapped("Vim mode is not available yet".into()),
        k if [
            "cursor.",
            "windsurf.",
            "github.copilot",
            "chat.",
            "codeium.",
        ]
        .iter()
        .any(|p| k.starts_with(p)) =>
        {
            Mapping::Unmapped(format!("AI features of {source} are not imported"))
        }
        k if is_known_key(k) => Mapping::Direct,
        _ => Mapping::Unmapped("no Glint equivalent".into()),
    }
}

fn map_command(command: &str) -> Option<(&str, Option<String>)> {
    if is_command(command) {
        return Some((command, None));
    }
    COMMAND_ALIASES
        .iter()
        .find(|(from, _)| *from == command)
        .map(|(from, to)| (*to, Some(format!("{from} → {to}"))))
}

pub(super) fn plan(
    builder: &mut PlanBuilder<'_>,
    editor: &DetectedEditor,
    options: &ImportOptions,
) {
    let source_name = editor.name.clone();
    let mut problems = Vec::new();
    if (options.settings || options.language_settings)
        && let Some(path) = &editor.settings
        && let Some(value) = super::read_jsonc(path, &mut problems)
    {
        plan_settings(builder, &value, options, &source_name);
    }
    if options.keybindings {
        builder.preset(
            KeymapPreset::Vscode,
            format!("{source_name} keyboard shortcuts"),
        );
        if let Some(path) = &editor.keybindings
            && let Some(value) = super::read_jsonc(path, &mut problems)
        {
            plan_keybindings(builder, &value);
        }
    }
    for p in problems {
        builder.problem(p);
    }
}

/// Plans VS Code-format settings.
pub(super) fn plan_settings(
    builder: &mut PlanBuilder<'_>,
    root: &Value,
    options: &ImportOptions,
    source_name: &str,
) {
    let Some(map) = root.as_object() else {
        builder.problem("settings.json does not contain an object".into());
        return;
    };
    for (key, value) in map {
        if let Some(languages) = parse_language_key(key) {
            if !options.language_settings {
                continue;
            }
            let Some(block) = value.as_object() else {
                builder.unmapped(
                    ItemKind::Setting,
                    key.clone(),
                    value.clone(),
                    "language block must be an object",
                );
                continue;
            };
            for language in &languages {
                for (inner, inner_value) in block {
                    let source = format!("{key} {inner}");
                    add(
                        builder,
                        source,
                        Some(language),
                        inner,
                        inner_value,
                        source_name,
                    );
                }
            }
        } else if options.settings {
            add(builder, key.clone(), None, key, value, source_name);
        }
    }
}

fn add(
    builder: &mut PlanBuilder<'_>,
    source: String,
    language: Option<&str>,
    key: &str,
    value: &Value,
    source_name: &str,
) {
    match map_setting(key, value, source_name, builder.platform) {
        Mapping::Direct => builder.setting(source, language, key, value.clone(), None),
        Mapping::Mapped { key, value, note } => builder.setting(source, language, key, value, note),
        Mapping::Unmapped(reason) => {
            builder.unmapped(ItemKind::Setting, source, value.clone(), reason)
        }
    }
}

/// Plans a VS Code-format `keybindings.json`.
pub(super) fn plan_keybindings(builder: &mut PlanBuilder<'_>, root: &Value) {
    let Some(items) = root.as_array() else {
        builder.problem("keybindings.json does not contain an array".into());
        return;
    };
    for item in items {
        let Ok(entry) = serde_json::from_value::<KeymapEntry>(item.clone()) else {
            builder.unmapped(
                ItemKind::Keybinding,
                item.to_string(),
                item.clone(),
                "not a keybinding object",
            );
            continue;
        };
        let removal = entry.is_removal();
        let id = entry.command.trim_start_matches('-');
        let source = format!("{}: {}", entry.key, entry.command);
        let Some((glint_id, note)) = map_command(id) else {
            builder.unmapped(
                ItemKind::Keybinding,
                source,
                item.clone(),
                format!("command `{id}` is not available in Glint"),
            );
            continue;
        };
        let command = if removal {
            format!("-{glint_id}")
        } else {
            glint_id.to_string()
        };
        builder.keybinding(source, KeymapEntry { command, ..entry }, note);
    }
}
