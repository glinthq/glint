//! One grammar file. The reader lives in `glint_extensions::fuzzing`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| glint_extensions::fuzzing::textmate(data));
