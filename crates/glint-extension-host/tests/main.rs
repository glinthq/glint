//! Every integration test of this crate, in one program: each file in `tests/` is a module here.
//! Cargo would link each file into a program of its own, and these programs took most of the
//! build's time and of `target/`. A new test file is added below; `infra/ci/test_test_layout.py`
//! fails when one is missing.

// Every file here is a test, built only for `cargo test`: there is no library to keep it out of.
#![allow(clippy::tests_outside_test_module)]

// Helpers the test files share.
mod common;

mod cache;
mod commands;
mod editing;
mod engine;
mod hooks;
mod limits;
mod panels;
mod permissions;
mod versions;
mod views;
mod wasi;
mod wit;
