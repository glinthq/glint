//! Sublime Text (`Preferences.sublime-settings` and the keymap of the system:
//! `Default (OSX).sublime-keymap`, `Default (Linux)…`, `Default (Windows)…`).

use serde_json::{Map, Value, json};

use super::{
    DetectedEditor, ImportOptions, ItemKind, PlanBuilder, approximate_theme, default_when,
};
use crate::keymap::{KeySequence, KeySyntax, KeymapEntry, KeymapPreset, Keystroke};

pub(super) fn plan(
    builder: &mut PlanBuilder<'_>,
    editor: &DetectedEditor,
    options: &ImportOptions,
) {
    let mut problems = Vec::new();
    if options.settings
        && let Some(path) = &editor.settings
        && let Some(Value::Object(map)) = super::read_jsonc(path, &mut problems)
    {
        plan_settings(builder, &map);
    }
    if options.keybindings {
        builder.preset(KeymapPreset::Sublime, "Sublime Text key bindings");
        if let Some(path) = &editor.keybindings
            && let Some(value) = super::read_jsonc(path, &mut problems)
        {
            plan_keymap(builder, &value);
        }
    }
    for p in problems {
        builder.problem(p);
    }
}

/// Plans `Preferences.sublime-settings`.
pub(super) fn plan_settings(builder: &mut PlanBuilder<'_>, map: &Map<String, Value>) {
    let mut excludes = Map::new();
    let mut exclude_sources = Vec::new();
    for (key, value) in map {
        let source = key.as_str();
        let mut set = |glint: &str, v: Value| builder.setting(source, None, glint, v, None);
        match (key.as_str(), value) {
            ("font_face", Value::String(_)) => set("editor.fontFamily", value.clone()),
            ("font_size", Value::Number(_)) => set("editor.fontSize", value.clone()),
            ("tab_size", Value::Number(_)) => set("editor.tabSize", value.clone()),
            ("translate_tabs_to_spaces", Value::Bool(_)) => {
                set("editor.insertSpaces", value.clone())
            }
            ("detect_indentation", Value::Bool(_)) => {
                set("editor.detectIndentation", value.clone())
            }
            ("word_wrap", Value::Bool(b)) => {
                set("editor.wordWrap", json!(if *b { "on" } else { "off" }))
            }
            ("word_wrap", Value::String(_)) => set("editor.wordWrap", json!("off")),
            ("wrap_width", Value::Number(n)) if n.as_u64().is_some_and(|w| w > 0) => {
                set("editor.wordWrapColumn", value.clone());
            }
            ("rulers", Value::Array(_)) => set("editor.rulers", value.clone()),
            ("draw_white_space", v) => {
                let mode = match v {
                    Value::String(s) => Some(s.as_str()),
                    Value::Array(items) => items.first().and_then(Value::as_str),
                    _ => None,
                };
                let glint = match mode {
                    Some("all") => "all",
                    Some("none") => "none",
                    Some("selection") => "selection",
                    _ => "",
                };
                if glint.is_empty() {
                    builder.unmapped(
                        ItemKind::Setting,
                        source,
                        value.clone(),
                        "unknown whitespace mode",
                    );
                } else {
                    set("editor.renderWhitespace", json!(glint));
                }
            }
            ("trim_trailing_white_space_on_save", v) => {
                let on = match v {
                    Value::Bool(b) => *b,
                    Value::String(s) => s != "none",
                    _ => false,
                };
                set("files.trimTrailingWhitespace", json!(on));
            }
            ("ensure_newline_at_eof_on_save", Value::Bool(_)) => {
                set("files.insertFinalNewline", value.clone());
            }
            ("save_on_focus_lost", Value::Bool(true)) => {
                set("files.autoSave", json!("onFocusChange"))
            }
            ("save_on_focus_lost", Value::Bool(false)) => set("files.autoSave", json!("off")),
            ("auto_match_enabled", Value::Bool(b)) => set(
                "editor.autoClosingBrackets",
                json!(if *b { "languageDefined" } else { "never" }),
            ),
            ("highlight_line", Value::Bool(b)) => {
                set(
                    "editor.renderLineHighlight",
                    json!(if *b { "line" } else { "none" }),
                );
            }
            ("line_numbers", Value::Bool(b)) => {
                set("editor.lineNumbers", json!(if *b { "on" } else { "off" }))
            }
            ("caret_style", Value::String(style)) => {
                let blink = match style.as_str() {
                    "smooth" => "smooth",
                    "phase" => "phase",
                    "blink" | "wide" => "blink",
                    "solid" => "solid",
                    _ => "",
                };
                if blink.is_empty() {
                    builder.unmapped(
                        ItemKind::Setting,
                        source,
                        value.clone(),
                        "unknown caret style",
                    );
                } else {
                    set("editor.cursorBlinking", json!(blink));
                }
            }
            ("block_caret", Value::Bool(b)) => set(
                "editor.cursorStyle",
                json!(if *b { "block" } else { "line" }),
            ),
            ("scroll_past_end", Value::Bool(_)) => {
                set("editor.scrollBeyondLastLine", value.clone())
            }
            ("color_scheme" | "theme", Value::String(name)) => {
                let name = name
                    .trim_end_matches(".sublime-color-scheme")
                    .trim_end_matches(".sublime-theme");
                let (theme, note) = approximate_theme(name);
                builder.setting(
                    source,
                    None,
                    "workbench.colorTheme",
                    json!(theme),
                    Some(note),
                );
            }
            ("file_exclude_patterns" | "folder_exclude_patterns", Value::Array(patterns)) => {
                for p in patterns.iter().filter_map(Value::as_str) {
                    let glob = if p.contains('/') {
                        p.to_string()
                    } else {
                        format!("**/{p}")
                    };
                    excludes.insert(glob, Value::Bool(true));
                }
                exclude_sources.push(source.to_string());
            }
            ("ignored_packages", _) => {}
            _ => builder.unmapped(
                ItemKind::Setting,
                source,
                value.clone(),
                "no Glint equivalent",
            ),
        }
    }
    if !excludes.is_empty() {
        builder.setting(
            exclude_sources.join(" + "),
            None,
            "files.exclude",
            Value::Object(excludes),
            None,
        );
    }
}

