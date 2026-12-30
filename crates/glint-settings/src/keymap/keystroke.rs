//! Keystrokes and key sequences in VS Code (`cmd+shift+p`, `cmd+k cmd+s`), Zed/GPUI
//! (`cmd-shift-p`) and Sublime (`super+shift+p`) spellings.

use std::fmt;

/// Modifier keys held during a keystroke.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Modifiers {
    /// Control (⌃).
    pub ctrl: bool,
    /// Option / Alt (⌥).
    pub alt: bool,
    /// Shift (⇧).
    pub shift: bool,
    /// Command (⌘); `meta`, `super` and `win` map here.
    pub cmd: bool,
}

impl Modifiers {
    /// No modifiers.
    pub const NONE: Modifiers = Modifiers {
        ctrl: false,
        alt: false,
        shift: false,
        cmd: false,
    };

    /// `true` when no modifier is held.
    pub fn is_empty(&self) -> bool {
        *self == Self::NONE
    }
}

/// Why a keystroke string could not be parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyParseError {
    /// The offending input.
    pub input: String,
    /// What is wrong with it.
    pub reason: String,
}

impl fmt::Display for KeyParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid key `{}`: {}", self.input, self.reason)
    }
}

impl std::error::Error for KeyParseError {}

/// Spelling of keystrokes in a file format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeySyntax {
    /// VS Code / Glint `keymap.json`: `ctrl+shift+alt+cmd+k`.
    Vscode,
    /// Zed and GPUI: `ctrl-alt-shift-cmd-k`, `secondary-` = cmd on macOS.
    Zed,
    /// Sublime Text: `super+shift+p` (super = cmd).
    Sublime,
}

impl KeySyntax {
    fn separator(self) -> char {
        match self {
            KeySyntax::Vscode | KeySyntax::Sublime => '+',
            KeySyntax::Zed => '-',
        }
    }
}

/// One key press with modifiers. The key name is normalized to lowercase VS Code
/// spelling (`"k"`, `"enter"`, `"pagedown"`, `"f12"`, `"["`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Keystroke {
    /// Held modifiers.
    pub modifiers: Modifiers,
    /// Normalized key name.
    pub key: String,
}

impl Keystroke {
    /// Creates a keystroke, normalizing the key name.
    pub fn new(modifiers: Modifiers, key: &str) -> Self {
        Keystroke {
            modifiers,
            key: normalize_key(key),
        }
    }

