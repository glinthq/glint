//! A VS Code extension's `package.json`. The body is in `glint_extensions::fuzzing`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| glint_extensions::fuzzing::vscode_manifest(data));
