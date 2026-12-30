//! What the other machine of a link sends. The body is in `glint_link::fuzzing`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| glint_link::fuzzing::link_frames(data));
