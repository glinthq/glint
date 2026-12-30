//! Keymaps: `keymap.json` in VS Code format, `when` clauses and presets.
//!
//! `keymap.json` is an array of rules applied on top of the active preset:
//!
//! ```jsonc
//! [
//!   // add a binding
//!   { "key": "cmd+k cmd+c", "command": "editor.action.commentLine", "when": "editorTextFocus" },
//!   // remove the preset's binding of a command ("-" prefix); `key`/`when` narrow it
//!   { "key": "cmd+d", "command": "-editor.action.addSelectionToNextFindMatch" },
//! ]
//! ```
//!
//! As in VS Code, a later binding wins over an earlier one whose keys and condition hold
//! as well. GPUI decides that when a key is pressed: the app gives it the bindings
//! ([`Keymap::bindings`]) with their conditions as key contexts.

mod keystroke;
mod preset;
mod when;

use std::collections::BTreeSet;
use std::path::Path;

use glint_platform::Platform;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use keystroke::{KeyParseError, KeySequence, KeySyntax, Keystroke, Modifiers, normalize_key};
pub use preset::KeymapPreset;
pub use when::{CompareOp, RegexLiteral, WhenExpr, WhenParseError};

use crate::commands::CommandRegistry;
use crate::diagnostic::{Diagnostic, Severity, locate_all};
use crate::jsonc::{JsoncDocument, child_pointer};

/// Where a binding comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BindingSource {
    /// The VS Code default keymap.
    Default,
    /// A preset override.
    Preset(KeymapPreset),
    /// The user's `keymap.json`.
    User,
}

/// One effective keybinding.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyBinding {
    /// Keys to press.
    pub keys: KeySequence,
    /// Command id.
    pub command: String,
    /// Condition; `None` means always.
    pub when: Option<WhenExpr>,
    /// Arguments passed to the command.
    pub args: Option<Value>,
    /// Origin.
    pub source: BindingSource,
}

impl KeyBinding {
    /// The binding as a `keymap.json` entry.
    pub fn to_entry(&self) -> KeymapEntry {
        KeymapEntry {
            key: self.keys.to_vscode(),
            command: self.command.clone(),
            when: self.when.as_ref().map(ToString::to_string),
            args: self.args.clone(),
        }
    }
}

/// One raw `keymap.json` entry (VS Code `keybindings.json` format).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeymapEntry {
    /// Key in VS Code spelling (may be empty for a removal of every binding).
    #[serde(default)]
    pub key: String,
    /// Command id; a leading `-` makes this a removal rule.
    pub command: String,
    /// Optional `when` clause.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    /// Optional command arguments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Value>,
}

impl KeymapEntry {
    /// `true` for `-command` removal rules.
    pub fn is_removal(&self) -> bool {
        self.command.starts_with('-')
    }
}

/// A validated `keymap.json` rule.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum KeymapRule {
    /// Adds a binding.
    Add(KeyBinding),
    /// Removes earlier bindings of `command`, optionally only with these keys / `when`.
    Remove {
        /// Command whose bindings are removed.
        command: String,
        /// Only bindings with these keys (`None` = any key).
        keys: Option<KeySequence>,
        /// Only bindings with an equal `when` clause (`None` = any).
        when: Option<WhenExpr>,
    },
}

impl KeymapRule {
    fn removes(&self, binding: &KeyBinding) -> bool {
        match self {
            KeymapRule::Add(_) => false,
            KeymapRule::Remove {
                command,
                keys,
                when,
            } => {
                binding.command == *command
                    && keys.as_ref().is_none_or(|k| *k == binding.keys)
                    && when
                        .as_ref()
                        .is_none_or(|w| Some(w) == binding.when.as_ref())
            }
        }
    }
}

