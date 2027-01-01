//! What an import carries over. Every file lives in a temporary folder; no real editor's
//! configuration is read.

use super::*;
use crate::jsonc::parse_jsonc;
use crate::keymap::Keymap;
use crate::settings::{LayerKind, SettingsStore};
use crate::test_support::TempDir;
use glint_platform::Platform;

const SUPPORT: &str = "Library/Application Support";

fn target(home: &TempDir) -> ImportTarget {
    ImportTarget::new(&ConfigPaths::new(home.path().join(".config/glint")))
}

/// The one editor of `kind` in this home folder.
fn editor(home: &TempDir, kind: EditorKind, platform: Platform) -> DetectedEditor {
    let editors = detect_editors_on(home.path(), platform);
    let of_kind = |editor: &DetectedEditor| editor.kind == kind;
    editors.into_iter().find(of_kind).expect("it is there")
}

fn plan(home: &TempDir, kind: EditorKind, platform: Platform) -> ImportPlan {
    let editor = editor(home, kind, platform);
    plan_import(&editor, &ImportOptions::on(platform), &target(home))
}

/// What the plan carries over, as the import page says it: a line an item, with its note.
fn carried(plan: &ImportPlan) -> Vec<String> {
    let line = |item: &ImportItem| match &item.note {
        Some(note) => format!("{} // {note}", item.edit.describe()),
        None => item.edit.describe(),
    };
    sorted(plan.applied.iter().map(line))
}

/// What it leaves out, and why.
fn left_out(plan: &ImportPlan) -> Vec<String> {
    let line = |item: &UnmappedItem| format!("{}: {}", item.source, item.reason);
    sorted(plan.unmapped.iter().map(line))
}

/// The lines in the alphabet's order: a JSON object's keys come in the file's order
/// or in the alphabet's, by the features the workspace is built with.
fn sorted(lines: impl Iterator<Item = String>) -> Vec<String> {
    let mut lines: Vec<String> = lines.collect();
    lines.sort_unstable();
    lines
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).expect("written")
}

const VSCODE_SETTINGS: &str = r#"{
    // my VS Code settings
    "editor.fontFamily": "Fira Code",
    "editor.fontSize": 14,
    "editor.tabSize": 2,
    "editor.formatOnSave": true,
    "editor.rulers": [80, 120],
    "editor.minimap.enabled": false,
    "files.autoSave": "afterDelay",
    "workbench.colorTheme": "Default Light Modern",
    "editor.cursorBlinking": "sparkle",
    "vim.useSystemClipboard": true,
    "rust-analyzer.check.command": "clippy",
    "[rust]": {
        "editor.defaultFormatter": "rust-lang.rust-analyzer",
        "editor.tabSize": 4,
    },
    "[javascript][typescript]": {
        "editor.defaultFormatter": "some.unknown-formatter",
        "editor.tabSize": 3,
    },
}"#;

const VSCODE_KEYBINDINGS: &str = r#"[
    // mine
    { "key": "cmd+d", "command": "-editor.action.addSelectionToNextFindMatch", "when": "editorFocus" },
    { "key": "cmd+d", "command": "editor.action.copyLinesDownAction", "when": "editorTextFocus" },
    { "key": "cmd+e", "command": "workbench.files.action.focusFilesExplorer" },
    { "key": "ctrl+t", "command": "workbench.action.terminal.new" },
    { "key": "cmd+i", "command": "composer.startComposerPrompt" },
    { "key": "cmd+u", "command": "undo", "when": "editorTextFocus &&" },
    { "key": "cmd+", "command": "undo" },
]"#;

/// The files of VS Code or of an editor made from it, on a Mac.
fn vscode_files(home: &TempDir, app: &str) {
    let user = format!("{SUPPORT}/{app}/User");
    home.write(&format!("{user}/settings.json"), VSCODE_SETTINGS);
    home.write(&format!("{user}/keybindings.json"), VSCODE_KEYBINDINGS);
}

