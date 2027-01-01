//! Which key of the keyboard an action of a view, or the canvas itself, asks for.

use glint_extensions::glint::manifest::ViewAction;
use glint_settings::KeySequence;
use gpui_kit::{App, Keystroke};

/// A view's key on this system: `cmd` is Ctrl off macOS.
pub(super) fn local(key: &str, mac: bool) -> Option<KeySequence> {
    let keys = KeySequence::parse(key).ok()?;
    Some(if mac { keys } else { keys.cmd_as_ctrl() })
}

/// Whether `pressed` is `key`. Shift with a digit or a symbol comes as the character it types on
/// macOS and Linux (`shift+1` as `!`), and with its Shift on Windows.
pub(super) fn is(pressed: &Keystroke, key: &str, mac: bool) -> bool {
    let Some(keys) = local(key, mac) else {
        return false;
    };
    let same = |wanted: &glint_settings::Keystroke| {
        let (m, k) = (wanted.modifiers, pressed.modifiers);
        wanted.key == pressed.key
            && (m.ctrl, m.alt, m.shift, m.cmd) == (k.control, k.alt, k.shift, k.platform)
    };
    let wanted = keys.first();
    same(wanted) || wanted.shift_folded().as_ref().is_some_and(same)
}

/// The keys `action` has by default.
pub(super) fn defaults(action: &ViewAction) -> impl Iterator<Item = &String> {
    action.key.iter().chain(&action.alternate_keys)
}

/// Whether the person gave the command other keys, which replace its defaults.
pub(super) fn rebound(action: &ViewAction, cx: &App) -> bool {
    glint_base::config::key_for_command(&action.id, cx).is_some()
}

#[cfg(test)]
mod tests {
    use super::is;
    use gpui_kit::Keystroke;

    #[test]
    fn a_key_with_shift_is_known_by_what_it_types_too() {
        let pressed = |key| Keystroke::parse(key).unwrap();
        for key in ["shift-1", "!"] {
            assert!(is(&pressed(key), "shift+1", true), "{key}");
        }
        for key in ["cmd-shift-.", "cmd->"] {
            assert!(is(&pressed(key), "cmd+shift+.", true), "{key}");
        }
        assert!(is(&pressed("ctrl-}"), "ctrl+shift+]", false));
        assert!(is(&pressed("ctrl-shift-g"), "cmd+shift+g", false));
        assert!(!is(&pressed("1"), "shift+1", true));
        assert!(!is(&pressed("cmd-g"), "cmd+shift+g", true));
    }
}
