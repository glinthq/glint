//! The journal of a task on another machine. The body is in `glint_tasks::fuzzing`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| glint_tasks::fuzzing::guest_journal(data));
