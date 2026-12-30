//! JetBrains IDEs: the base keymap preset plus custom keymaps (`keymaps/*.xml`).
//!
//! Keymap files look like:
//!
//! ```xml
//! <keymap version="1" name="Mine" parent="Mac OS X 10.5+">
//!   <action id="EditorDuplicate">
//!     <keyboard-shortcut first-keystroke="meta D" />
//!   </action>
//!   <action id="GotoLine" />          <!-- no shortcut: unbound -->
//! </keymap>
//! ```
//!
//! IDE settings (fonts, code style) live in many XML files with product-specific
//! schemas and are not imported.

use std::path::Path;

use glint_platform::Platform;

use serde_json::{Value, json};

use super::{DetectedEditor, ImportOptions, ItemKind, PlanBuilder, default_when};
use crate::keymap::{KeySequence, KeymapEntry, KeymapPreset, Keystroke, Modifiers, normalize_key};

/// JetBrains action ids → Glint command ids.
const ACTIONS: &[(&str, &str)] = &[
    ("GotoFile", "workbench.action.quickOpen"),
    ("SearchEverywhere", "workbench.action.quickOpen"),
    ("GotoAction", "workbench.action.showCommands"),
    ("RecentFiles", "workbench.action.openRecent"),
    ("SaveAll", "workbench.action.files.saveAll"),
    ("NewFile", "workbench.action.files.newUntitledFile"),
    ("OpenFile", "workbench.action.files.openFileFolder"),
    ("CloseContent", "workbench.action.closeActiveEditor"),
    ("CloseAllEditors", "workbench.action.closeAllEditors"),
    ("ReopenClosedTab", "workbench.action.reopenClosedEditor"),
    ("NextTab", "workbench.action.nextEditor"),
    ("PreviousTab", "workbench.action.previousEditor"),
    ("SplitVertically", "workbench.action.splitEditor"),
    ("$Undo", "undo"),
    ("$Redo", "redo"),
    ("$Cut", "editor.action.clipboardCutAction"),
    ("$Copy", "editor.action.clipboardCopyAction"),
    ("$Paste", "editor.action.clipboardPasteAction"),
    ("$SelectAll", "editor.action.selectAll"),
    ("Find", "actions.find"),
    ("Replace", "editor.action.startFindReplaceAction"),
    ("FindNext", "editor.action.nextMatchFindAction"),
    ("FindPrevious", "editor.action.previousMatchFindAction"),
    ("FindInPath", "workbench.action.findInFiles"),
    ("ReplaceInPath", "workbench.action.replaceInFiles"),
    ("CommentByLineComment", "editor.action.commentLine"),
    ("CommentByBlockComment", "editor.action.blockComment"),
    ("EditorIndentSelection", "editor.action.indentLines"),
    ("EditorUnindentSelection", "editor.action.outdentLines"),
    ("MoveLineUp", "editor.action.moveLinesUpAction"),
    ("MoveLineDown", "editor.action.moveLinesDownAction"),
    ("MoveStatementUp", "editor.action.moveLinesUpAction"),
    ("MoveStatementDown", "editor.action.moveLinesDownAction"),
    ("EditorDuplicate", "editor.action.copyLinesDownAction"),
    ("EditorDeleteLine", "editor.action.deleteLines"),
    ("EditorStartNewLine", "editor.action.insertLineAfter"),
    ("EditorStartNewLineBefore", "editor.action.insertLineBefore"),
    ("EditorJoinLines", "editor.action.joinLines"),
    ("EditorCloneCaretAbove", "editor.action.insertCursorAbove"),
    ("EditorCloneCaretBelow", "editor.action.insertCursorBelow"),
    (
        "SelectNextOccurrence",
        "editor.action.addSelectionToNextFindMatch",
    ),
    ("SelectAllOccurrences", "editor.action.selectHighlights"),
    ("EditorSelectWord", "editor.action.smartSelect.expand"),
    ("EditorUnSelectWord", "editor.action.smartSelect.shrink"),
    ("GotoLine", "workbench.action.gotoLine"),
    ("FileStructurePopup", "workbench.action.gotoSymbol"),
    ("GotoSymbol", "workbench.action.showAllSymbols"),
    ("GotoDeclaration", "editor.action.revealDefinition"),
    ("FindUsages", "editor.action.goToReferences"),
    ("EditorMatchBrace", "editor.action.jumpToBracket"),
    ("Back", "workbench.action.navigateBack"),
    ("Forward", "workbench.action.navigateForward"),
    ("RenameElement", "editor.action.rename"),
    ("ReformatCode", "editor.action.formatDocument"),
    ("CodeCompletion", "editor.action.triggerSuggest"),
    ("ShowIntentionActions", "editor.action.quickFix"),
    ("QuickJavaDoc", "editor.action.showHover"),
    ("CollapseRegion", "editor.fold"),
    ("ExpandRegion", "editor.unfold"),
    ("HideAllWindows", "workbench.action.toggleSidebarVisibility"),
    ("ActivateProjectToolWindow", "workbench.view.explorer"),
    ("ActivateCommitToolWindow", "workbench.view.scm"),
    (
        "ActivateProblemsViewToolWindow",
        "workbench.actions.view.problems",
    ),
    (
        "ActivateTerminalToolWindow",
        "workbench.action.terminal.toggleTerminal",
    ),
    ("Terminal.OpenInTerminal", "workbench.action.terminal.new"),
    ("EditorIncreaseFontSize", "workbench.action.zoomIn"),
    ("EditorDecreaseFontSize", "workbench.action.zoomOut"),
    ("EditorResetFontSize", "workbench.action.zoomReset"),
    ("ToggleFullScreen", "workbench.action.toggleFullScreen"),
    ("ShowSettings", "workbench.action.openSettings"),
    ("ChangeLaf", "workbench.action.selectTheme"),
    ("QuickChangeScheme", "workbench.action.selectTheme"),
];