/// VS Code's names are Glint's; what is called otherwise here is translated, and what
/// Glint has not is listed with the reason. Into an empty configuration it writes files
/// that start with what they are for.
#[test]
fn vscode_plan_maps_settings_and_keybindings() {
    let home = TempDir::new("import-vscode");
    vscode_files(&home, "Code");
    let all = plan(&home, EditorKind::VsCode, Platform::Mac);
    assert_eq!(all.source_name, "Visual Studio Code");
    assert_eq!(all.preset, Some(KeymapPreset::Vscode));
    assert_eq!((all.problems.len(), all.conflicts.len()), (0, 0));
    assert_eq!(
        carried(&all),
        [
            "[javascript] editor.tabSize = 3",
            "[rust] editor.defaultFormatter = \"rust-analyzer\" // extension rust-lang.rust-analyzer → rust-analyzer",
            "[rust] editor.tabSize = 4",
            "[typescript] editor.tabSize = 3",
            "cmd+d → -editor.action.addSelectionToNextFindMatch (when editorFocus)",
            "cmd+d → editor.action.copyLinesDownAction (when editorTextFocus)",
            "cmd+e → workbench.view.explorer // workbench.files.action.focusFilesExplorer → workbench.view.explorer",
            "ctrl+t → workbench.action.terminal.new",
            "editor.fontFamily = \"Fira Code\"",
            "editor.fontSize = 14",
            "editor.formatOnSave = true",
            "editor.rulers = [80,120]",
            "editor.tabSize = 2",
            "workbench.colorTheme = \"Nova Emerald Light\" // \"Default Light Modern\" is approximated by Nova Emerald Light",
        ]
    );
    assert_eq!(
        left_out(&all),
        [
            "[javascript][typescript] editor.defaultFormatter: formatter extension `some.unknown-formatter` has no Glint equivalent",
            "cmd+: undo: unsupported key: invalid key `cmd+`: missing key after modifiers",
            "cmd+i: composer.startComposerPrompt: command `composer.startComposerPrompt` is not available in Glint",
            "cmd+u: undo: unsupported `when` clause: unexpected end of clause (at offset 18)",
            "editor.cursorBlinking: value not supported by Glint: unknown variant `sparkle`, expected one of `blink`, `smooth`, `phase`, `expand`, `solid`",
            "editor.minimap.enabled: Glint has no minimap; the scrollbar shows change and problem markers",
            "files.autoSave: Glint does not use this setting yet",
            "rust-analyzer.check.command: no Glint equivalent",
            "vim.useSystemClipboard: Vim mode is not available yet",
        ]
    );

    // The two things a person can leave out.
    let options = ImportOptions {
        language_settings: false,
        keybindings: false,
        ..ImportOptions::on(Platform::Mac)
    };
    let of_vscode = editor(&home, EditorKind::VsCode, Platform::Mac);
    let some = plan_import(&of_vscode, &options, &target(&home));
    assert_eq!(some.preset, None);
    assert_eq!(
        carried(&some),
        [
            "editor.fontFamily = \"Fira Code\"",
            "editor.fontSize = 14",
            "editor.formatOnSave = true",
            "editor.rulers = [80,120]",
            "editor.tabSize = 2",
            "workbench.colorTheme = \"Nova Emerald Light\" // \"Default Light Modern\" is approximated by Nova Emerald Light",
        ]
    );

    apply(&all).expect("applied");
    let target = target(&home);
    let (settings, keymap) = (read(&target.settings), read(&target.keymap));
    assert!(settings.starts_with("// Glint settings (JSON with comments)."));
    assert!(keymap.starts_with("// Glint keybindings, applied on top of the keymap preset"));
    assert_eq!(
        parse_jsonc(&settings).expect("settings")["[rust]"],
        json!({ "editor.defaultFormatter": "rust-analyzer", "editor.tabSize": 4 })
    );
    let bindings = parse_jsonc(&keymap).expect("keymap");
    assert_eq!(bindings.as_array().map(Vec::len), Some(4));
}

