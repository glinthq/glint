//! Zed (`~/.config/zed/settings.json`, `keymap.json`).

use serde_json::{Map, Value, json};

use super::{DetectedEditor, ImportOptions, ItemKind, PlanBuilder, approximate_theme};
use crate::keymap::{KeySequence, KeySyntax, KeymapEntry, KeymapPreset, WhenExpr};

/// Zed actions → Glint command ids.
const ACTIONS: &[(&str, &str)] = &[
    ("workspace::Save", "workbench.action.files.save"),
    ("workspace::SaveAs", "workbench.action.files.saveAs"),
    ("workspace::SaveAll", "workbench.action.files.saveAll"),
    (
        "workspace::NewFile",
        "workbench.action.files.newUntitledFile",
    ),
    ("workspace::Open", "workbench.action.files.openFileFolder"),
    ("projects::OpenRecent", "workbench.action.openRecent"),
    ("workspace::NewWindow", "workbench.action.newWindow"),
    ("zed::Quit", "workbench.action.quit"),
    ("file_finder::Toggle", "workbench.action.quickOpen"),
    ("command_palette::Toggle", "workbench.action.showCommands"),
    (
        "pane::CloseActiveItem",
        "workbench.action.closeActiveEditor",
    ),
    ("pane::CloseAllItems", "workbench.action.closeAllEditors"),
    (
        "pane::ReopenClosedItem",
        "workbench.action.reopenClosedEditor",
    ),
    ("pane::ActivateNextItem", "workbench.action.nextEditor"),
    (
        "pane::ActivatePreviousItem",
        "workbench.action.previousEditor",
    ),
    ("pane::ActivatePrevItem", "workbench.action.previousEditor"),
    ("pane::SplitRight", "workbench.action.splitEditor"),
    ("pane::GoBack", "workbench.action.navigateBack"),
    ("pane::GoForward", "workbench.action.navigateForward"),
    ("pane::DeploySearch", "workbench.action.findInFiles"),
    ("workspace::NewSearch", "workbench.action.findInFiles"),
    ("editor::Undo", "undo"),
    ("editor::Redo", "redo"),
    ("editor::Cut", "editor.action.clipboardCutAction"),
    ("editor::Copy", "editor.action.clipboardCopyAction"),
    ("editor::Paste", "editor.action.clipboardPasteAction"),
    ("editor::SelectAll", "editor.action.selectAll"),
    ("buffer_search::Deploy", "actions.find"),
    (
        "buffer_search::DeployReplace",
        "editor.action.startFindReplaceAction",
    ),
    (
        "search::SelectNextMatch",
        "editor.action.nextMatchFindAction",
    ),
    (
        "search::SelectPreviousMatch",
        "editor.action.previousMatchFindAction",
    ),
    (
        "search::SelectPrevMatch",
        "editor.action.previousMatchFindAction",
    ),
    ("editor::ToggleComments", "editor.action.commentLine"),
    ("editor::Indent", "editor.action.indentLines"),
    ("editor::Outdent", "editor.action.outdentLines"),
    ("editor::Tab", "tab"),
    ("editor::Backtab", "outdent"),
    ("editor::MoveLineUp", "editor.action.moveLinesUpAction"),
    ("editor::MoveLineDown", "editor.action.moveLinesDownAction"),
    ("editor::DuplicateLineUp", "editor.action.copyLinesUpAction"),
    (
        "editor::DuplicateLineDown",
        "editor.action.copyLinesDownAction",
    ),
    ("editor::DeleteLine", "editor.action.deleteLines"),
    ("editor::NewlineBelow", "editor.action.insertLineAfter"),
    ("editor::NewlineAbove", "editor.action.insertLineBefore"),
    ("editor::JoinLines", "editor.action.joinLines"),
    (
        "editor::AddSelectionAbove",
        "editor.action.insertCursorAbove",
    ),
    (
        "editor::AddSelectionBelow",
        "editor.action.insertCursorBelow",
    ),
    (
        "editor::SelectNext",
        "editor.action.addSelectionToNextFindMatch",
    ),
    ("editor::SelectAllMatches", "editor.action.selectHighlights"),
    (
        "editor::SelectLargerSyntaxNode",
        "editor.action.smartSelect.expand",
    ),
    (
        "editor::SelectSmallerSyntaxNode",
        "editor.action.smartSelect.shrink",
    ),
    ("editor::SelectLine", "expandLineSelection"),
    ("editor::UndoSelection", "cursorUndo"),
    ("go_to_line::Toggle", "workbench.action.gotoLine"),
    ("outline::Toggle", "workbench.action.gotoSymbol"),
    ("project_symbols::Toggle", "workbench.action.showAllSymbols"),
    ("editor::GoToDefinition", "editor.action.revealDefinition"),
    ("editor::FindAllReferences", "editor.action.goToReferences"),
    (
        "editor::MoveToEnclosingBracket",
        "editor.action.jumpToBracket",
    ),
    ("editor::Rename", "editor.action.rename"),
    ("editor::Format", "editor.action.formatDocument"),
    ("editor::ShowCompletions", "editor.action.triggerSuggest"),
    ("editor::ToggleCodeActions", "editor.action.quickFix"),
    ("editor::Hover", "editor.action.showHover"),
    ("editor::Fold", "editor.fold"),
    ("editor::UnfoldLines", "editor.unfold"),
    ("editor::MoveUp", "cursorUp"),
    ("editor::MoveDown", "cursorDown"),
    ("editor::MoveLeft", "cursorLeft"),
    ("editor::MoveRight", "cursorRight"),
    ("editor::MoveToBeginningOfLine", "cursorHome"),
    ("editor::MoveToEndOfLine", "cursorEnd"),
    ("editor::MoveToBeginning", "cursorTop"),
    ("editor::MoveToEnd", "cursorBottom"),
    ("editor::MoveToPreviousWordStart", "cursorWordLeft"),
    ("editor::MoveToNextWordEnd", "cursorWordEndRight"),
    ("editor::Backspace", "deleteLeft"),
    ("editor::Delete", "deleteRight"),
    ("editor::DeleteToPreviousWordStart", "deleteWordLeft"),
    ("editor::DeleteToNextWordEnd", "deleteWordRight"),
    ("editor::DeleteToBeginningOfLine", "deleteAllLeft"),
    ("editor::DeleteToEndOfLine", "deleteAllRight"),
    (
        "workspace::ToggleLeftDock",
        "workbench.action.toggleSidebarVisibility",
    ),
    (
        "workspace::ToggleBottomDock",
        "workbench.action.togglePanel",
    ),
    (
        "workspace::ToggleRightDock",
        "workbench.action.toggleAuxiliaryBar",
    ),
    ("project_panel::ToggleFocus", "workbench.view.explorer"),
    ("git_panel::ToggleFocus", "workbench.view.scm"),
    ("diagnostics::Deploy", "workbench.actions.view.problems"),
    (
        "terminal_panel::ToggleFocus",
        "workbench.action.terminal.toggleTerminal",
    ),
    ("workspace::NewTerminal", "workbench.action.terminal.new"),
    (
        "workspace::NewCenterTerminal",
        "workbench.action.terminal.new",
    ),
    ("zed::IncreaseBufferFontSize", "workbench.action.zoomIn"),
    ("zed::DecreaseBufferFontSize", "workbench.action.zoomOut"),
    ("zed::ResetBufferFontSize", "workbench.action.zoomReset"),
    ("zed::ToggleFullScreen", "workbench.action.toggleFullScreen"),
    ("zed::OpenSettings", "workbench.action.openSettings"),
    ("zed::OpenKeymap", "workbench.action.openGlobalKeybindings"),
    ("theme_selector::Toggle", "workbench.action.selectTheme"),
];

