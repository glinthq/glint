//! Every integration test of this crate, in one program: each file in `tests/` is a module here. A
//! new test file is added below; `infra/ci/test_test_layout.py` fails when one is missing.

// Every file here is a test, built only for `cargo test`: there is no library to keep it out of.
#![allow(clippy::tests_outside_test_module)]

extern crate gpui_kit as gpui;

mod button;
#[expect(dead_code, reason = "the gallery shows the words")]
mod cases;
mod charts;
mod chat;
mod controls;
mod dates_and_charts;
mod menu;
mod old_kit;
mod panels;
mod select;
mod shadcn;
mod small_parts;
mod submenu;
mod support;
mod toast;
mod tooltip;
mod typing;
mod window;
