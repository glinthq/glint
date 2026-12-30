//! Key presses -> bytes for the program (xterm conventions).
//!
//! Printable text is *not* produced here: it arrives through the platform text input path
//! (IME), so dead keys, Option-composed characters and CJK input work. This table only covers
//! keys that have no text (arrows, function keys, ...) and modifier combinations that turn
//! text keys into control sequences (Ctrl-C, Option-as-Meta, ...).

use crate::model::TermModes;

/// Modifier state of a key press.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct KeyModifiers {
    /// Control.
    pub ctrl: bool,
    /// Option / Alt.
    pub alt: bool,
    /// Shift.
    pub shift: bool,
    /// Command / Super. Command shortcuts belong to the IDE and are never encoded.
    pub cmd: bool,
    /// The `fn` key.
    pub function: bool,
}

impl KeyModifiers {
    /// No modifier held.
    pub const NONE: Self = Self {
        ctrl: false,
        alt: false,
        shift: false,
        cmd: false,
        function: false,
    };

    /// xterm modifier parameter: `1 + shift + 2*alt + 4*ctrl`.
    fn xterm_param(self) -> u8 {
        1 + self.shift as u8 + 2 * self.alt as u8 + 4 * self.ctrl as u8
    }

    fn any_xterm(self) -> bool {
        self.shift || self.alt || self.ctrl
    }
}

/// A key press, in GPUI's vocabulary (`key` is `"a"`, `"enter"`, `"left"`, `"f5"`, ...).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyInput<'a> {
    /// Key name: a lowercase letter or symbol, or a named key.
    pub key: &'a str,
    /// Held modifiers.
    pub mods: KeyModifiers,
}

/// Encodes a key press. Returns `None` when the key should go to text input (plain printable
/// keys) or to the IDE (Command shortcuts, unknown keys).
///
/// `option_as_meta`: treat Option / Alt as Meta (Alt-b sends `ESC b`) instead of composing
/// characters (Option-e then e types `é`, the macOS default). Windows and Linux
/// keyboards have no composing Alt, so there Alt is Meta.
///
/// `option_arrows_move_by_word`: macOS's Option-Left / Right send `ESC b` / `ESC f`
/// (Terminal.app, VS Code). Elsewhere Alt+arrow is xterm's own sequence and Ctrl+arrow
/// is what shells move by word with.
pub fn encode_key(
    input: &KeyInput<'_>,
    modes: &TermModes,
    option_as_meta: bool,
    option_arrows_move_by_word: bool,
) -> Option<Vec<u8>> {
    let mods = input.mods;
    if mods.cmd {
        return None;
    }
    if let Some(bytes) = named_key(input.key, mods, modes, option_arrows_move_by_word) {
        return Some(bytes);
    }

    let mut chars = input.key.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        // Multi-character names we do not know (e.g. "f30", media keys).
        return None;
    }

    if mods.ctrl {
        let base = if mods.shift && ch.is_ascii_lowercase() {
            ch.to_ascii_uppercase()
        } else {
            ch
        };
        let control = control_byte(base)?;
        let mut out = Vec::with_capacity(2);
        if mods.alt {
            out.push(0x1b);
        }
        out.push(control);
        return Some(out);
    }

    if mods.alt && option_as_meta {
        let ch = if mods.shift {
            ch.to_uppercase().next().unwrap_or(ch)
        } else {
            ch
        };
        let mut out = vec![0x1b];
        let mut buf = [0u8; 4];
        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
        return Some(out);
    }

    None
}

/// The C0 control code for Ctrl + `ch`.
fn control_byte(ch: char) -> Option<u8> {
    Some(match ch {
        'a'..='z' => ch as u8 - b'a' + 1,
        'A'..='Z' => ch as u8 - b'A' + 1,
        '@' | ' ' | '2' | '`' => 0x00,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' | '5' => 0x1d,
        '^' | '6' | '~' => 0x1e,
        '_' | '7' | '-' | '/' => 0x1f,
        '?' | '8' => 0x7f,
        _ => return None,
    })
}

fn csi_cursor(letter: char, mods: KeyModifiers, app_cursor: bool) -> Vec<u8> {
    if mods.any_xterm() {
        format!("\x1b[1;{}{letter}", mods.xterm_param()).into_bytes()
    } else if app_cursor {
        format!("\x1bO{letter}").into_bytes()
    } else {
        format!("\x1b[{letter}").into_bytes()
    }
}

fn csi_tilde(code: u8, mods: KeyModifiers) -> Vec<u8> {
    if mods.any_xterm() {
        format!("\x1b[{code};{}~", mods.xterm_param()).into_bytes()
    } else {
        format!("\x1b[{code}~").into_bytes()
    }
}

