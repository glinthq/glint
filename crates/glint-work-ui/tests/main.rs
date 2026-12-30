//! Every integration test of this crate, in one program: each file in `tests/` is a module here. A
//! new test file is added below; `infra/ci/test_test_layout.py` fails when one is missing.

// Every file here is a test, built only for `cargo test`: there is no library to keep it out of.
#![allow(clippy::tests_outside_test_module)]

// Helpers the test files share.
mod common;

mod machines;
mod work;
mod work_assemble;
mod work_board;
mod work_finished;
mod work_gates;
mod work_loop_ui;
mod work_overview;
mod work_schedule_ui;
mod work_turn;