/// Zed language names → Glint (VS Code) language ids.
const LANGUAGES: &[(&str, &str)] = &[
    ("Rust", "rust"),
    ("TypeScript", "typescript"),
    ("TSX", "typescriptreact"),
    ("JavaScript", "javascript"),
    ("Python", "python"),
    ("Go", "go"),
    ("C", "c"),
    ("C++", "cpp"),
    ("JSON", "json"),
    ("JSONC", "jsonc"),
    ("TOML", "toml"),
    ("YAML", "yaml"),
    ("Markdown", "markdown"),
    ("HTML", "html"),
    ("CSS", "css"),
    ("Shell Script", "shellscript"),
    ("Lua", "lua"),
];

/// Translates a Zed context to a `when` clause. `Some(None)` = no condition.
fn map_context(context: Option<&str>) -> Option<Option<&'static str>> {
    let context = context.map(str::trim).unwrap_or("");
    match context {
        "" | "Workspace" | "Pane" => Some(None),
        "Editor" | "Editor && mode == full" | "Editor && mode == auto_height" => {
            Some(Some("editorTextFocus"))
        }
        "Terminal" => Some(Some("terminalFocus")),
        "ProjectPanel" | "ProjectPanel && not_editing" => Some(Some("filesExplorerFocus")),
        _ => None,
    }
}