pub(super) fn plan(
    builder: &mut PlanBuilder<'_>,
    editor: &DetectedEditor,
    options: &ImportOptions,
) {
    if options.settings {
        builder.unmapped(
            ItemKind::Setting,
            format!("{} settings", editor.name),
            Value::Null,
            "JetBrains IDE settings are not imported; only the keymap is",
        );
    }
    if !options.keybindings {
        return;
    }
    let mut keymaps: Vec<(String, XmlKeymap)> = Vec::new();
    for path in &editor.keymaps {
        let mut problems = Vec::new();
        if let Some(text) = super::read_text(path, &mut problems) {
            match parse_keymap_xml(&text) {
                Ok(keymap) => keymaps.push((file_name(path), keymap)),
                Err(e) => builder.problem(format!("{}: {e}", path.display())),
            }
        }
        for p in problems {
            builder.problem(p);
        }
    }

    // The IDE remembers which keymap is active; only that one (and the custom keymaps
    // it derives from) is imported. Without that file, the first custom keymap is used.
    let active = active_keymap_name(&editor.config_dir, builder.platform);
    let chain = keymap_chain(&keymaps, active.as_deref());
    let base = match chain.last() {
        Some(&root) => keymaps[root].1.parent.clone(),
        None => active.clone().unwrap_or_default(),
    };
    for (i, (file, keymap)) in keymaps.iter().enumerate() {
        if !chain.contains(&i) {
            builder.unmapped(
                ItemKind::Keybinding,
                file.clone(),
                json!(keymap.name),
                format!(
                    "keymap \"{}\" is not the active keymap ({})",
                    keymap.name,
                    active.as_deref().unwrap_or("unknown")
                ),
            );
        }
    }
    let preset = preset_for_base(&base);
    builder.preset(preset, format!("{} keymap", editor.name));

    // A custom keymap lists only the actions it changes, and each listed action's
    // shortcuts replace the parent's. The most derived keymap wins.
    let mut effective: Vec<(&str, &XmlAction)> = Vec::new();
    for &i in chain.iter().rev() {
        let (file, keymap) = &keymaps[i];
        for action in &keymap.actions {
            match effective.iter_mut().find(|(_, a)| a.id == action.id) {
                Some(slot) => *slot = (file.as_str(), action),
                None => effective.push((file.as_str(), action)),
            }
        }
    }
    let preset_bindings = preset.bindings(builder.platform);
    for (file, action) in effective {
        plan_action(builder, file, action, &preset_bindings);
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The preset matching a JetBrains built-in keymap name (`"Mac OS X 10.5+"`,
/// `"VSCode OSX"`, `"Sublime Text (Mac OS X)"`, ...).
fn preset_for_base(name: &str) -> KeymapPreset {
    let name = name.to_lowercase();
    if name.contains("vscode") || name.contains("visual studio code") {
        KeymapPreset::Vscode
    } else if name.contains("sublime") {
        KeymapPreset::Sublime
    } else {
        KeymapPreset::Jetbrains
    }
}

/// Name of the active keymap from `options/<os>/keymap.xml` (`mac`, `linux` or
/// `windows`: the IDE keeps the choice per system) or `options/keymap.xml`:
/// `<component name="KeymapManager"><active_keymap name="Mine" /></component>`.
fn active_keymap_name(config_dir: &Path, platform: Platform) -> Option<String> {
    let options = config_dir.join("options");
    let os = platform.pick3("mac", "windows", "linux");
    [
        options.join(os).join("keymap.xml"),
        options.join("keymap.xml"),
    ]
    .iter()
    .filter_map(|path| std::fs::read_to_string(path).ok())
    .find_map(|text| {
        let start = text.find("<active_keymap")?;
        let rest = &text[start + "<active_keymap".len()..];
        let end = find_tag_end(rest)?;
        attr(&rest[..end], "name")
    })
}

/// Indices of the custom keymaps to import, most derived first: the active keymap and
/// its custom ancestors (`parent` attributes), cycle-safe.
fn keymap_chain(keymaps: &[(String, XmlKeymap)], active: Option<&str>) -> Vec<usize> {
    let start = match active {
        Some(name) => keymaps.iter().position(|(_, k)| k.name == name),
        None => (!keymaps.is_empty()).then_some(0),
    };
    let mut chain = Vec::new();
    let mut next = start;
    while let Some(i) = next {
        if chain.contains(&i) {
            break;
        }
        chain.push(i);
        let parent = &keymaps[i].1.parent;
        next = keymaps.iter().position(|(_, k)| &k.name == parent);
    }
    chain
}

/// Glint command of a JetBrains action, and whether no other mapped action shares it
/// (only then can the preset's bindings of the command be replaced safely).
fn command_of(action_id: &str) -> Option<(&'static str, bool)> {
    let command = ACTIONS
        .iter()
        .find(|(id, _)| *id == action_id)
        .map(|(_, c)| *c)?;
    let unique = ACTIONS.iter().filter(|(_, c)| *c == command).count() == 1;
    Some((command, unique))
}

fn plan_action(
    builder: &mut PlanBuilder<'_>,
    file: &str,
    action: &XmlAction,
    preset_bindings: &[crate::keymap::KeyBinding],
) {
    let source = format!("{file}: {}", action.id);
    let Some((command, unique)) = command_of(&action.id) else {
        if !action.shortcuts.is_empty() {
            builder.unmapped(
                ItemKind::Keybinding,
                source,
                json!(action.shortcuts),
                format!("action `{}` has no Glint equivalent", action.id),
            );
        }
        return;
    };
    let preset_binds = preset_bindings.iter().any(|b| b.command == command);
    let parsed: Vec<(&String, Option<KeySequence>)> = action
        .shortcuts
        .iter()
        .map(|s| (s, parse_shortcut(s)))
        .collect();
    let replaces = parsed.iter().any(|(_, keys)| keys.is_some());
    // Unbound (no shortcuts), or new shortcuts replacing the preset's.
    if preset_binds && (action.shortcuts.is_empty() || (replaces && unique)) {
        let note = if action.shortcuts.is_empty() {
            "unbound in the JetBrains keymap"
        } else {
            "the JetBrains keymap replaces this command's shortcuts"
        };
        builder.keybinding(
            source.clone(),
            KeymapEntry {
                key: String::new(),
                command: format!("-{command}"),
                when: None,
                args: None,
            },
            Some(note.into()),
        );
    }
    for (shortcut, keys) in parsed {
        match keys {
            Some(keys) => builder.keybinding(
                source.clone(),
                KeymapEntry {
                    key: keys.to_vscode(),
                    command: command.to_string(),
                    when: default_when(command),
                    args: None,
                },
                None,
            ),
            None => builder.unmapped(
                ItemKind::Keybinding,
                source.clone(),
                json!(shortcut),
                "unsupported keystroke",
            ),
        }
    }
}

/// Parses `"meta shift A"` (and `"meta K, meta S"` for two-stroke shortcuts).
fn parse_shortcut(shortcut: &str) -> Option<KeySequence> {
    let strokes: Option<Vec<Keystroke>> = shortcut.split(',').map(parse_keystroke).collect();
    KeySequence::from_keystrokes(strokes?)
}

fn parse_keystroke(stroke: &str) -> Option<Keystroke> {
    let mut modifiers = Modifiers::NONE;
    let mut key = None;
    for part in stroke.split_whitespace() {
        match part.to_ascii_lowercase().as_str() {
            "meta" => modifiers.cmd = true,
            "ctrl" | "control" => modifiers.ctrl = true,
            "alt" => modifiers.alt = true,
            "shift" => modifiers.shift = true,
            "pressed" | "released" | "typed" => {}
            _ => {
                if key.is_some() {
                    return None;
                }
                key = Some(map_key(part));
            }
        }
    }
    key.map(|k| Keystroke::new(modifiers, &k))
}

fn map_key(name: &str) -> String {
    match name.to_ascii_uppercase().as_str() {
        "ADD" => "numpad_add".into(),
        "SUBTRACT" => "numpad_subtract".into(),
        "MULTIPLY" => "numpad_multiply".into(),
        "DIVIDE" => "numpad_divide".into(),
        "DECIMAL" => "numpad_decimal".into(),
        upper if upper.starts_with("NUMPAD") => format!("numpad{}", &upper[6..]),
        _ => normalize_key(name),
    }
}

/// A parsed JetBrains keymap.
#[derive(Debug, Default, PartialEq)]
struct XmlKeymap {
    name: String,
    parent: String,
    actions: Vec<XmlAction>,
}

#[derive(Debug, Default, PartialEq)]
struct XmlAction {
    id: String,
    /// Shortcuts as `"first[, second]"` keystroke strings.
    shortcuts: Vec<String>,
}

/// Why a file is not read as a keymap. The caller names the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
enum KeymapError {
    /// The file ends inside a comment, a declaration or a tag.
    #[error("unterminated {0}")]
    Unterminated(&'static str),
    #[error("not a JetBrains keymap (no <keymap> element)")]
    NotAKeymap,
}

/// Minimal XML scanner for keymap files: tags and attributes only (no DTDs, no CDATA
/// content, which keymaps never use).
fn parse_keymap_xml(text: &str) -> Result<XmlKeymap, KeymapError> {
    let mut keymap = XmlKeymap::default();
    let mut current: Option<XmlAction> = None;
    let mut rest = text;
    let mut saw_keymap = false;
    while let Some(start) = rest.find('<') {
        rest = &rest[start + 1..];
        if let Some(after) = rest.strip_prefix("!--") {
            let end = after
                .find("-->")
                .ok_or(KeymapError::Unterminated("comment"))?;
            rest = &after[end + 3..];
            continue;
        }
        if rest.starts_with('?') || rest.starts_with('!') {
            let end = rest
                .find('>')
                .ok_or(KeymapError::Unterminated("declaration"))?;
            rest = &rest[end + 1..];
            continue;
        }
        let end = find_tag_end(rest).ok_or(KeymapError::Unterminated("tag"))?;
        let tag = &rest[..end];
        rest = &rest[end + 1..];
        if let Some(name) = tag.strip_prefix('/') {
            if name.trim() == "action"
                && let Some(action) = current.take()
            {
                keymap.actions.push(action);
            }
            continue;
        }
        let self_closing = tag.ends_with('/');
        let tag = tag.trim_end_matches('/');
        let (name, attrs) = split_tag(tag);
        match name {
            "keymap" => {
                saw_keymap = true;
                keymap.name = attr(attrs, "name").unwrap_or_default();
                keymap.parent = attr(attrs, "parent").unwrap_or_default();
            }
            "action" => {
                if let Some(open) = current.take() {
                    keymap.actions.push(open);
                }
                let action = XmlAction {
                    id: attr(attrs, "id").unwrap_or_default(),
                    shortcuts: Vec::new(),
                };
                if self_closing {
                    keymap.actions.push(action);
                } else {
                    current = Some(action);
                }
            }
            "keyboard-shortcut" => {
                if let Some(action) = current.as_mut()
                    && let Some(first) = attr(attrs, "first-keystroke")
                {
                    let shortcut = match attr(attrs, "second-keystroke") {
                        Some(second) => format!("{first}, {second}"),
                        None => first,
                    };
                    action.shortcuts.push(shortcut);
                }
            }
            _ => {}
        }
    }
    if let Some(open) = current {
        keymap.actions.push(open);
    }
    if saw_keymap {
        Ok(keymap)
    } else {
        Err(KeymapError::NotAKeymap)
    }
}

/// Index of the `>` closing a tag, skipping quoted attribute values.
fn find_tag_end(s: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

fn split_tag(tag: &str) -> (&str, &str) {
    let tag = tag.trim();
    match tag.find(char::is_whitespace) {
        Some(i) => (&tag[..i], &tag[i..]),
        None => (tag, ""),
    }
}

fn attr(attrs: &str, name: &str) -> Option<String> {
    let mut rest = attrs;
    loop {
        rest = rest.trim_start();
        let eq = rest.find('=')?;
        let key = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let quote = after.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let close = after[1..].find(quote)?;
        let value = &after[1..1 + close];
        if key == name {
            return Some(unescape(value));
        }
        rest = &after[close + 2..];
    }
}

fn unescape(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- custom keymap -->
<keymap version="1" name="Mine &amp; yours" parent="Mac OS X 10.5+">
  <action id="EditorDuplicate">
    <keyboard-shortcut first-keystroke="meta D" />
    <keyboard-shortcut first-keystroke="meta K" second-keystroke="meta D" />
  </action>
  <action id="GotoLine" />
  <action id="Unknown.Plugin.Action">
    <keyboard-shortcut first-keystroke="ctrl alt OPEN_BRACKET" />
    <mouse-shortcut keystroke="meta button1" />
  </action>
</keymap>"#;

    #[test]
    fn parses_keymap_xml() {
        let keymap = parse_keymap_xml(XML).expect("valid keymap");
        assert_eq!(keymap.name, "Mine & yours");
        assert_eq!(keymap.parent, "Mac OS X 10.5+");
        assert_eq!(keymap.actions.len(), 3);
        assert_eq!(
            keymap.actions[0].shortcuts,
            vec!["meta D".to_string(), "meta K, meta D".to_string()]
        );
        assert!(keymap.actions[1].shortcuts.is_empty());
        parse_keymap_xml("<other/>").unwrap_err();
        parse_keymap_xml("<keymap name=\"x").unwrap_err();
        assert_eq!(parse_keymap_xml("<other/>"), Err(KeymapError::NotAKeymap));
        assert_eq!(
            parse_keymap_xml("<keymap name=\"x"),
            Err(KeymapError::Unterminated("tag"))
        );
    }

    fn keymap(name: &str, parent: &str) -> (String, XmlKeymap) {
        (
            format!("{name}.xml"),
            XmlKeymap {
                name: name.into(),
                parent: parent.into(),
                actions: Vec::new(),
            },
        )
    }

    #[test]
    fn chains_follow_parents_and_survive_cycles() {
        let keymaps = vec![
            keymap("A", "B"),
            keymap("B", "Mac OS X 10.5+"),
            keymap("Other", "VSCode OSX"),
            keymap("X", "Y"),
            keymap("Y", "X"),
        ];
        assert_eq!(keymap_chain(&keymaps, Some("A")), vec![0, 1]);
        assert_eq!(keymap_chain(&keymaps, Some("Other")), vec![2]);
        assert_eq!(keymap_chain(&keymaps, Some("X")), vec![3, 4]);
        assert_eq!(
            keymap_chain(&keymaps, Some("Mac OS X 10.5+")),
            Vec::<usize>::new()
        );
        assert_eq!(keymap_chain(&keymaps, None), vec![0, 1]);
        assert_eq!(keymap_chain(&[], None), Vec::<usize>::new());
        assert_eq!(preset_for_base("VSCode OSX"), KeymapPreset::Vscode);
        assert_eq!(
            preset_for_base("Sublime Text (Mac OS X)"),
            KeymapPreset::Sublime
        );
        assert_eq!(preset_for_base("Emacs"), KeymapPreset::Jetbrains);
    }

    #[test]
    fn parses_shortcuts() {
        let k = parse_shortcut("meta shift A").expect("valid");
        assert_eq!(k.to_vscode(), "shift+cmd+a");
        let k = parse_shortcut("ctrl alt OPEN_BRACKET").expect("valid");
        assert_eq!(k.to_vscode(), "ctrl+alt+[");
        let k = parse_shortcut("meta K, meta S").expect("chord");
        assert_eq!(k.to_vscode(), "cmd+k cmd+s");
        assert_eq!(
            parse_shortcut("alt BACK_SPACE").map(|k| k.to_vscode()),
            Some("alt+backspace".into())
        );
        assert_eq!(
            parse_shortcut("meta NUMPAD0").map(|k| k.to_vscode()),
            Some("cmd+numpad0".into())
        );
        assert!(parse_shortcut("meta A B").is_none());
        assert!(parse_shortcut("meta").is_none());
    }
}
