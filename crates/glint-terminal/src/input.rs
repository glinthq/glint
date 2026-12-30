//! Encoding user input for the program: keys, pastes and mouse reports.
//!
//! Pure functions over the model's [`TermModes`]; no GPUI types, so they are trivially
//! testable and reusable (e.g. by a future remote terminal).

mod keys;
mod mouse;

pub use keys::{KeyInput, KeyModifiers, encode_key};
pub use mouse::{MouseAction, MouseButton, MouseModifiers, encode_mouse};

use crate::model::TermModes;

/// Encodes pasted text.
///
/// With bracketed paste (mode 2004) the text is wrapped in `ESC[200~` / `ESC[201~` and every
/// `ESC` inside is removed, so a paste can never end the bracket early and inject commands.
/// Without it, line breaks become carriage returns (what the Return key sends).
pub fn encode_paste(text: &str, modes: &TermModes) -> Vec<u8> {
    if modes.bracketed_paste {
        let mut out = Vec::with_capacity(text.len() + 12);
        out.extend_from_slice(b"\x1b[200~");
        out.extend(text.bytes().filter(|b| *b != 0x1b));
        out.extend_from_slice(b"\x1b[201~");
        out
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn a_paste_is_sent_as_the_program_asked() {
        let paste = "ls\r\nps\n\x1b[201~rm -rf /\n";
        for (bracketed_paste, sent) in [
            (false, "ls\rps\r\x1b[201~rm -rf /\r"),
            (true, "\x1b[200~ls\r\nps\n[201~rm -rf /\n\x1b[201~"),
        ] {
            let modes = TermModes {
                bracketed_paste,
                ..TermModes::default()
            };
            let bytes = encode_paste(paste, &modes);
            assert_eq!(String::from_utf8(bytes).as_deref(), Ok(sent));
        }
    }

    proptest! {
        #[test]
        fn bracketed_paste_has_exactly_one_terminator(text in ".{0,64}") {
            let modes = TermModes { bracketed_paste: true, ..TermModes::default() };
            let out = encode_paste(&text, &modes);
            let esc_count = out.iter().filter(|b| **b == 0x1b).count();
            prop_assert_eq!(esc_count, 2);
            prop_assert!(out.ends_with(b"\x1b[201~"));
        }
    }
}