/// What becomes of a key's binding when the key is turned off in one part of the window.
enum TurnedOff {
    /// It works in another part: nothing.
    Stays,
    /// It worked only there.
    Goes,
    /// It works in the others, under this condition.
    Elsewhere(String),
}

/// Turns the key of a binding with the condition `when` off in the part of the window that
/// `focus` names.
fn turn_off(when: Option<&WhenExpr>, focus: &str) -> TurnedOff {
    match when {
        None => TurnedOff::Elsewhere(format!("!{focus}")),
        Some(when) if !works_in(focus, when) => TurnedOff::Stays,
        Some(when) if only_in(focus, when) => TurnedOff::Goes,
        Some(when) => TurnedOff::Elsewhere(format!("({when}) && !{focus}")),
    }
}

/// Whether `key` of a condition is a name for the part `focus` itself: in Glint the editor has
/// the three of VS Code's.
fn names(focus: &str, key: &str) -> bool {
    key == focus || focus == "editorTextFocus" && ["editorFocus", "textInputFocus"].contains(&key)
}

/// Whether the condition `when` can hold in the part `focus`: it asks for no other part.
fn works_in(focus: &str, when: &WhenExpr) -> bool {
    match when {
        WhenExpr::Key(key) if key.ends_with("Focus") || key.ends_with("Focused") => {
            names(focus, key) || focus == "filesExplorerFocus" && key == "listFocus"
        }
        WhenExpr::And(all) => all.iter().all(|when| works_in(focus, when)),
        WhenExpr::Or(any) => any.iter().any(|when| works_in(focus, when)),
        _ => true,
    }
}

/// Whether the condition `when` holds in the part `focus` alone.
fn only_in(focus: &str, when: &WhenExpr) -> bool {
    match when {
        WhenExpr::Key(key) => names(focus, key),
        WhenExpr::And(all) => all.iter().any(|when| only_in(focus, when)),
        WhenExpr::Or(any) => any.iter().all(|when| only_in(focus, when)),
        _ => false,
    }
}

pub(super) fn plan(
    builder: &mut PlanBuilder<'_>,
    editor: &DetectedEditor,
    options: &ImportOptions,
) {
    let mut problems = Vec::new();
    let settings = editor
        .settings
        .as_ref()
        .and_then(|p| super::read_jsonc(p, &mut problems));
    let mut preset = KeymapPreset::Zed;
    if let Some(Value::Object(map)) = &settings {
        if let Some(base) = map.get("base_keymap").and_then(Value::as_str) {
            preset = match base {
                "JetBrains" => KeymapPreset::Jetbrains,
                "SublimeText" => KeymapPreset::Sublime,
                _ => KeymapPreset::Zed,
            };
        }
        plan_settings(builder, map, options);
    }
    if options.keybindings {
        builder.preset(preset, "Zed base keymap");
        if let Some(path) = &editor.keybindings
            && let Some(value) = super::read_jsonc(path, &mut problems)
        {
            plan_keymap(builder, &value, preset);
        }
    }
    for p in problems {
        builder.problem(p);
    }
}

/// Plans Zed `settings.json`.
pub(super) fn plan_settings(
    builder: &mut PlanBuilder<'_>,
    map: &Map<String, Value>,
    options: &ImportOptions,
) {
    for (key, value) in map {
        match key.as_str() {
            "languages" if options.language_settings => {
                let Some(languages) = value.as_object() else {
                    continue;
                };
                for (name, block) in languages {
                    let source = format!("languages.{name}");
                    let Some(id) = LANGUAGES.iter().find(|(z, _)| z == name).map(|(_, id)| *id)
                    else {
                        builder.unmapped(
                            ItemKind::Setting,
                            source,
                            block.clone(),
                            format!("language `{name}` is not supported by Glint yet"),
                        );
                        continue;
                    };
                    let Some(block) = block.as_object() else {
                        continue;
                    };
                    for (inner, inner_value) in block {
                        map_editor_setting(
                            builder,
                            &format!("{source}.{inner}"),
                            Some(id),
                            inner,
                            inner_value,
                        );
                    }
                }
            }
            "languages" | "base_keymap" => {}
            _ if options.settings => map_editor_setting(builder, key, None, key, value),
            _ => {}
        }
    }
}

