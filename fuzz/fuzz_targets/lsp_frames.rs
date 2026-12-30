//! A language server's output. The body is in `glint_lsp::fuzzing`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| glint_lsp::fuzzing::lsp_frames(data));