    /// Parses a single keystroke in the given syntax.
    pub fn parse_with(input: &str, syntax: KeySyntax) -> Result<Self, KeyParseError> {
        let err = |reason: &str| KeyParseError {
            input: input.to_string(),
            reason: reason.to_string(),
        };
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(err("empty keystroke"));
        }
        let sep = syntax.separator();
        let mut parts: Vec<&str> = trimmed.split(sep).collect();
        // "cmd++" / "cmd--": the separator itself is the key.
        if parts.len() >= 2
            && parts[parts.len() - 1].is_empty()
            && parts[parts.len() - 2].is_empty()
        {
            parts.truncate(parts.len() - 2);
            parts.push(if sep == '+' { "+" } else { "-" });
        } else if trimmed.len() == 1 {
            parts = vec![trimmed];
        }
        let Some((key, modifier_parts)) = parts.split_last() else {
            return Err(err("empty keystroke"));
        };
        if key.is_empty() {
            return Err(err("missing key after modifiers"));
        }
        let mut modifiers = Modifiers::NONE;
        for part in modifier_parts {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => modifiers.ctrl = true,
                "shift" => modifiers.shift = true,
                "alt" | "option" | "opt" => modifiers.alt = true,
                "cmd" | "command" | "meta" | "super" | "win" | "secondary" => modifiers.cmd = true,
                "" => return Err(err("empty modifier")),
                other => return Err(err(&format!("unknown modifier `{other}`"))),
            }
        }
        if let Some(m) = modifier_name(key) {
            // A modifier as the key itself ("shift") is valid only alone.
            if !modifier_parts.is_empty() {
                return Err(err(&format!("`{m}` cannot follow other modifiers")));
            }
        }
        // Zed/GPUI spell shifted letters as uppercase ("cmd-K" = cmd+shift+k).
        if syntax == KeySyntax::Zed && key.len() == 1 && key.as_bytes()[0].is_ascii_uppercase() {
            modifiers.shift = true;
        }
        Ok(Keystroke {
            modifiers,
            key: normalize_key(key),
        })
    }

    /// VS Code spelling: `ctrl+shift+alt+cmd+k`.
    pub fn to_vscode(&self) -> String {
        self.join('+')
    }

    /// GPUI / Zed spelling: `ctrl-alt-shift-cmd-k` (usable with
    /// `gpui::Keystroke::parse_with_os` / `KeyBinding::load`).
    pub fn to_gpui(&self) -> String {
        let mut s = String::new();
        let m = self.modifiers;
        for (on, name) in [
            (m.ctrl, "ctrl-"),
            (m.alt, "alt-"),
            (m.shift, "shift-"),
            (m.cmd, "cmd-"),
        ] {
            if on {
                s.push_str(name);
            }
        }
        s.push_str(&self.key);
        s
    }

    /// The keystroke as macOS hands it to GPUI when Shift turns a symbol or digit key
    /// into another character: `shift+cmd+=` arrives as `cmd++`, `shift+cmd+]` as
    /// `cmd+}`, `ctrl+shift+1` as `ctrl+!`. GPUI matches bindings exactly, so a binding
    /// spelled with Shift never fires on a real keyboard; bind this form as well.
    /// Uses the US layout, which macOS also reports for Latin keys while ⌘ is down on
    /// most other layouts (Russian, Armenian, Dvorak-QWERTY ⌘). `None` without Shift,
    /// for letters and for named keys (`shift+tab`, `shift+f5` keep their Shift).
    pub fn shift_folded(&self) -> Option<Keystroke> {
        if !self.modifiers.shift {
            return None;
        }
        let shifted = us_shifted(&self.key)?;
        Some(Keystroke {
            modifiers: Modifiers {
                shift: false,
                ..self.modifiers
            },
            key: shifted.to_string(),
        })
    }

    /// The keystroke with ⌘ replaced by Ctrl: how an everyday macOS shortcut is
    /// pressed on Windows and Linux (`cmd+s` → `ctrl+s`). A keystroke that already
    /// holds Ctrl loses a modifier (`ctrl+cmd+f` → `ctrl+f`).
    pub fn cmd_as_ctrl(&self) -> Keystroke {
        let mut modifiers = self.modifiers;
        if modifiers.cmd {
            modifiers.cmd = false;
            modifiers.ctrl = true;
        }
        Keystroke {
            modifiers,
            key: self.key.clone(),
        }
    }

    fn join(&self, sep: char) -> String {
        let mut s = String::new();
        let m = self.modifiers;
        for (on, name) in [
            (m.ctrl, "ctrl"),
            (m.shift, "shift"),
            (m.alt, "alt"),
            (m.cmd, "cmd"),
        ] {
            if on {
                s.push_str(name);
                s.push(sep);
            }
        }
        s.push_str(&self.key);
        s
    }
}

impl fmt::Display for Keystroke {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_vscode())
    }
}

/// One keystroke or a chord of several (`cmd+k cmd+s`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeySequence(Vec<Keystroke>);

impl KeySequence {
    /// Parses VS Code syntax; chord parts are separated by whitespace.
    pub fn parse(input: &str) -> Result<Self, KeyParseError> {
        Self::parse_with(input, KeySyntax::Vscode)
    }

    /// Parses a sequence in the given syntax.
    pub fn parse_with(input: &str, syntax: KeySyntax) -> Result<Self, KeyParseError> {
        let strokes = input
            .split_whitespace()
            .map(|part| Keystroke::parse_with(part, syntax))
            .collect::<Result<Vec<_>, _>>()?;
        if strokes.is_empty() {
            return Err(KeyParseError {
                input: input.to_string(),
                reason: "empty key".to_string(),
            });
        }
        Ok(KeySequence(strokes))
    }

    /// Builds a sequence from keystrokes (`None` when empty).
    pub fn from_keystrokes(strokes: Vec<Keystroke>) -> Option<Self> {
        (!strokes.is_empty()).then_some(KeySequence(strokes))
    }

    /// The keystrokes, first to last.
    pub fn keystrokes(&self) -> &[Keystroke] {
        &self.0
    }

    /// The first keystroke.
    pub fn first(&self) -> &Keystroke {
        // Invariant: never empty (enforced by every constructor).
        &self.0[0]
    }

    /// `true` when `prefix` is a strict prefix of this sequence.
    pub fn has_prefix(&self, prefix: &[Keystroke]) -> bool {
        prefix.len() < self.0.len() && self.0.starts_with(prefix)
    }

    /// VS Code spelling (`cmd+k cmd+s`).
    pub fn to_vscode(&self) -> String {
        self.join(Keystroke::to_vscode)
    }

