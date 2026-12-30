//! The update feed and the release notes. The body is in `glint_update::fuzzing`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| glint_update::fuzzing::update_feed(data));
