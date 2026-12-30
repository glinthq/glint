//! A `keymap.json`, a keystroke, a `when` clause. The body is in `glint_settings::fuzzing`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| glint_settings::fuzzing::keymap(data));