    /// GPUI spelling (`cmd-k cmd-s`).
    pub fn to_gpui(&self) -> String {
        self.join(Keystroke::to_gpui)
    }

    /// The sequence with ⌘ replaced by Ctrl in every keystroke (see
    /// [`Keystroke::cmd_as_ctrl`]).
    pub fn cmd_as_ctrl(&self) -> Self {
        KeySequence(self.0.iter().map(Keystroke::cmd_as_ctrl).collect())
    }

    /// The sequence as a real keyboard delivers it, with every Shift+symbol keystroke
    /// folded (see [`Keystroke::shift_folded`]); `None` when nothing changes.
    pub fn shift_folded(&self) -> Option<Self> {
        if !self.0.iter().any(|k| k.shift_folded().is_some()) {
            return None;
        }
        Some(KeySequence(
            self.0
                .iter()
                .map(|k| k.shift_folded().unwrap_or_else(|| k.clone()))
                .collect(),
        ))
    }

    fn join(&self, f: impl Fn(&Keystroke) -> String) -> String {
        self.0.iter().map(f).collect::<Vec<_>>().join(" ")
    }
}

impl fmt::Display for KeySequence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_vscode())
    }
}

/// What Shift makes of a symbol or digit key on the US layout.
fn us_shifted(key: &str) -> Option<&'static str> {
    Some(match key {
        "`" => "~",
        "1" => "!",
        "2" => "@",
        "3" => "#",
        "4" => "$",
        "5" => "%",
        "6" => "^",
        "7" => "&",
        "8" => "*",
        "9" => "(",
        "0" => ")",
        "-" => "_",
        "=" => "+",
        "[" => "{",
        "]" => "}",
        "\\" => "|",
        ";" => ":",
        "'" => "\"",
        "," => "<",
        "." => ">",
        "/" => "?",
        _ => return None,
    })
}

fn modifier_name(key: &str) -> Option<&'static str> {
    match key.to_ascii_lowercase().as_str() {
        "ctrl" | "control" => Some("ctrl"),
        "shift" => Some("shift"),
        "alt" | "option" => Some("alt"),
        "cmd" | "command" | "meta" | "super" => Some("cmd"),
        _ => None,
    }
}