/// The person's own values, shortcuts and comments stay unless they take the other
/// editor's. A second import finds nothing to do.
#[test]
fn vscode_apply_merges_preserving_comments_and_is_idempotent() {
    let home = TempDir::new("import-apply");
    home.write(
        &format!("{SUPPORT}/Cursor/User/settings.json"),
        r#"{ "[rust]": { "editor.tabSize": 4 }, "editor.fontSize": 14, "editor.tabSize": 2 }"#,
    );
    home.write(
        &format!("{SUPPORT}/Cursor/User/keybindings.json"),
        r#"[
            { "key": "cmd+d", "command": "editor.action.copyLinesDownAction", "when": "editorTextFocus" },
            { "key": "ctrl+t", "command": "workbench.action.terminal.new" }
        ]"#,
    );
    let settings = home.write(
        ".config/glint/settings.json",
        r#"// my Glint settings
{
    "editor.fontSize": 15, // keep me
    "[rust]": { "editor.rulers": [100] }
}
"#,
    );
    let keymap = home.write(
        ".config/glint/keymap.json",
        r#"[
    // Glint keys
    { "key": "ctrl+t", "command": "workbench.action.terminal.toggleTerminal" }
]
"#,
    );
    let plan_again = || plan(&home, EditorKind::Cursor, Platform::Mac);

    let mut plan = plan_again();
    let line = |c: &Conflict| {
        let existing = c.existing.get("command").unwrap_or(&c.existing);
        format!("{} over {existing}", c.edit.describe())
    };
    let conflicts: Vec<String> = plan.conflicts.iter().map(line).collect();
    assert_eq!(
        conflicts,
        [
            "editor.fontSize = 14 over 15",
            r#"ctrl+t → workbench.action.terminal.new over "workbench.action.terminal.toggleTerminal""#,
        ]
    );
    let report = ApplyReport {
        settings_written: Some(settings.clone()),
        keymap_written: Some(keymap.clone()),
        settings_changed: 2,
        keybindings_added: 1,
    };
    assert_eq!(apply(&plan).expect("applied"), report);
    assert_eq!(
        read(&settings),
        r#"// my Glint settings
{
    "editor.fontSize": 15, // keep me
    "[rust]": {
        "editor.rulers": [100],
        "editor.tabSize": 4
    },
    "editor.tabSize": 2
}
"#
    );
    assert_eq!(
        read(&keymap),
        r#"[
    // Glint keys
    { "key": "ctrl+t", "command": "workbench.action.terminal.toggleTerminal" },
    {
        "key": "cmd+d",
        "command": "editor.action.copyLinesDownAction",
        "when": "editorTextFocus"
    }
]
"#
    );

    let again = plan_again();
    assert!(carried(&again).contains(&"cmd+d → editor.action.copyLinesDownAction (when editorTextFocus) // already in keymap.json".to_owned()));
    assert_eq!(apply(&again).expect("applied"), ApplyReport::default());

    // With the other editor's side taken, Glint does what the files now say.
    plan.resolve_all(ConflictResolution::UseImported);
    apply(&plan).expect("applied");
    let mut store = SettingsStore::new();
    let problems = store
        .set_text(LayerKind::User, &read(&settings))
        .diagnostics;
    assert_eq!(
        (problems.len(), store.settings().editor.font_size),
        (0, 14.0)
    );
    assert_eq!(store.for_language("rust").editor.tab_size, 4);
    let mut bindings = Keymap::new(KeymapPreset::Vscode, Platform::Mac);
    assert!(
        bindings
            .set_user_text(&read(&keymap))
            .diagnostics
            .is_empty()
    );
    let shown = bindings.primary_keys("workbench.action.terminal.new");
    assert_eq!(shown.expect("keys").to_vscode(), "ctrl+t");
}

/// A file with an error stays as it is, and the error is said before and after.
#[test]
fn apply_refuses_broken_glint_files() {
    let home = TempDir::new("import-broken");
    vscode_files(&home, "Code");
    let broken = "{ \"editor.fontSize\": 15,, }";
    let settings = home.write(".config/glint/settings.json", broken);
    let plan = plan(&home, EditorKind::VsCode, Platform::Mac);
    let problem = format!(
        "{}:1:25: error: Unexpected token in object",
        settings.display()
    );
    assert_eq!(plan.problems, std::slice::from_ref(&problem));
    let error = apply(&plan).expect_err("a broken file");
    assert_eq!(error.to_string(), problem);
    assert_eq!(read(&settings), broken);
}