/// Parses `keymap.json` text into rules, with `extensions`, the commands of the installed
/// extensions, known beside Glint's own.
///
/// Returns `Err` only when the file as a whole is unusable (syntax error, root not an
/// array). Invalid entries are skipped and reported; unknown commands are kept with a
/// warning (they may come from a newer Glint or a future extension).
pub(crate) fn parse_keymap(
    text: &str,
    extensions: &BTreeSet<String>,
) -> Result<(Vec<KeymapRule>, Vec<Diagnostic>), Diagnostic> {
    let doc = JsoncDocument::parse(text)?;
    let items = match doc.value() {
        Value::Array(items) => items.as_slice(),
        Value::Null => &[],
        _ => {
            return Err(Diagnostic::error(
                "keymap.json must contain an array of keybindings",
                text,
                doc.value_range(""),
            ));
        }
    };
    let registry = CommandRegistry::global();
    let mut rules = Vec::with_capacity(items.len());
    let mut diagnostics = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let pointer = child_pointer("", &i.to_string());
        let label = format!("#{i}");
        let at = |field: &str| doc.value_range(&child_pointer(&pointer, field));
        let Value::Object(obj) = item else {
            diagnostics.push(
                Diagnostic::unlocated(
                    Severity::Error,
                    "A keybinding must be an object",
                    doc.value_range(&pointer),
                )
                .with_key(label),
            );
            continue;
        };
        let command = match obj.get("command") {
            Some(Value::String(c)) if !c.trim_start_matches('-').is_empty() => c.clone(),
            Some(_) => {
                diagnostics.push(
                    Diagnostic::unlocated(
                        Severity::Error,
                        "`command` must be a non-empty string",
                        at("command"),
                    )
                    .with_key(label),
                );
                continue;
            }
            None => {
                diagnostics.push(
                    Diagnostic::unlocated(
                        Severity::Error,
                        "Missing `command`",
                        doc.value_range(&pointer),
                    )
                    .with_key(label),
                );
                continue;
            }
        };
        let removal = command.strip_prefix('-').map(str::to_string);
        let keys = match obj.get("key") {
            Some(Value::String(k)) if k.trim().is_empty() && removal.is_some() => None,
            Some(Value::String(k)) => match KeySequence::parse(k) {
                Ok(keys) => Some(keys),
                Err(e) => {
                    diagnostics.push(
                        Diagnostic::unlocated(Severity::Error, e.to_string(), at("key"))
                            .with_key(label),
                    );
                    continue;
                }
            },
            None if removal.is_some() => None,
            _ => {
                diagnostics.push(
                    Diagnostic::unlocated(
                        Severity::Error,
                        "`key` must be a string like \"cmd+k\"",
                        if obj.contains_key("key") {
                            at("key")
                        } else {
                            doc.value_range(&pointer)
                        },
                    )
                    .with_key(label),
                );
                continue;
            }
        };
        let when = match obj.get("when") {
            None | Some(Value::Null) => None,
            Some(Value::String(w)) => match WhenExpr::parse(w) {
                Ok(expr) => Some(expr),
                Err(e) => {
                    // Point inside the string literal, accounting for escapes.
                    let range = at("when");
                    let literal = text.get(range.clone()).unwrap_or("");
                    let start = (range.start + raw_string_offset(literal, e.offset)).min(range.end);
                    diagnostics.push(
                        Diagnostic::unlocated(
                            Severity::Error,
                            format!("Invalid `when` clause: {}", e.message),
                            start..range.end,
                        )
                        .with_key(label),
                    );
                    continue;
                }
            },
            Some(_) => {
                diagnostics.push(
                    Diagnostic::unlocated(Severity::Error, "`when` must be a string", at("when"))
                        .with_key(label),
                );
                continue;
            }
        };
        let id = removal.as_deref().unwrap_or(&command);
        if !registry.contains(id) && !extensions.contains(id) {
            diagnostics.push(
                Diagnostic::unlocated(
                    Severity::Warning,
                    format!("Unknown command `{id}`"),
                    at("command"),
                )
                .with_key(label)
                .unknown(),
            );
        }
        match (removal, keys) {
            (Some(command), keys) => rules.push(KeymapRule::Remove {
                command,
                keys,
                when,
            }),
            (None, Some(keys)) => rules.push(KeymapRule::Add(KeyBinding {
                keys,
                command,
                when,
                args: obj.get("args").cloned(),
                source: BindingSource::User,
            })),
            (None, None) => {}
        }
    }
    locate_all(text, &mut diagnostics);
    Ok((rules, diagnostics))
}

