//! Every integration test of this crate, in one program: each file in `tests/` is a module here.
//! Cargo would link each file into a program of its own, and these programs took most of the
//! build's time and of `target/`. A new test file is added below; `infra/ci/test_test_layout.py`
//! fails when one is missing.

// Every file here is a test, built only for `cargo test`: there is no library to keep it out of.
#![allow(clippy::tests_outside_test_module)]

// Helpers the test files share.
mod common;

mod cleanup;
mod convert;
mod fix;
mod guest;
mod index;
mod issue;
mod json;
mod numbers;
mod place;
mod readme;
mod repository;
mod roles;
mod rounds;
mod runner_rules;
mod runs;
mod schedule;
mod skill;
mod take;
