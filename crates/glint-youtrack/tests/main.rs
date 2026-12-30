//! Every integration test of this crate, in one program: each file in `tests/` is a module here.

// Every file here is a test, built only for `cargo test`: there is no library to keep it out of.
#![allow(clippy::tests_outside_test_module)]

mod address;
mod client;
mod model;
