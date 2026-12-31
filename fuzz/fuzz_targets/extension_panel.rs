//! A guest's JSON response. The body is in `glint_extensions::fuzzing`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| glint_extensions::fuzzing::extension_panel(data));
