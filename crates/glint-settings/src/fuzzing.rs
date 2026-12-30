//! The bodies of the fuzz targets for what users paste into their configuration: JSONC settings,
//! `keymap.json`, keystrokes and `when` clauses. `fuzz/` calls them under libFuzzer, and this
//! crate's tests replay the inputs kept in `fuzz/regressions/` through the same bodies. Each one
//! only has to return: a panic, a hang or a huge allocation is the finding, and so is a binding
//! Glint writes back in a form it cannot read again.
//!
//! Built for tests and with the `fuzzing` feature only, never into a release.

use std::collections::BTreeSet;

use crate::jsonc::{JsoncDocument, parse_jsonc};
use crate::keymap::{KeySequence, KeySyntax, KeymapRule, Keystroke, WhenExpr, parse_keymap};

/// Keeps `value` from being optimized away: the target looks at what it parsed, as Glint would.
fn seen<T>(value: T) {
    std::hint::black_box(&value);
}

/// `jsonc`: a settings file.
pub fn jsonc(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    seen(parse_jsonc(&text));
    seen(JsoncDocument::parse(&text));
}

/// `keymap`: a `keymap.json`; the same text is also read as one keystroke, a sequence in each
/// syntax and a `when` clause.
pub fn keymap(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    if let Ok((rules, diagnostics)) = parse_keymap(&text, &BTreeSet::new()) {
        for problem in &diagnostics {
            assert!(
                text.get(problem.range.clone()).is_some(),
                "{problem:?} is not inside {text:?}"
            );
        }
        for rule in &rules {
            if let KeymapRule::Add(binding) = rule {
                // What an import writes into keymap.json, Glint must read again.
                let keys = binding.keys.to_vscode();
                assert!(
                    KeySequence::parse(&keys).is_ok(),
                    "{:?} is written as an unreadable key {keys:?}",
                    binding.keys,
                );
                if let Some(when) = &binding.when {
                    reads_again(when);
                }
            }
        }
    }
    for syntax in [KeySyntax::Vscode, KeySyntax::Zed, KeySyntax::Sublime] {
        seen(Keystroke::parse_with(&text, syntax));
        seen(KeySequence::parse_with(&text, syntax));
    }
    if let Ok(when) = WhenExpr::parse(&text) {
        reads_again(&when);
    }
}

/// The same for a condition.
fn reads_again(when: &WhenExpr) {
    let written = when.to_string();
    assert!(
        WhenExpr::parse(&written).is_ok(),
        "{when:?} is written as an unreadable {written:?}"
    );
}

#[cfg(test)]
#[path = "../../../fuzz/replay.rs"]
mod replay;

#[cfg(test)]
mod tests {
    use super::replay;
    use crate::settings::{LayerKind, SettingsStore};
    use proptest::prelude::*;

    const HERE: &str = env!("CARGO_MANIFEST_DIR");

    #[test]
    fn fuzz_regressions_do_not_panic() {
        replay::replay(HERE, "jsonc", super::jsonc);
        replay::replay(HERE, "keymap", super::keymap);
    }

    proptest! {
        /// Keys, conditions and files as a slip of the hand leaves them.
        #[test]
        fn no_reader_panics_on_random_text(
            text in prop_oneof![
                "\\PC{0,24}",
                "[a-z!&|()=~<>/' 0-9.]{0,64}",
                "[{}\\[\\]\":,0-9a-z. \n/*\u{feff}é-]{0,80}",
            ],
        ) {
            super::jsonc(text.as_bytes());
            super::keymap(text.as_bytes());
            for problem in SettingsStore::new().set_text(LayerKind::User, &text).diagnostics {
                prop_assert!(text.get(problem.range.clone()).is_some(), "{problem:?}");
            }
        }
    }
}