/// Maps a Sublime command (with its args) to a Glint command id.
fn map_command(command: &str, args: Option<&Value>) -> Option<&'static str> {
    let arg = |name: &str| args.and_then(|a| a.get(name));
    let arg_str = |name: &str| arg(name).and_then(Value::as_str);
    let arg_bool = |name: &str| arg(name).and_then(Value::as_bool);
    Some(match command {
        "save" => "workbench.action.files.save",
        "prompt_save_as" => "workbench.action.files.saveAs",
        "save_all" => "workbench.action.files.saveAll",
        "new_file" => "workbench.action.files.newUntitledFile",
        "prompt_open" | "prompt_open_file" => "workbench.action.files.openFileFolder",
        "close" | "close_file" => "workbench.action.closeActiveEditor",
        "close_all" => "workbench.action.closeAllEditors",
        "reopen_last_file" => "workbench.action.reopenClosedEditor",
        "new_window" => "workbench.action.newWindow",
        "exit" => "workbench.action.quit",
        "undo" => "undo",
        "redo" | "redo_or_repeat" => "redo",
        "cut" => "editor.action.clipboardCutAction",
        "copy" => "editor.action.clipboardCopyAction",
        "paste" | "paste_and_indent" => "editor.action.clipboardPasteAction",
        "select_all" => "editor.action.selectAll",
        "show_panel" => match arg_str("panel")? {
            "find" | "incremental_find" => "actions.find",
            "replace" => "editor.action.startFindReplaceAction",
            "find_in_files" => "workbench.action.findInFiles",
            _ => return None,
        },
        "find_next" => "editor.action.nextMatchFindAction",
        "find_prev" => "editor.action.previousMatchFindAction",
        "hide_panel" => "closeFindWidget",
        "toggle_comment" => {
            if arg_bool("block") == Some(true) {
                "editor.action.blockComment"
            } else {
                "editor.action.commentLine"
            }
        }
        "indent" => "editor.action.indentLines",
        "unindent" => "editor.action.outdentLines",
        "swap_line_up" => "editor.action.moveLinesUpAction",
        "swap_line_down" => "editor.action.moveLinesDownAction",
        "duplicate_line" => "editor.action.copyLinesDownAction",
        "join_lines" => "editor.action.joinLines",
        "run_macro_file" => {
            let file = arg_str("file")?;
            if file.ends_with("Delete Line.sublime-macro") {
                "editor.action.deleteLines"
            } else if file.ends_with("Add Line Before.sublime-macro") {
                "editor.action.insertLineBefore"
            } else if file.ends_with("Add Line.sublime-macro") {
                "editor.action.insertLineAfter"
            } else {
                return None;
            }
        }
        "select_lines" => {
            if arg_bool("forward") == Some(false) {
                "editor.action.insertCursorAbove"
            } else {
                "editor.action.insertCursorBelow"
            }
        }
        "find_under_expand" => "editor.action.addSelectionToNextFindMatch",
        "find_all_under" => "editor.action.selectHighlights",
        "expand_selection" => match arg_str("to") {
            Some("line") => "expandLineSelection",
            _ => "editor.action.smartSelect.expand",
        },
        "soft_undo" => "cursorUndo",
        "single_selection" => "removeSecondaryCursors",
        "show_overlay" => match (arg_str("overlay")?, arg_str("text"), arg_bool("show_files")) {
            ("command_palette", _, _) => "workbench.action.showCommands",
            ("goto", Some("@"), _) => "workbench.action.gotoSymbol",
            ("goto", Some(":"), _) => "workbench.action.gotoLine",
            ("goto", _, Some(true)) => "workbench.action.quickOpen",
            _ => return None,
        },
        "goto_symbol_in_project" => "workbench.action.showAllSymbols",
        "goto_definition" => "editor.action.revealDefinition",
        "goto_reference" => "editor.action.goToReferences",
        "move_to" if arg_str("to") == Some("brackets") => "editor.action.jumpToBracket",
        "jump_back" => "workbench.action.navigateBack",
        "jump_forward" => "workbench.action.navigateForward",
        "next_view" | "next_view_in_stack" => "workbench.action.nextEditor",
        "prev_view" | "prev_view_in_stack" => "workbench.action.previousEditor",
        "toggle_side_bar" => "workbench.action.toggleSidebarVisibility",
        "increase_font_size" => "workbench.action.zoomIn",
        "decrease_font_size" => "workbench.action.zoomOut",
        "reset_font_size" => "workbench.action.zoomReset",
        "toggle_full_screen" => "workbench.action.toggleFullScreen",
        "edit_settings" => "workbench.action.openSettings",
        "fold" => "editor.fold",
        "unfold" => "editor.unfold",
        "auto_complete" => "editor.action.triggerSuggest",
        _ => return None,
    })
}