/// Maps a byte offset in the decoded value of a JSON string `literal` (quotes included)
/// to the byte offset in the literal itself, so errors inside a `when` clause written
/// with escapes (`"a == \"x\""`, `"\u0021a"`) still point at the right column.
fn raw_string_offset(literal: &str, decoded_offset: usize) -> usize {
    let Some(body) = literal.strip_prefix('"') else {
        return decoded_offset;
    };
    let mut decoded = 0;
    let mut chars = body.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if decoded >= decoded_offset || c == '"' {
            return 1 + i;
        }
        if c != '\\' {
            decoded += c.len_utf8();
            continue;
        }
        match chars.next() {
            Some((_, 'u')) => {
                let hex: String = (0..4)
                    .filter_map(|_| chars.next().map(|(_, h)| h))
                    .collect();
                let unit = u32::from_str_radix(&hex, 16).unwrap_or(0xFFFD);
                // A surrogate pair is one 4-byte char; count it once, on its second half.
                decoded += if (0xD800..0xDC00).contains(&unit) {
                    0
                } else if (0xDC00..0xE000).contains(&unit) {
                    4
                } else {
                    char::from_u32(unit).map_or(3, char::len_utf8)
                };
            }
            Some(_) => decoded += 1,
            None => return 1 + i,
        }
    }
    literal.len()
}

/// Result of loading the user keymap.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeymapReport {
    /// Problems found in `keymap.json`.
    pub diagnostics: Vec<Diagnostic>,
    /// `true` when the file could not be parsed and the previous rules were kept.
    pub kept_last_good: bool,
}

/// The effective keymap: a preset as one platform has it, plus the user's
/// `keymap.json` rules.
///
/// ```
/// use glint_settings::Platform;
/// use glint_settings::keymap::{Keymap, KeymapPreset};
/// let mut keymap = Keymap::new(KeymapPreset::Vscode, Platform::Mac);
/// keymap.set_user_text(r#"[{ "key": "cmd+k cmd+c", "command": "editor.action.commentLine" }]"#);
/// let shown = keymap.primary_keys("editor.action.commentLine").unwrap();
/// assert_eq!(shown.to_vscode(), "cmd+k cmd+c");
/// ```
#[derive(Clone, Debug)]
pub struct Keymap {
    preset: KeymapPreset,
    platform: Platform,
    user_rules: Vec<KeymapRule>,
    /// The text of `keymap.json` last given, also one that did not parse.
    user_text: Option<String>,
    /// The commands of the installed extensions.
    extension_commands: BTreeSet<String>,
    bindings: Vec<KeyBinding>,
    diagnostics: Vec<Diagnostic>,
}

impl Default for Keymap {
    /// The default preset on the platform this build runs on.
    fn default() -> Self {
        Self::new(KeymapPreset::default(), Platform::native())
    }
}

impl Keymap {
    /// The preset alone, with the keys it has on `platform`.
    pub fn new(preset: KeymapPreset, platform: Platform) -> Self {
        let mut keymap = Keymap {
            preset,
            platform,
            user_rules: Vec::new(),
            user_text: None,
            extension_commands: BTreeSet::new(),
            bindings: Vec::new(),
            diagnostics: Vec::new(),
        };
        keymap.rebuild();
        keymap
    }

    /// The active preset.
    pub fn preset(&self) -> KeymapPreset {
        self.preset
    }

    /// Switches the preset, keeping the user rules.
    pub fn set_preset(&mut self, preset: KeymapPreset) {
        if self.preset != preset {
            self.preset = preset;
            self.rebuild();
        }
    }

    /// The platform whose default keys the preset uses.
    pub fn platform(&self) -> Platform {
        self.platform
    }

    /// Switches to the preset's keys on `platform`, keeping the user rules.
    pub fn set_platform(&mut self, platform: Platform) {
        if self.platform != platform {
            self.platform = platform;
            self.rebuild();
        }
    }

    /// Replaces the user rules with `keymap.json` text. A syntax error keeps the
    /// previous rules ("last good") and is reported with its position.
    pub fn set_user_text(&mut self, text: &str) -> KeymapReport {
        self.user_text = Some(text.to_string());
        match parse_keymap(text, &self.extension_commands) {
            Ok((rules, diagnostics)) => {
                self.user_rules = rules;
                self.diagnostics = diagnostics.clone();
                self.rebuild();
                KeymapReport {
                    diagnostics,
                    kept_last_good: false,
                }
            }
            Err(error) => {
                self.diagnostics = vec![error.clone()];
                KeymapReport {
                    diagnostics: vec![error],
                    kept_last_good: true,
                }
            }
        }
    }