/// Keys that VS Code and its extensions have under the same name, from a file picked by hand.
#[test]
fn vscode_keys_import_as_they_are() {
    let home = TempDir::new("import-same-keys");
    let settings = home.write(
        "anywhere/settings.json",
        r#"{
            "editor.fontSize": 20,
            "editor.linkedEditing": false,
            "highlight-matching-tag.enabled": false,
            "editor.links": false,
            "errorLens.enabled": true,
            "errorLens.enabledDiagnosticLevels": ["error", "warning"],
            "errorLens.messageTemplate": "$message ($code)",
            "errorLens.messageMaxChars": 120,
            "errorLens.delay": 250,
            "errorLens.followCursor": "activeLine"
        }"#,
    );
    let by_hand = DetectedEditor::from_files(EditorKind::VsCodium, Some(settings), None);
    let plan = plan_import(&by_hand, &ImportOptions::on(Platform::Mac), &target(&home));
    assert_eq!(
        carried(&plan),
        [
            "editor.fontSize = 20",
            "editor.linkedEditing = false",
            "editor.links = false",
            "errorLens.delay = 250",
            "errorLens.enabled = true",
            "errorLens.enabledDiagnosticLevels = [\"error\",\"warning\"]",
            "errorLens.followCursor = \"activeLine\"",
            "errorLens.messageMaxChars = 120",
            "errorLens.messageTemplate = \"$message ($code)\"",
            "highlight-matching-tag.enabled = false",
        ]
    );
    assert_eq!((plan.unmapped.len(), plan.problems.len()), (0, 0));
}

/// Zed's settings have names and values of their own, a language's too; its shortcuts
/// name actions. `null` takes the preset's shortcut away in that part of the window alone:
/// the same keys go on moving an issue on the board.
#[test]
fn zed_plan() {
    let home = TempDir::new("import-zed");
    home.write(
        ".config/zed/settings.json",
        r#"{
            // Zed
            "base_keymap": "VSCode",
            "buffer_font_family": "Zed Mono",
            "ui_font_family": "Inter",
            "buffer_font_size": 15,
            "buffer_line_height": "comfortable",
            "theme": { "mode": "system", "light": "One Light", "dark": "One Dark" },
            "tab_size": 2,
            "hard_tabs": false,
            "soft_wrap": "editor_width",
            "autosave": { "after_delay": { "milliseconds": 500 } },
            "vim_mode": true,
            "format_on_save": "off",
            "relative_line_numbers": true,
            "file_scan_exclusions": ["**/.git", "**/target"],
            "terminal": { "font_size": 12, "shell": { "program": "/bin/zsh" }, "dock": "bottom" },
            "languages": {
                "Rust": { "tab_size": 4, "format_on_save": "on" },
                "Elixir": { "tab_size": 2 }
            },
            "telemetry": { "metrics": false }
        }"#,
    );
    home.write(
        ".config/zed/keymap.json",
        r#"[
            { "bindings": { "cmd-shift-p": "command_palette::Toggle", "cmd-k cmd-s": "zed::OpenKeymap" } },
            { "context": "Editor", "bindings": {
                "cmd-d": ["editor::SelectNext", { "replace_newest": false }],
                "alt-up": null,
                "cmd-f": null,
                "cmd-g": null,
                "pagedown": null,
                "ctrl-x ctrl-c": "editor::SomethingUnknown"
            } },
            { "context": "Terminal", "bindings": { "cmd-p": null } },
            { "context": "ProjectPanel", "bindings": { "down": null, "cmd-backspace": null } },
            { "context": "vim_mode == normal", "bindings": { "j": "vim::Down" } }
        ]"#,
    );
    let plan = plan(&home, EditorKind::Zed, Platform::Mac);
    assert_eq!(
        (plan.preset, plan.problems.len()),
        (Some(KeymapPreset::Zed), 0)
    );
    assert_eq!(
        carried(&plan),
        [
            "[rust] editor.formatOnSave = true",
            "[rust] editor.tabSize = 4",
            "alt+up → -editor.action.moveLinesUpAction // unbound in Zed",
            "cmd+backspace → -moveFileToTrash // unbound in Zed",
            "cmd+d → editor.action.addSelectionToNextFindMatch (when editorTextFocus) // action arguments are not imported",
            "cmd+f → -actions.find // unbound in Zed",
            "cmd+f → -settings.action.search // unbound in Zed",
            "cmd+f → actions.find (when (editorFocus || editorIsOpen) && !editorTextFocus) // unbound in Zed",
            "cmd+f → settings.action.search (when inSettingsEditor && !editorTextFocus) // unbound in Zed",
            "cmd+g → -editor.action.nextMatchFindAction // unbound in Zed",
            "cmd+k cmd+s → workbench.action.openGlobalKeybindings",
            "cmd+p → -workbench.action.quickOpen // unbound in Zed",
            "cmd+p → workbench.action.quickOpen (when !terminalFocus) // unbound in Zed",
            "down → -list.focusDown // unbound in Zed",
            "down → list.focusDown (when listFocus && !inputFocus && !filesExplorerFocus) // unbound in Zed",
            "editor.fontFamily = \"Zed Mono\"",
            "editor.fontSize = 15",
            "editor.formatOnSave = false",
            "editor.insertSpaces = true",
            "editor.lineHeight = 1.618",
            "editor.lineNumbers = \"relative\"",
            "editor.tabSize = 2",
            "editor.wordWrap = \"on\"",
            "files.exclude = {\"**/.git\":true,\"**/target\":true}",
            "glint.keymap.preset = \"zed\" // Zed keyboard shortcuts as the base keymap",
            "glint.terminal.shell = \"/bin/zsh\"",
            "glint.ui.fontFamily = \"Inter\"",
            "pagedown → -cursorPageDown // unbound in Zed",
            "shift+cmd+p → workbench.action.showCommands",
            "terminal.integrated.fontSize = 12",
            "window.autoDetectColorScheme = true",
            "workbench.colorTheme = \"Nova Emerald Dark\" // \"One Dark\" is approximated by Nova Emerald Dark",
        ]
    );
    assert_eq!(
        left_out(&plan),
        [
            "autosave: Glint does not use this setting yet",
            "ctrl-x ctrl-c (Editor): \"editor::SomethingUnknown\": action `editor::SomethingUnknown` has no Glint equivalent",
            "j (vim_mode == normal): \"vim::Down\": context `vim_mode == normal` has no Glint equivalent",
            "languages.Elixir: language `Elixir` is not supported by Glint yet",
            "terminal.dock: no Glint equivalent",
            "vim_mode: modal editing is not available yet",
        ]
    );
}