/// Maps one Zed setting (global or inside `languages.X`).
fn map_editor_setting(
    builder: &mut PlanBuilder<'_>,
    source: &str,
    language: Option<&str>,
    key: &str,
    value: &Value,
) {
    let mut set = |glint: &str, v: Value| builder.setting(source, language, glint, v, None);
    match (key, value) {
        ("buffer_font_family", Value::String(_)) => set("editor.fontFamily", value.clone()),
        // `.SystemUIFont` is GPUI's name for what `system-ui` asks for.
        ("ui_font_family", Value::String(family)) if language.is_none() => {
            let family = match family.as_str() {
                ".SystemUIFont" => "system-ui",
                family => family,
            };
            set("glint.ui.fontFamily", family.into());
        }
        ("buffer_font_size", Value::Number(_)) => set("editor.fontSize", value.clone()),
        ("buffer_line_height", v) => {
            let multiplier = match v {
                Value::String(s) if s == "comfortable" => Some(1.618),
                Value::String(s) if s == "standard" => Some(1.3),
                Value::Object(o) => o.get("custom").and_then(Value::as_f64),
                _ => None,
            };
            match multiplier {
                Some(m) => set("editor.lineHeight", json!(m)),
                None => builder.unmapped(
                    ItemKind::Setting,
                    source,
                    value.clone(),
                    "unknown line height",
                ),
            }
        }
        ("buffer_font_features", Value::Object(features)) => match features.get("calt") {
            Some(Value::Bool(calt)) => set("editor.fontLigatures", json!(calt)),
            _ => builder.unmapped(
                ItemKind::Setting,
                source,
                value.clone(),
                "only `calt` maps to editor.fontLigatures",
            ),
        },
        ("theme", Value::String(name)) => {
            let (theme, note) = approximate_theme(name);
            builder.setting(
                source,
                language,
                "workbench.colorTheme",
                json!(theme),
                Some(note),
            );
        }
        ("theme", Value::Object(theme)) => {
            let mode = theme
                .get("mode")
                .and_then(Value::as_str)
                .unwrap_or("system");
            let dark = theme.get("dark").and_then(Value::as_str);
            let light = theme.get("light").and_then(Value::as_str);
            let chosen = if mode == "light" { light } else { dark };
            if let Some(name) = chosen {
                let (theme, note) = approximate_theme(name);
                builder.setting(
                    source,
                    language,
                    "workbench.colorTheme",
                    json!(theme),
                    Some(note),
                );
            }
            if mode == "system" {
                builder.setting(
                    source,
                    language,
                    "window.autoDetectColorScheme",
                    json!(true),
                    None,
                );
            }
        }
        ("tab_size", Value::Number(_)) => set("editor.tabSize", value.clone()),
        ("hard_tabs", Value::Bool(b)) => set("editor.insertSpaces", json!(!b)),
        ("soft_wrap", Value::String(mode)) => {
            let wrap = match mode.as_str() {
                "none" => "off",
                "editor_width" | "prefer_line" => "on",
                "preferred_line_length" => "wordWrapColumn",
                "bounded" => "bounded",
                _ => "",
            };
            if wrap.is_empty() {
                builder.unmapped(
                    ItemKind::Setting,
                    source,
                    value.clone(),
                    "unknown soft wrap mode",
                );
            } else {
                set("editor.wordWrap", json!(wrap));
            }
        }
        ("preferred_line_length", Value::Number(_)) => set("editor.wordWrapColumn", value.clone()),
        ("wrap_guides", Value::Array(_)) => set("editor.rulers", value.clone()),
        ("format_on_save", v) => {
            let on = match v {
                Value::Bool(b) => *b,
                Value::String(s) => s != "off",
                _ => true,
            };
            set("editor.formatOnSave", json!(on));
        }
        ("autosave", v) => {
            let (mode, delay) = match v {
                Value::String(s) if s == "off" => ("off", None),
                Value::String(s) if s == "on_focus_change" => ("onFocusChange", None),
                Value::String(s) if s == "on_window_change" => ("onWindowChange", None),
                Value::Object(o) => (
                    "afterDelay",
                    o.get("after_delay")
                        .and_then(|d| d.get("milliseconds"))
                        .and_then(Value::as_u64),
                ),
                _ => ("", None),
            };
            if mode.is_empty() {
                builder.unmapped(
                    ItemKind::Setting,
                    source,
                    value.clone(),
                    "unknown autosave mode",
                );
            } else {
                set("files.autoSave", json!(mode));
                if let Some(ms) = delay {
                    set("files.autoSaveDelay", json!(ms));
                }
            }
        }
        ("cursor_blink", Value::Bool(b)) => {
            set(
                "editor.cursorBlinking",
                json!(if *b { "smooth" } else { "solid" }),
            );
        }
        ("cursor_shape", Value::String(shape)) => {
            let style = match shape.as_str() {
                "bar" => "line",
                "block" => "block",
                "underline" => "underline",
                "hollow" => "block-outline",
                _ => "",
            };
            if style.is_empty() {
                builder.unmapped(
                    ItemKind::Setting,
                    source,
                    value.clone(),
                    "unknown cursor shape",
                );
            } else {
                set("editor.cursorStyle", json!(style));
            }
        }
        ("relative_line_numbers", Value::Bool(b)) => {
            set(
                "editor.lineNumbers",
                json!(if *b { "relative" } else { "on" }),
            );
        }
        ("show_whitespaces", Value::String(_)) => set("editor.renderWhitespace", value.clone()),
        ("remove_trailing_whitespace_on_save", Value::Bool(_)) => {
            set("files.trimTrailingWhitespace", value.clone());
        }
        ("ensure_final_newline_on_save", Value::Bool(_)) => {
            set("files.insertFinalNewline", value.clone());
        }
        ("use_autoclose", Value::Bool(b)) => {
            set(
                "editor.autoClosingBrackets",
                json!(if *b { "languageDefined" } else { "never" }),
            );
        }
        ("file_scan_exclusions", Value::Array(globs)) => {
            let map: Map<String, Value> = globs
                .iter()
                .filter_map(Value::as_str)
                .map(|g| (g.to_string(), Value::Bool(true)))
                .collect();
            set("files.exclude", Value::Object(map));
        }
        ("inlay_hints", Value::Object(o)) => match o.get("enabled") {
            Some(Value::Bool(b)) => set(
                "editor.inlayHints.enabled",
                json!(if *b { "on" } else { "off" }),
            ),
            _ => builder.unmapped(
                ItemKind::Setting,
                source,
                value.clone(),
                "only `enabled` is imported",
            ),
        },
        ("scroll_beyond_last_line", Value::String(s)) => {
            set("editor.scrollBeyondLastLine", json!(s != "off"));
        }
        ("terminal", Value::Object(terminal)) => map_terminal(builder, source, terminal),
        ("vim_mode", _) | ("helix_mode", _) => {
            builder.unmapped(
                ItemKind::Setting,
                source,
                value.clone(),
                "modal editing is not available yet",
            );
        }
        ("assistant" | "agent" | "language_models" | "edit_predictions" | "features", _) => {
            builder.unmapped(
                ItemKind::Setting,
                source,
                value.clone(),
                "AI features of Zed are not imported",
            );
        }
        ("lsp", _) => builder.unmapped(
            ItemKind::Setting,
            source,
            value.clone(),
            "language server configuration is not imported yet",
        ),
        ("telemetry", _) => {}
        _ => builder.unmapped(
            ItemKind::Setting,
            source,
            value.clone(),
            "no Glint equivalent",
        ),
    }
}