    /// `keymap.json` at `path` is there but cannot be read, as `error` says: the previous
    /// rules are kept and the error is reported.
    pub fn keep_unreadable(&mut self, path: &Path, error: &str) -> KeymapReport {
        let diagnostic = Diagnostic::unreadable(path, error);
        self.diagnostics = vec![diagnostic.clone()];
        KeymapReport {
            diagnostics: vec![diagnostic],
            kept_last_good: true,
        }
    }

    /// Takes the commands of the installed extensions in place of those before: a binding of one is
    /// not a binding of an unknown command. Reads `keymap.json`'s text again with them; `None` for
    /// the same commands, or without that text.
    pub fn set_extension_commands(&mut self, commands: BTreeSet<String>) -> Option<KeymapReport> {
        if self.extension_commands == commands {
            return None;
        }
        self.extension_commands = commands;
        let text = self.user_text.clone()?;
        Some(self.set_user_text(&text))
    }

    /// Diagnostics of the last `set_user_text`.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Effective bindings in priority order (later wins).
    pub fn bindings(&self) -> &[KeyBinding] {
        &self.bindings
    }

    /// The key to show next to a command (palette, menus, tooltips).
    ///
    /// The user's latest `keymap.json` binding comes first; otherwise the preset's or the
    /// default's *primary* key, which is the first one listed (as in VS Code, where
    /// "Show All Commands" shows ⇧⌘P although F1 also opens it). A key that `keymap.json`
    /// gives to another command is not shown.
    pub fn primary_keys(&self, command: &str) -> Option<&KeySequence> {
        let of_command = || {
            let own = self.bindings.iter().enumerate();
            own.filter(|(at, b)| b.command == command && !self.is_taken(*at, b))
                .map(|(_, b)| b)
        };
        of_command()
            .rfind(|b| b.source == BindingSource::User)
            .or_else(|| of_command().find(|b| matches!(b.source, BindingSource::Preset(_))))
            .or_else(|| of_command().next())
            .map(|b| &b.keys)
    }

    /// Whether an entry of `keymap.json` after `binding`, which is at `at`, gives its key to
    /// another command wherever the binding holds.
    fn is_taken(&self, at: usize, binding: &KeyBinding) -> bool {
        self.bindings.iter().skip(at + 1).any(|later| {
            later.source == BindingSource::User
                && later.command != binding.command
                && later.keys == binding.keys
                && (later.when.is_none() || later.when == binding.when)
        })
    }