/// Sublime's shortcuts name a command with arguments; its conditions are replaced by the
/// one Glint has for the command.
#[test]
fn sublime_plan() {
    let home = TempDir::new("import-sublime");
    let user = format!("{SUPPORT}/Sublime Text/Packages/User");
    home.write(
        &format!("{user}/Preferences.sublime-settings"),
        r#"{
            // Sublime
            "font_face": "Menlo",
            "font_size": 13,
            "translate_tabs_to_spaces": true,
            "draw_white_space": ["all"],
            "trim_trailing_white_space_on_save": "all",
            "save_on_focus_lost": true,
            "caret_style": "phase",
            "color_scheme": "Breakers.sublime-color-scheme",
            "file_exclude_patterns": ["*.pyc"],
            "folder_exclude_patterns": [".git", "node_modules"],
            "ignored_packages": ["Vintage"],
            "spell_check": true,
        }"#,
    );
    home.write(
        &format!("{user}/Default (OSX).sublime-keymap"),
        r#"[
            { "keys": ["super+shift+d"], "command": "duplicate_line" },
            { "keys": ["super+k", "super+u"], "command": "upper_case" },
            { "keys": ["ctrl+shift+up"], "command": "select_lines", "args": { "forward": false } },
            { "keys": ["super+alt+g"], "command": "show_overlay", "args": { "overlay": "goto", "text": "@" } },
            { "keys": ["escape"], "command": "single_selection", "context": [{ "key": "num_selections", "operator": "not_equal", "operand": 1 }] }
        ]"#,
    );
    let plan = plan(&home, EditorKind::Sublime, Platform::Mac);
    assert_eq!(
        (plan.preset, plan.problems.len()),
        (Some(KeymapPreset::Sublime), 0)
    );
    assert_eq!(
        carried(&plan),
        [
            "alt+cmd+g → workbench.action.gotoSymbol",
            "ctrl+shift+up → editor.action.insertCursorAbove (when editorTextFocus)",
            "editor.cursorBlinking = \"phase\"",
            "editor.fontFamily = \"Menlo\"",
            "editor.fontSize = 13",
            "editor.insertSpaces = true",
            "editor.renderWhitespace = \"all\"",
            "escape → removeSecondaryCursors (when editorHasMultipleSelections && textInputFocus) // Sublime context replaced by Glint's default condition",
            "files.exclude = {\"**/*.pyc\":true,\"**/.git\":true,\"**/node_modules\":true}",
            "files.trimTrailingWhitespace = true",
            "glint.keymap.preset = \"sublime\" // Sublime Text keyboard shortcuts as the base keymap",
            "shift+cmd+d → editor.action.copyLinesDownAction (when editorTextFocus && !editorReadonly)",
            "workbench.colorTheme = \"Nova Emerald Light\" // \"Breakers\" is approximated by Nova Emerald Light",
        ]
    );
    assert_eq!(
        left_out(&plan),
        [
            "save_on_focus_lost: Glint does not use this setting yet",
            "spell_check: no Glint equivalent",
            "super+k super+u: upper_case: command `upper_case` has no Glint equivalent",
        ]
    );
}

