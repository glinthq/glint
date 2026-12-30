//! Mouse reports for programs that enabled mouse tracking (vim, htop, tmux, ...).

use crate::model::TermModes;

/// A mouse button as reported to the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseButton {
    /// Primary button.
    Left,
    /// Middle button.
    Middle,
    /// Secondary button.
    Right,
}

/// What happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseAction {
    /// A button went down.
    Press(MouseButton),
    /// A button went up.
    Release(MouseButton),
    /// The pointer moved to another cell, optionally with a button held.
    Motion(Option<MouseButton>),
    /// One wheel notch up.
    WheelUp,
    /// One wheel notch down.
    WheelDown,
}

/// Modifiers included in mouse reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MouseModifiers {
    /// Shift (normally reserved for local selection, see the view).
    pub shift: bool,
    /// Option / Alt.
    pub alt: bool,
    /// Control.
    pub ctrl: bool,
}

fn button_code(button: MouseButton) -> u8 {
    match button {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
    }
}

/// Encodes a mouse event at a zero-based cell, or `None` if the program did not ask for this
/// kind of report (or the position cannot be encoded in the active format).
pub fn encode_mouse(
    action: MouseAction,
    col: usize,
    row: usize,
    mods: MouseModifiers,
    modes: &TermModes,
) -> Option<Vec<u8>> {
    let wanted = match action {
        MouseAction::Press(_)
        | MouseAction::Release(_)
        | MouseAction::WheelUp
        | MouseAction::WheelDown => modes.mouse_mode(),
        MouseAction::Motion(Some(_)) => modes.mouse_drag || modes.mouse_motion,
        MouseAction::Motion(None) => modes.mouse_motion,
    };
    if !wanted {
        return None;
    }

    let mut code = match action {
        MouseAction::Press(b) | MouseAction::Release(b) => button_code(b),
        MouseAction::Motion(Some(b)) => 32 + button_code(b),
        MouseAction::Motion(None) => 32 + 3,
        MouseAction::WheelUp => 64,
        MouseAction::WheelDown => 65,
    };
    if mods.shift {
        code += 4;
    }
    if mods.alt {
        code += 8;
    }
    if mods.ctrl {
        code += 16;
    }
    let release = matches!(action, MouseAction::Release(_));
    let (x, y) = (col + 1, row + 1);

    if modes.sgr_mouse {
        let suffix = if release { 'm' } else { 'M' };
        return Some(format!("\x1b[<{code};{x};{y}{suffix}").into_bytes());
    }

    // Legacy X10 encoding: releases do not say which button went up.
    if release {
        code = (code & !0b11) | 3;
    }
    let mut out = b"\x1b[M".to_vec();
    out.push(32 + code);
    if modes.utf8_mouse {
        for v in [x, y] {
            let value = u32::try_from(v + 32).ok().filter(|v| *v < 2048)?;
            let ch = char::from_u32(value)?;
            let mut buf = [0u8; 4];
            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
        }
    } else {
        for v in [x, y] {
            out.push(u8::try_from(v + 32).ok()?);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_events_are_reported_as_the_program_asked() {
        use MouseAction::{Motion, Press, Release, WheelDown, WheelUp};
        use MouseButton::{Left, Middle, Right};
        let none = TermModes::default();
        let legacy = TermModes {
            mouse_report_click: true,
            ..none
        };
        let utf8 = TermModes {
            utf8_mouse: true,
            ..legacy
        };
        let clicks = TermModes {
            sgr_mouse: true,
            ..utf8
        };
        let drags = TermModes {
            mouse_drag: true,
            sgr_mouse: true,
            ..none
        };
        let motion = TermModes {
            mouse_motion: true,
            sgr_mouse: true,
            ..none
        };
        type Row<'a> = (
            TermModes,
            MouseAction,
            (usize, usize),
            &'a str,
            Option<&'a [u8]>,
        );
        #[rustfmt::skip]
        let rows: [Row; 29] = [
            (none, Press(Left), (0, 0), "", None),
            (none, WheelUp, (0, 0), "", None),
            (none, Motion(Some(Left)), (0, 0), "", None),
            (clicks, Press(Left), (4, 9), "", Some(b"\x1b[<0;5;10M")),
            (clicks, Press(Middle), (300, 0), "", Some(b"\x1b[<1;301;1M")),
            (clicks, Press(Right), (0, 0), "", Some(b"\x1b[<2;1;1M")),
            (clicks, Release(Right), (0, 0), "", Some(b"\x1b[<2;1;1m")),
            (clicks, WheelUp, (1, 1), "", Some(b"\x1b[<64;2;2M")),
            (clicks, WheelDown, (1, 1), "", Some(b"\x1b[<65;2;2M")),
            (clicks, Press(Left), (0, 0), "shift", Some(b"\x1b[<4;1;1M")),
            (clicks, Press(Left), (0, 0), "alt", Some(b"\x1b[<8;1;1M")),
            (clicks, WheelDown, (0, 0), "ctrl", Some(b"\x1b[<81;1;1M")),
            (clicks, Release(Left), (0, 0), "shift-alt-ctrl", Some(b"\x1b[<28;1;1m")),
            (clicks, Motion(Some(Left)), (0, 0), "", None),
            (clicks, Motion(None), (0, 0), "", None),
            // A drag is a motion with a button held.
            (drags, Press(Left), (0, 0), "", Some(b"\x1b[<0;1;1M")),
            (drags, Motion(Some(Left)), (2, 3), "", Some(b"\x1b[<32;3;4M")),
            (drags, Motion(None), (0, 0), "", None),
            (motion, Release(Left), (0, 0), "", Some(b"\x1b[<0;1;1m")),
            (motion, Motion(Some(Right)), (0, 0), "", Some(b"\x1b[<34;1;1M")),
            (motion, Motion(None), (0, 0), "", Some(b"\x1b[<35;1;1M")),
            // The old form does not say which button went up, and ends at column 223.
            (legacy, Press(Left), (0, 0), "", Some(b"\x1b[M !!")),
            (legacy, Press(Right), (1, 2), "ctrl", Some(b"\x1b[M2\"#")),
            (legacy, Release(Left), (0, 0), "", Some(b"\x1b[M#!!")),
            (legacy, Release(Right), (0, 0), "ctrl", Some(b"\x1b[M3!!")),
            (legacy, Press(Left), (222, 0), "", Some(b"\x1b[M \xff!")),
            (legacy, Press(Left), (223, 0), "", None),
            (utf8, Press(Left), (300, 0), "", Some(b"\x1b[M \xc5\x8d!")),
            (utf8, Press(Left), (0, 2015), "", None),
        ];
        for (modes, action, (col, row), held, report) in rows {
            let mods = MouseModifiers {
                shift: held.contains("shift"),
                alt: held.contains("alt"),
                ctrl: held.contains("ctrl"),
            };
            let sent = encode_mouse(action, col, row, mods, &modes);
            let case = format!("{action:?} at {col}, {row} with {held:?} in {modes:?}");
            assert_eq!(sent.as_deref(), report, "{case}");
        }
    }
}