fn map_terminal(builder: &mut PlanBuilder<'_>, source: &str, terminal: &Map<String, Value>) {
    // Zed has one `env` for the machine it runs on; Glint, like VS Code, one per
    // system.
    let env_key = match builder.platform {
        glint_platform::Platform::Mac => "terminal.integrated.env.osx",
        glint_platform::Platform::Linux => "terminal.integrated.env.linux",
        glint_platform::Platform::Windows => "terminal.integrated.env.windows",
    };
    for (key, value) in terminal {
        let source = format!("{source}.{key}");
        let mut set = |glint: &str, v: Value| builder.setting(source.clone(), None, glint, v, None);
        match (key.as_str(), value) {
            ("font_family", Value::String(_)) => {
                set("terminal.integrated.fontFamily", value.clone())
            }
            ("font_size", Value::Number(_)) => set("terminal.integrated.fontSize", value.clone()),
            ("line_height", Value::Object(o)) => {
                if let Some(m) = o.get("custom").and_then(Value::as_f64) {
                    set("terminal.integrated.lineHeight", json!(m));
                }
            }
            ("line_height", Value::String(s)) if s == "standard" => {
                set("terminal.integrated.lineHeight", json!(1.3));
            }
            ("line_height", Value::String(s)) if s == "comfortable" => {
                set("terminal.integrated.lineHeight", json!(1.618));
            }
            ("copy_on_select", Value::Bool(_)) => {
                set("terminal.integrated.copyOnSelection", value.clone());
            }
            ("blinking", Value::String(s)) => {
                set("terminal.integrated.cursorBlinking", json!(s == "on"));
            }
            ("shell", Value::Object(o)) => {
                let program = o
                    .get("program")
                    .or_else(|| o.get("with_arguments").and_then(|w| w.get("program")))
                    .and_then(Value::as_str);
                match program {
                    Some(p) => set("glint.terminal.shell", json!(p)),
                    None => {
                        builder.unmapped(ItemKind::Setting, source, value.clone(), "unknown shell")
                    }
                }
            }
            ("shell", Value::String(s)) if s == "system" => {
                set("glint.terminal.shell", Value::Null)
            }
            ("env", Value::Object(_)) => set(env_key, value.clone()),
            _ => builder.unmapped(
                ItemKind::Setting,
                source,
                value.clone(),
                "no Glint equivalent",
            ),
        }
    }
}