/// A shortcut of a JetBrains keymap replaces the ones its preset has for the action, and
/// an action without one loses them.
#[test]
fn jetbrains_plan() {
    let home = TempDir::new("import-jetbrains");
    home.write(
        &format!("{SUPPORT}/JetBrains/RustRover2025.2/keymaps/Mine.xml"),
        r#"<keymap version="1" name="Mine" parent="Mac OS X 10.5+">
  <action id="EditorDuplicate"><keyboard-shortcut first-keystroke="meta shift D" /></action>
  <action id="GotoLine" />
  <action id="SomePlugin.Action"><keyboard-shortcut first-keystroke="ctrl Q" /></action>
</keymap>"#,
    );
    let plan = plan(&home, EditorKind::JetBrains, Platform::Mac);
    assert_eq!(
        (plan.preset, plan.problems.len()),
        (Some(KeymapPreset::Jetbrains), 0)
    );
    assert_eq!(
        carried(&plan),
        [
            " → -editor.action.copyLinesDownAction // the JetBrains keymap replaces this command's shortcuts",
            " → -workbench.action.gotoLine // unbound in the JetBrains keymap",
            "glint.keymap.preset = \"jetbrains\" // JetBrains keyboard shortcuts as the base keymap",
            "shift+cmd+d → editor.action.copyLinesDownAction (when editorTextFocus && !editorReadonly)",
        ]
    );
    assert_eq!(
        left_out(&plan),
        [
            "Mine.xml: SomePlugin.Action: action `SomePlugin.Action` has no Glint equivalent",
            "RustRover 2025.2 settings: JetBrains IDE settings are not imported; only the keymap is",
        ]
    );

    // What it writes takes the preset's ⌘D away.
    apply(&plan).expect("applied");
    let mut keymap = Keymap::new(KeymapPreset::Jetbrains, Platform::Mac);
    let written = keymap.set_user_text(&read(&target(&home).keymap));
    assert!(written.diagnostics.is_empty(), "{:?}", written.diagnostics);
    let keys_of = |command: &str| -> Vec<String> {
        let of = keymap.bindings().iter().filter(|b| b.command == command);
        of.map(|binding| binding.keys.to_vscode()).collect()
    };
    assert_eq!(
        keys_of("editor.action.copyLinesDownAction"),
        ["shift+cmd+d"]
    );
    assert_eq!(keys_of("workbench.action.gotoLine"), [""; 0]);
}

/// Only the keymap in use counts, with the ones it is made from; what it says over its
/// parent wins.
#[test]
fn jetbrains_imports_only_the_active_keymap_chain() {
    let home = TempDir::new("import-jetbrains-active");
    let ide = format!("{SUPPORT}/JetBrains/IntelliJIdea2025.2");
    home.write(
        &format!("{ide}/keymaps/Base.xml"),
        r#"<keymap version="1" name="Base" parent="VSCode OSX">
  <action id="GotoLine"><keyboard-shortcut first-keystroke="meta L" /></action>
  <action id="EditorDuplicate"><keyboard-shortcut first-keystroke="meta D" /></action>
</keymap>"#,
    );
    home.write(
        &format!("{ide}/keymaps/Derived.xml"),
        r#"<keymap version="1" name="Derived" parent="Base">
  <action id="GotoLine"><keyboard-shortcut first-keystroke="ctrl G" /></action>
</keymap>"#,
    );
    home.write(
        &format!("{ide}/keymaps/Unused.xml"),
        r#"<keymap version="1" name="Unused" parent="Mac OS X 10.5+">
  <action id="FindUsages"><keyboard-shortcut first-keystroke="meta U" /></action>
</keymap>"#,
    );
    home.write(
        &format!("{ide}/options/mac/keymap.xml"),
        r#"<application><component name="KeymapManager"><active_keymap name="Derived" /></component></application>"#,
    );
    let plan = plan(&home, EditorKind::JetBrains, Platform::Mac);
    assert_eq!(
        (plan.preset, plan.problems.len()),
        (Some(KeymapPreset::Vscode), 0)
    );
    assert_eq!(
        carried(&plan),
        [
            " → -editor.action.copyLinesDownAction // the JetBrains keymap replaces this command's shortcuts",
            " → -workbench.action.gotoLine // the JetBrains keymap replaces this command's shortcuts",
            "cmd+d → editor.action.copyLinesDownAction (when editorTextFocus && !editorReadonly)",
            "ctrl+g → workbench.action.gotoLine (when Workspace && !ViewTakesCtrlG)",
        ]
    );
    assert_eq!(
        left_out(&plan),
        [
            "IntelliJ IDEA 2025.2 settings: JetBrains IDE settings are not imported; only the keymap is",
            "Unused.xml: keymap \"Unused\" is not the active keymap (Derived)",
        ]
    );
}

