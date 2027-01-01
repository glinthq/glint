//! The tests of `glint-previews`, one program: each file in `tests/` is a module here, and
//! `infra/ci/test_test_layout.py` fails when one is missing.

// Every file here is a test, built only for `cargo test`: there is no library to keep it out of.
#![allow(clippy::tests_outside_test_module)]

// Helpers the test files share.
mod support;

mod colors;
mod icons;
mod program;