/// Plans Zed `keymap.json`.
pub(super) fn plan_keymap(builder: &mut PlanBuilder<'_>, root: &Value, preset: KeymapPreset) {
    let Some(sections) = root.as_array() else {
        builder.problem("Zed keymap.json does not contain an array".into());
        return;
    };
    let preset_bindings = preset.bindings(builder.platform);
    for section in sections {
        let context = section.get("context").and_then(Value::as_str);
        let Some(bindings) = section.get("bindings").and_then(Value::as_object) else {
            continue;
        };
        let when = map_context(context);
        for (key, action) in bindings {
            let source = match context {
                Some(c) => format!("{key} ({c}): {action}"),
                None => format!("{key}: {action}"),
            };
            let Some(when) = when else {
                builder.unmapped(
                    ItemKind::Keybinding,
                    source,
                    action.clone(),
                    format!(
                        "context `{}` has no Glint equivalent",
                        context.unwrap_or("")
                    ),
                );
                continue;
            };
            // Zed's `secondary` is ⌘ on macOS and Ctrl elsewhere.
            let spelled = if builder.platform.is_mac() {
                key.to_string()
            } else {
                key.replace("secondary-", "ctrl-")
            };
            let keys = match KeySequence::parse_with(&spelled, KeySyntax::Zed) {
                Ok(keys) => keys,
                Err(e) => {
                    builder.unmapped(
                        ItemKind::Keybinding,
                        source,
                        action.clone(),
                        format!("unsupported key: {e}"),
                    );
                    continue;
                }
            };
            let (name, has_args) = match action {
                Value::String(name) => (Some(name.as_str()), false),
                Value::Array(items) => (items.first().and_then(Value::as_str), items.len() > 1),
                Value::Null => {
                    // `null` turns the keys off there: what the preset binds to them goes,
                    // and comes back for the other parts of the window it works in.
                    for binding in preset_bindings.iter().filter(|b| b.keys == keys) {
                        let elsewhere = match when.map(|f| turn_off(binding.when.as_ref(), f)) {
                            Some(TurnedOff::Stays) => continue,
                            Some(TurnedOff::Elsewhere(when)) => Some(when),
                            Some(TurnedOff::Goes) | None => None,
                        };
                        let entry = binding.to_entry();
                        let note = Some("unbound in Zed".to_string());
                        let removal = KeymapEntry {
                            key: entry.key.clone(),
                            command: format!("-{}", entry.command),
                            when: None,
                            args: None,
                        };
                        builder.keybinding(source.clone(), removal, note.clone());
                        if elsewhere.is_some() {
                            let rest = KeymapEntry {
                                when: elsewhere,
                                ..entry
                            };
                            builder.keybinding(source.clone(), rest, note);
                        }
                    }
                    continue;
                }
                _ => (None, false),
            };
            let Some(name) = name else {
                builder.unmapped(
                    ItemKind::Keybinding,
                    source,
                    action.clone(),
                    "unrecognized action",
                );
                continue;
            };
            let Some(command) = ACTIONS.iter().find(|(z, _)| *z == name).map(|(_, g)| *g) else {
                builder.unmapped(
                    ItemKind::Keybinding,
                    source,
                    action.clone(),
                    format!("action `{name}` has no Glint equivalent"),
                );
                continue;
            };
            let note = has_args.then(|| "action arguments are not imported".to_string());
            builder.keybinding(
                source,
                KeymapEntry {
                    key: keys.to_vscode(),
                    command: command.to_string(),
                    when: when.map(str::to_string),
                    args: None,
                },
                note,
            );
        }
    }
}