/// Plans a Sublime `.sublime-keymap`.
pub(super) fn plan_keymap(builder: &mut PlanBuilder<'_>, root: &Value) {
    let Some(items) = root.as_array() else {
        builder.problem("Sublime keymap does not contain an array".into());
        return;
    };
    for item in items {
        let command = item.get("command").and_then(Value::as_str).unwrap_or("");
        let keys: Vec<&str> = item
            .get("keys")
            .and_then(Value::as_array)
            .map(|k| k.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let source = format!("{}: {command}", keys.join(" "));
        // Sublime's `primary` is ⌘ on macOS and Ctrl elsewhere (`super` is always the
        // ⌘ / logo key).
        let primary = if builder.platform.is_mac() {
            "super+"
        } else {
            "ctrl+"
        };
        let strokes: Result<Vec<Keystroke>, _> = keys
            .iter()
            .map(|k| Keystroke::parse_with(&k.replace("primary+", primary), KeySyntax::Sublime))
            .collect();
        let keys = match strokes.map(KeySequence::from_keystrokes) {
            Ok(Some(keys)) => keys,
            Ok(None) => {
                builder.unmapped(ItemKind::Keybinding, source, item.clone(), "missing keys");
                continue;
            }
            Err(e) => {
                builder.unmapped(
                    ItemKind::Keybinding,
                    source,
                    item.clone(),
                    format!("unsupported key: {e}"),
                );
                continue;
            }
        };
        let Some(glint) = map_command(command, item.get("args")) else {
            builder.unmapped(
                ItemKind::Keybinding,
                source,
                item.clone(),
                format!("command `{command}` has no Glint equivalent"),
            );
            continue;
        };
        let note = item
            .get("context")
            .is_some()
            .then(|| "Sublime context replaced by Glint's default condition".to_string());
        builder.keybinding(
            source,
            KeymapEntry {
                key: keys.to_vscode(),
                command: glint.to_string(),
                when: default_when(glint),
                args: None,
            },
            note,
        );
    }
}