    fn rebuild(&mut self) {
        let mut bindings = self.preset.bindings(self.platform);
        for rule in &self.user_rules {
            match rule {
                KeymapRule::Add(binding) => bindings.push(binding.clone()),
                remove => bindings.retain(|b| !remove.removes(b)),
            }
        }
        self.bindings = bindings;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vscode() -> Keymap {
        Keymap::new(KeymapPreset::Vscode, Platform::Mac)
    }

    /// The bindings of `command` in the order of the keymap: the keys of each, its condition
    /// and its arguments.
    fn bound(keymap: &Keymap, command: &str) -> String {
        let of = keymap.bindings().iter().filter(|b| b.command == command);
        let shown = of.map(|b| {
            let when = b.when.iter().map(|when| format!(" when {when}"));
            let args = b.args.iter().map(|args| format!(" with {args}"));
            std::iter::once(b.keys.to_vscode()).chain(when).chain(args)
        });
        shown
            .map(|parts| parts.collect())
            .collect::<Vec<String>>()
            .join(", ")
    }

    /// As in VS Code: an entry adds a binding after those the preset has, and one of
    /// `-command` takes away those with its keys and its condition, or all of them.
    #[test]
    fn user_rules_add_remove_and_survive_a_preset() {
        let mut keymap = vscode();
        let report = keymap.set_user_text(
            r#"[
                { "key": "cmd+d", "command": "-editor.action.addSelectionToNextFindMatch" },
                { "key": "cmd+d", "command": "editor.action.joinLines", "when": "a || b" },
                { "key": "ctrl+t", "command": "workbench.action.terminal.new", "args": { "cwd": "~" } },
                // Every binding of a command.
                { "command": "-workbench.action.showCommands" },
                { "key": "", "command": "-workbench.action.toggleAuxiliaryBar" },
                // It has none on another key and none under another condition.
                { "key": "cmd+l", "command": "-undo" },
                { "key": "cmd+/", "command": "-editor.action.commentLine", "when": "terminalFocus" },
                // The same condition, written another way.
                { "key": "cmd+[", "command": "-editor.action.outdentLines",
                  "when": "(editorTextFocus) && ! editorReadonly" },
            ]"#,
        );
        assert_eq!(report, KeymapReport::default());
        // What each command has in VS Code's keymap, then in JetBrains'.
        for [command, in_vscode, in_jetbrains] in [
            [
                "editor.action.addSelectionToNextFindMatch",
                "",
                "ctrl+g when editorFocus",
            ],
            [
                "editor.action.joinLines",
                "ctrl+j when editorTextFocus && !editorReadonly, cmd+d when a || b",
                "ctrl+shift+j when editorTextFocus && !editorReadonly, cmd+d when a || b",
            ],
            [
                "workbench.action.terminal.new",
                r#"ctrl+shift+`, ctrl+t with {"cwd":"~"}"#,
                r#"ctrl+shift+`, ctrl+t with {"cwd":"~"}"#,
            ],
            ["workbench.action.showCommands", "", ""],
            ["workbench.action.toggleAuxiliaryBar", "", ""],
            ["undo", "cmd+z", "cmd+z"],
            [
                "editor.action.commentLine",
                "cmd+/ when editorTextFocus && !editorReadonly",
                "cmd+/ when editorTextFocus && !editorReadonly",
            ],
            ["editor.action.outdentLines", "", ""],
        ] {
            keymap.set_preset(KeymapPreset::Vscode);
            assert_eq!(bound(&keymap, command), in_vscode, "{command}");
            keymap.set_preset(KeymapPreset::Jetbrains);
            assert_eq!(bound(&keymap, command), in_jetbrains, "{command}");
        }
        assert_eq!(keymap.preset(), KeymapPreset::Jetbrains);
    }

    /// A binding of an installed extension's command is not of an unknown one.
    #[test]
    fn extension_commands_are_known() {
        let mut keymap = vscode();
        let text =
            r#"[{ "key": "cmd+k cmd+l", "command": "lua-tools.sort", "args": { "deep": true } }]"#;
        let report = keymap.set_user_text(text);
        assert!(report.diagnostics[0].unknown);
        let commands = BTreeSet::from(["lua-tools.sort".to_string()]);
        let report = keymap.set_extension_commands(commands.clone());
        assert_eq!(report, Some(KeymapReport::default()));
        assert_eq!(keymap.set_extension_commands(commands), None);
        assert_eq!(
            bound(&keymap, "lua-tools.sort"),
            r#"cmd+k cmd+l with {"deep":true}"#
        );
    }

    #[test]
    fn primary_keys_are_the_first_listed_unless_the_user_rebinds() {
        let mut keymap = vscode();
        let shown = |keymap: &Keymap, command: &str| {
            let keys = keymap.primary_keys(command);
            keys.map_or_else(|| "none".to_string(), KeySequence::to_vscode)
        };
        let commands = "workbench.action.showCommands";
        assert_eq!(bound(&keymap, commands), "shift+cmd+p, f1");
        assert_eq!(shown(&keymap, commands), "shift+cmd+p");
        assert_eq!(shown(&keymap, "glint.importSettings"), "none");
        keymap.set_user_text(
            r#"[{ "key": "ctrl+p", "command": "workbench.action.showCommands" },
                { "key": "ctrl+shift+p", "command": "workbench.action.showCommands" }]"#,
        );
        assert_eq!(shown(&keymap, commands), "ctrl+shift+p", "the latest");