fn ss3_function(letter: char, mods: KeyModifiers) -> Vec<u8> {
    if mods.any_xterm() {
        format!("\x1b[1;{}{letter}", mods.xterm_param()).into_bytes()
    } else {
        format!("\x1bO{letter}").into_bytes()
    }
}

fn named_key(
    key: &str,
    mods: KeyModifiers,
    modes: &TermModes,
    option_arrows_move_by_word: bool,
) -> Option<Vec<u8>> {
    let only_alt = option_arrows_move_by_word && mods.alt && !mods.ctrl && !mods.shift;
    let bytes = match key {
        // macOS convention (Terminal.app, VS Code): Option-Left/Right move by word.
        "left" if only_alt => b"\x1bb".to_vec(),
        "right" if only_alt => b"\x1bf".to_vec(),
        "up" => csi_cursor('A', mods, modes.app_cursor),
        "down" => csi_cursor('B', mods, modes.app_cursor),
        "right" => csi_cursor('C', mods, modes.app_cursor),
        "left" => csi_cursor('D', mods, modes.app_cursor),
        "home" => csi_cursor('H', mods, modes.app_cursor),
        "end" => csi_cursor('F', mods, modes.app_cursor),
        "insert" => csi_tilde(2, mods),
        "delete" => csi_tilde(3, mods),
        "pageup" => csi_tilde(5, mods),
        "pagedown" => csi_tilde(6, mods),
        "f1" => ss3_function('P', mods),
        "f2" => ss3_function('Q', mods),
        "f3" => ss3_function('R', mods),
        "f4" => ss3_function('S', mods),
        "f5" => csi_tilde(15, mods),
        "f6" => csi_tilde(17, mods),
        "f7" => csi_tilde(18, mods),
        "f8" => csi_tilde(19, mods),
        "f9" => csi_tilde(20, mods),
        "f10" => csi_tilde(21, mods),
        "f11" => csi_tilde(23, mods),
        "f12" => csi_tilde(24, mods),
        "f13" => csi_tilde(25, mods),
        "f14" => csi_tilde(26, mods),
        "f15" => csi_tilde(28, mods),
        "f16" => csi_tilde(29, mods),
        "f17" => csi_tilde(31, mods),
        "f18" => csi_tilde(32, mods),
        "f19" => csi_tilde(33, mods),
        "f20" => csi_tilde(34, mods),
        "enter" => {
            if mods.alt {
                b"\x1b\r".to_vec()
            } else {
                b"\r".to_vec()
            }
        }
        "tab" => {
            if mods.ctrl {
                // Ctrl-Tab switches IDE tabs.
                return None;
            } else if mods.shift {
                b"\x1b[Z".to_vec()
            } else if mods.alt {
                b"\x1b\t".to_vec()
            } else {
                b"\t".to_vec()
            }
        }
        "backspace" => match (mods.ctrl, mods.alt) {
            (false, false) => b"\x7f".to_vec(),
            (true, false) => b"\x08".to_vec(),
            (false, true) => b"\x1b\x7f".to_vec(),
            (true, true) => b"\x1b\x08".to_vec(),
        },
        "escape" => {
            if mods.alt {
                b"\x1b\x1b".to_vec()
            } else {
                b"\x1b".to_vec()
            }
        }
        "space" if mods.ctrl && mods.alt => b"\x1b\x00".to_vec(),
        "space" if mods.ctrl => vec![0],
        // Plain, Shift- and Option-space type text through the input handler.
        "space" => return None,
        _ => return None,
    };
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A key press written as `ctrl-shift-left`.
    fn input(text: &str) -> KeyInput<'_> {
        let (mut key, mut mods) = (text, KeyModifiers::NONE);
        for (name, held) in [
            ("ctrl-", &mut mods.ctrl),
            ("alt-", &mut mods.alt),
            ("shift-", &mut mods.shift),
            ("cmd-", &mut mods.cmd),
        ] {
            if let Some(rest) = key.strip_prefix(name) {
                (key, *held) = (rest, true);
            }
        }
        KeyInput { key, mods }
    }

    /// The bytes are those of xterm's "ctlseqs". A key without any is left to the text input, or
    /// to Glint.
    #[test]
    fn keys_are_sent_as_xterm_sends_them() {
        let [normal, app_cursor] = [false, true].map(|app_cursor| TermModes {
            app_cursor,
            ..TermModes::default()
        });
        // Option as on a Mac: it composes text, and moves by word with the arrows.
        #[rustfmt::skip]
        let sent = [
            ("up", "\x1b[A"), ("down", "\x1b[B"), ("right", "\x1b[C"), ("left", "\x1b[D"),
            ("home", "\x1b[H"), ("end", "\x1b[F"), ("insert", "\x1b[2~"), ("delete", "\x1b[3~"),
            ("pageup", "\x1b[5~"), ("pagedown", "\x1b[6~"),
            ("shift-up", "\x1b[1;2A"), ("alt-up", "\x1b[1;3A"), ("ctrl-right", "\x1b[1;5C"),
            ("ctrl-delete", "\x1b[3;5~"), ("alt-pagedown", "\x1b[6;3~"),
            ("alt-left", "\x1bb"), ("alt-right", "\x1bf"),
            ("alt-shift-left", "\x1b[1;4D"), ("ctrl-alt-right", "\x1b[1;7C"),
            ("f1", "\x1bOP"), ("f2", "\x1bOQ"), ("f3", "\x1bOR"), ("f4", "\x1bOS"), ("shift-f1", "\x1b[1;2P"),
            ("f5", "\x1b[15~"), ("f6", "\x1b[17~"), ("f7", "\x1b[18~"), ("f8", "\x1b[19~"),
            ("f9", "\x1b[20~"), ("f10", "\x1b[21~"), ("f11", "\x1b[23~"), ("f12", "\x1b[24~"),
            ("f13", "\x1b[25~"), ("f14", "\x1b[26~"), ("f15", "\x1b[28~"), ("f16", "\x1b[29~"),
            ("f17", "\x1b[31~"), ("f18", "\x1b[32~"), ("f19", "\x1b[33~"), ("f20", "\x1b[34~"),
            ("enter", "\r"), ("shift-enter", "\r"), ("alt-enter", "\x1b\r"),
            ("tab", "\t"), ("shift-tab", "\x1b[Z"), ("alt-tab", "\x1b\t"),
            ("backspace", "\x7f"), ("ctrl-backspace", "\x08"), ("alt-backspace", "\x1b\x7f"),
            ("ctrl-alt-backspace", "\x1b\x08"), ("escape", "\x1b"), ("alt-escape", "\x1b\x1b"),
            ("ctrl-a", "\x01"), ("ctrl-c", "\x03"), ("ctrl-z", "\x1a"), ("ctrl-shift-c", "\x03"),
            ("ctrl-alt-x", "\x1b\x18"), ("ctrl-space", "\0"), ("ctrl-alt-space", "\x1b\0"),
            ("ctrl-@", "\0"), ("ctrl-2", "\0"), ("ctrl-`", "\0"), ("ctrl-[", "\x1b"), ("ctrl-3", "\x1b"),
            ("ctrl-\\", "\x1c"), ("ctrl-4", "\x1c"), ("ctrl-]", "\x1d"), ("ctrl-5", "\x1d"),
            ("ctrl-^", "\x1e"), ("ctrl-6", "\x1e"), ("ctrl-~", "\x1e"), ("ctrl-_", "\x1f"),
            ("ctrl-7", "\x1f"), ("ctrl--", "\x1f"), ("ctrl-/", "\x1f"), ("ctrl-?", "\x7f"), ("ctrl-8", "\x7f"),
        ];
        for (keys, bytes) in sent {
            let sent = encode_key(&input(keys), &normal, false, true);
            assert_eq!(sent, Some(bytes.into()), "{keys}");
        }
        for keys in [
            "a",
            "space",
            "alt-b",
            "ctrl-é",
            "ctrl-tab",
            "f30",
            "cmd-c",
            "cmd-left",
            "ctrl-cmd-v",
        ] {
            let sent = encode_key(&input(keys), &normal, false, true);
            assert_eq!(sent, None, "{keys}");
        }

        // A program in the application mode of the cursor keys (vim, less).
        #[rustfmt::skip]
        let sent = [
            ("up", "\x1bOA"), ("down", "\x1bOB"), ("right", "\x1bOC"), ("left", "\x1bOD"),
            ("home", "\x1bOH"), ("end", "\x1bOF"), ("ctrl-shift-left", "\x1b[1;6D"),
        ];
        for (keys, bytes) in sent {
            let sent = encode_key(&input(keys), &app_cursor, false, true);
            assert_eq!(sent, Some(bytes.into()), "{keys}");
        }

        // Alt as Meta, and as xterm has it with the arrows: Windows and Linux.
        for (keys, bytes) in [
            ("alt-b", "\x1bb"),
            ("alt-shift-b", "\x1bB"),
            ("alt-ж", "\x1bж"),
            ("alt-left", "\x1b[1;3D"),
            ("alt-right", "\x1b[1;3C"),
        ] {
            let sent = encode_key(&input(keys), &normal, true, false);
            assert_eq!(sent, Some(bytes.into()), "{keys}");
        }
    }
}
