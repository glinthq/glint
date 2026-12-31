//! Every integration test of this crate, in one program: each file in `tests/` is a module here.
//! Cargo would link each file into a program of its own, and these programs took most of the
//! build's time and of `target/`. A new test file is added below; `infra/ci/test_test_layout.py`
//! fails when one is missing.

// Every file here is a test, built only for `cargo test`: there is no library to keep it out of.
#![allow(clippy::tests_outside_test_module)]

// Helpers the test files share.
mod common;

// Shared by long_messages.rs and perf.rs, which each drive part of it.
#[cfg(unix)]
#[allow(dead_code)]
#[path = "common/long_chat.rs"]
mod long_chat;

mod agents;
mod cards;
mod chat_search;
mod chat_width;
mod children;
mod codex_commands;
mod comments;
mod find_in_chat;
mod findings;
mod goal;
mod long_messages;
mod machine_chats;
mod no_folder_chat;
mod perf;
mod profiles;
mod questions;
mod random_chats;
mod reply_pictures;
mod rewind;
mod runs;
mod side_question;
mod skills;
mod slash;
mod switch;
mod untrusted_agents;
mod worktrees;