        // A key that another command took is not this one's any more.
        keymap.set_user_text(r#"[{ "key": "shift+cmd+p", "command": "undo" }]"#);
        assert_eq!(shown(&keymap, commands), "f1");
        assert_eq!(shown(&keymap, "undo"), "shift+cmd+p");
        keymap.set_user_text(
            r#"[{ "key": "cmd+/", "command": "undo", "when": "terminalFocus" },
                { "key": "cmd+z", "command": "redo" },
                { "key": "ctrl+t", "command": "redo" },
                { "key": "ctrl+t", "command": "workbench.action.showCommands" }]"#,
        );
        let comment = "editor.action.commentLine";
        assert_eq!(shown(&keymap, comment), "cmd+/", "only in the terminal");
        assert_eq!(shown(&keymap, "undo"), "cmd+/");
        assert_eq!(shown(&keymap, "redo"), "cmd+z");
    }

    /// The place is what the editor underlines. The entries that are right hold, and a command
    /// Glint does not know is kept: a newer Glint may have it.
    #[test]
    fn a_wrong_entry_is_reported_at_its_place() {
        let mut keymap = vscode();
        let text = r#"[
  { "key": "cmd+", "command": "undo" },
  { "key": "cmd+u" },
  { "key": "cmd+u", "command": "-" },
  { "key": 5, "command": "undo" },
  { "key": "", "command": "undo" },
  42,
  { "key": "cmd+i", "command": "undo", "when": 5 },
  { "key": "cmd+i", "command": "undo", "when": "a && " },
  { "key": "cmd+i", "command": "undo", "when": "a == \"b\" x" },
  { "key": "cmd+i", "command": "undo", "when": "\u00e9 == 'é' x" },
  { "key": "cmd+i", "command": "undo", "when": "a == '\ud83d\ude00' x" },
  { "key": "cmd+y", "command": "my.unknown", "when": null },
  { "command": "-my.other" },
  { "key": "ctrl+t", "command": "undo" },
  { "command": "undo" }
]"#;
        let report = keymap.set_user_text(text);
        assert!(!report.kept_last_good);
        assert_eq!(keymap.diagnostics(), report.diagnostics);
        let said = report.diagnostics.iter().map(|d| {
            let place = format!(
                "{}:{} {}",
                d.position.line,
                d.position.column,
                &text[d.range.clone()]
            );
            format!("{place} // {:?}: {}", d.severity, d.message)
        });
        assert_eq!(
            said.collect::<Vec<_>>(),
            [
                r#"2:12 "cmd+" // Error: invalid key `cmd+`: missing key after modifiers"#,
                r#"3:3 { "key": "cmd+u" } // Error: Missing `command`"#,
                r#"4:32 "-" // Error: `command` must be a non-empty string"#,
                r#"5:12 5 // Error: `key` must be a string like "cmd+k""#,
                r#"6:12 "" // Error: invalid key ``: empty key"#,
                r#"7:3 42 // Error: A keybinding must be an object"#,
                r#"8:48 5 // Error: `when` must be a string"#,
                r#"9:54 " // Error: Invalid `when` clause: unexpected end of clause"#,
                r#"10:60 x" // Error: Invalid `when` clause: unexpected `x`"#,
                r#"11:63 x" // Error: Invalid `when` clause: unexpected `x`"#,
                r#"12:69 x" // Error: Invalid `when` clause: unexpected `x`"#,
                r#"13:32 "my.unknown" // Warning: Unknown command `my.unknown`"#,
                r#"14:16 "-my.other" // Warning: Unknown command `my.other`"#,
                r#"16:3 { "command": "undo" } // Error: `key` must be a string like "cmd+k""#,
            ]
        );
        assert_eq!(bound(&keymap, "my.unknown"), "cmd+y");
        assert_eq!(bound(&keymap, "undo"), "cmd+z, ctrl+t");
    }

    #[test]
    fn syntax_error_keeps_last_good() {
        let mut keymap = vscode();
        keymap.set_user_text(r#"[{ "key": "ctrl+t", "command": "undo" }]"#);
        for broken in ["[{ \"key\": \"ctrl+t\" \"command\": \"redo\" }]", "{}"] {
            let report = keymap.set_user_text(broken);
            assert!(report.kept_last_good, "{broken}");
            assert_eq!(report.diagnostics.len(), 1, "{broken}");
            assert_eq!(keymap.diagnostics(), report.diagnostics, "{broken}");
            assert_eq!(bound(&keymap, "undo"), "cmd+z, ctrl+t", "{broken}");
        }
        assert_eq!(keymap.set_user_text(""), KeymapReport::default());
        assert_eq!(bound(&keymap, "undo"), "cmd+z");
    }
}