/// Normalizes key names from VS Code, Zed, Sublime and JetBrains spellings.
pub fn normalize_key(key: &str) -> String {
    let lower = key.trim().to_ascii_lowercase();
    let mapped = match lower.as_str() {
        "esc" => "escape",
        "return" => "enter",
        "del" | "forward_delete" | "forwarddelete" => "delete",
        "back_space" | "bksp" => "backspace",
        "pgup" | "page_up" => "pageup",
        "pgdown" | "pgdn" | "page_down" => "pagedown",
        "uparrow" | "arrowup" => "up",
        "downarrow" | "arrowdown" => "down",
        "leftarrow" | "arrowleft" => "left",
        "rightarrow" | "arrowright" => "right",
        "spacebar" => "space",
        "ins" => "insert",
        "open_bracket" => "[",
        "close_bracket" => "]",
        "back_slash" | "backslash" => "\\",
        "slash" | "forward_slash" => "/",
        "semicolon" => ";",
        "quote" => "'",
        "comma" => ",",
        "period" => ".",
        "minus" => "-",
        "equals" => "=",
        "back_quote" | "backquote" | "backtick" => "`",
        _ => return lower,
    };
    mapped.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// The keys as keymap.json writes them, or why they cannot be read.
    #[test]
    fn keys_are_read_in_each_spelling() {
        use KeySyntax::{Sublime, Vscode, Zed};
        for (syntax, text, expected) in [
            (Vscode, "cmd+shift+p", "shift+cmd+p"),
            (Vscode, " Alt+Shift+Ctrl+CMD+K ", "ctrl+shift+alt+cmd+k"),
            (Vscode, "control+option+command+k", "ctrl+alt+cmd+k"),
            (Vscode, "meta+k   win+opt+s", "cmd+k alt+cmd+s"),
            (Vscode, "cmd+K", "cmd+k"),
            (Vscode, "cmd+=", "cmd+="),
            (Vscode, "cmd++", "cmd++"),
            (Vscode, "+", "+"),
            (Vscode, "-", "-"),
            (Vscode, "alt+Esc", "alt+escape"),
            (Vscode, "cmd+PgDn", "cmd+pagedown"),
            (Vscode, "shift", "shift"),
            (Zed, "cmd-shift-p", "shift+cmd+p"),
            (Zed, "cmd-K", "shift+cmd+k"),
            (Zed, "secondary-s", "cmd+s"),
            (Zed, "cmd--", "cmd+-"),
            (Zed, "ctrl-k ctrl-+", "ctrl+k ctrl++"),
            (Sublime, "super+alt+up", "alt+cmd+up"),
            // Not keys.
            (Vscode, "   ", "invalid key `   `: empty key"),
            (
                Vscode,
                "cmd+",
                "invalid key `cmd+`: missing key after modifiers",
            ),
            (Vscode, "cmd++k", "invalid key `cmd++k`: empty modifier"),
            (
                Vscode,
                "hyper+k",
                "invalid key `hyper+k`: unknown modifier `hyper`",
            ),
            (
                Vscode,
                "cmd+shift",
                "invalid key `cmd+shift`: `shift` cannot follow other modifiers",
            ),
            (
                Zed,
                "cmd+s-k",
                "invalid key `cmd+s-k`: unknown modifier `cmd+s`",
            ),
        ] {
            let read = match KeySequence::parse_with(text, syntax) {
                Ok(keys) => keys.to_vscode(),
                Err(error) => error.to_string(),
            };
            assert_eq!(read, expected, "{text:?} in {syntax:?}");
        }
    }

    #[test]
    fn shift_folds_symbol_keys_as_macos_reports_them() {
        let folded = |text: &str| {
            let keys = KeySequence::parse(text).expect("keys");
            keys.shift_folded().map(|keys| keys.to_gpui())
        };
        for (text, expected) in [
            ("shift+cmd+=", "cmd-+"),
            ("shift+cmd+-", "cmd-_"),
            ("shift+cmd+]", "cmd-}"),
            ("shift+cmd+'", "cmd-\""),
            ("ctrl+shift+1", "ctrl-!"),
            ("shift+alt+cmd+/", "alt-cmd-?"),
            ("cmd+k shift+cmd+]", "cmd-k cmd-}"),
        ] {
            assert_eq!(folded(text).as_deref(), Some(expected), "{text}");
        }
        // Shift stays where macOS keeps it: letters, named keys, and no Shift at all.
        for text in [
            "shift+cmd+p",
            "shift+tab",
            "shift+f5",
            "cmd+=",
            "cmd+k cmd+s",
        ] {
            assert_eq!(folded(text), None, "{text}");
        }
    }

    #[test]
    fn command_becomes_control() {
        for (mac, pc) in [
            ("cmd+k shift+cmd+s", "ctrl+k ctrl+shift+s"),
            ("shift+alt+cmd+up", "ctrl+shift+alt+up"),
            // Nothing to replace, and one modifier less.
            ("ctrl+g", "ctrl+g"),
            ("ctrl+cmd+f", "ctrl+f"),
        ] {
            let keys = KeySequence::parse(mac).expect("keys");
            assert_eq!(keys.cmd_as_ctrl().to_vscode(), pc, "{mac}");
        }
    }

    fn modifiers() -> impl Strategy<Value = Modifiers> {
        (any::<bool>(), any::<bool>(), any::<bool>(), any::<bool>()).prop_map(
            |(ctrl, alt, shift, cmd)| Modifiers {
                ctrl,
                alt,
                shift,
                cmd,
            },
        )
    }

    fn key_name() -> impl Strategy<Value = String> {
        prop_oneof![
            "[a-z0-9]",
            Just("-".to_string()),
            Just("+".to_string()),
            Just("=".to_string()),
            Just("[".to_string()),
            Just("`".to_string()),
            Just("/".to_string()),
            Just("\\".to_string()),
            "f[1-9]",
            prop::sample::select(vec![
                "enter",
                "escape",
                "tab",
                "space",
                "backspace",
                "delete",
                "up",
                "down",
                "left",
                "right",
                "pageup",
                "pagedown",
                "home",
                "end",
            ])
            .prop_map(str::to_string),
        ]
    }

    fn keystroke() -> impl Strategy<Value = Keystroke> {
        (modifiers(), key_name()).prop_map(|(m, k)| Keystroke::new(m, &k))
    }

    proptest! {
        /// keymap.json has the first spelling, GPUI the second.
        #[test]
        fn key_spellings_round_trip(strokes in prop::collection::vec(keystroke(), 1..4)) {
            let keys = KeySequence::from_keystrokes(strokes).expect("non-empty");
            let vscode = KeySequence::parse(&keys.to_vscode());
            prop_assert_eq!(vscode.as_ref(), Ok(&keys));
            let gpui = KeySequence::parse_with(&keys.to_gpui(), KeySyntax::Zed);
            prop_assert_eq!(gpui.as_ref(), Ok(&keys));
        }
    }
}