/// Files are read as the system they were written on has them: the shell of that system,
/// its `secondary` and `primary` modifier, its `env`.
#[test]
fn imports_follow_the_platform_of_the_other_editor() {
    let home = TempDir::new("import-linux");
    home.write(
        ".config/Code/User/settings.json",
        r#"{
            "terminal.integrated.shell.linux": "/usr/bin/fish",
            "terminal.integrated.shell.osx": "/bin/zsh",
            "terminal.integrated.profiles.linux": { "fish": { "path": "fish" } },
        }"#,
    );
    home.write(
        ".config/Code/User/keybindings.json",
        r#"[{ "key": "ctrl+alt+t", "command": "workbench.action.terminal.new" }]"#,
    );
    home.write(
        ".config/zed/settings.json",
        r#"{ "terminal": { "env": { "EDITOR": "glint" } } }"#,
    );
    home.write(
        ".config/zed/keymap.json",
        r#"[{ "bindings": { "secondary-shift-y": "workspace::Save" } }]"#,
    );
    home.write(
        ".config/sublime-text/Packages/User/Default (Linux).sublime-keymap",
        r#"[{ "keys": ["primary+shift+y"], "command": "save" }]"#,
    );
    let on = |kind: EditorKind, platform: Platform| {
        let editor = editor(&home, kind, Platform::Linux);
        let plan = plan_import(&editor, &ImportOptions::on(platform), &target(&home));
        [carried(&plan), left_out(&plan)].concat()
    };
    assert_eq!(
        on(EditorKind::VsCode, Platform::Linux),
        [
            "ctrl+alt+t → workbench.action.terminal.new",
            "glint.terminal.shell = \"/usr/bin/fish\"",
            "terminal.integrated.profiles.linux: terminal profiles are not imported; set glint.terminal.shell",
            "terminal.integrated.shell.osx: a setting for another system (osx)",
        ]
    );
    assert_eq!(
        on(EditorKind::VsCode, Platform::Mac),
        [
            "ctrl+alt+t → workbench.action.terminal.new",
            "glint.terminal.shell = \"/bin/zsh\"",
            "terminal.integrated.profiles.linux: terminal profiles are not imported; set glint.terminal.shell",
            "terminal.integrated.shell.linux: a setting for another system (linux)",
        ]
    );
    let zed = "glint.keymap.preset = \"zed\" // Zed keyboard shortcuts as the base keymap";
    assert_eq!(
        on(EditorKind::Zed, Platform::Linux),
        [
            "ctrl+shift+y → workbench.action.files.save",
            zed,
            "terminal.integrated.env.linux = {\"EDITOR\":\"glint\"}",
        ]
    );
    assert_eq!(
        on(EditorKind::Zed, Platform::Mac),
        [
            zed,
            "shift+cmd+y → workbench.action.files.save",
            "terminal.integrated.env.osx = {\"EDITOR\":\"glint\"}",
        ]
    );
    let on_sublime = |platform| on(EditorKind::Sublime, platform).join("\n");
    assert!(on_sublime(Platform::Linux).contains("ctrl+shift+y → workbench.action.files.save"));
    assert!(on_sublime(Platform::Mac).contains("shift+cmd+y → workbench.action.files.save"));
}
