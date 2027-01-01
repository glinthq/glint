//! Every integration test of this crate, in one program: each file in `tests/` is a module here.
//! Cargo would link each file into a program of its own, and these programs took most of the
//! build's time and of `target/`. A new test file is added below; `infra/ci/test_test_layout.py`
//! fails when one is missing.

// Every file here is a test, built only for `cargo test`: there is no library to keep it out of.
#![allow(clippy::tests_outside_test_module)]

mod add_machine;
mod agent_path;
mod agents;
mod app;
mod askpass;
mod attention;
mod awake;
mod blame;
mod chat_field;
mod chats;
mod chats_helper;
mod chats_tool;
mod child_chats;
mod clone;
mod commit_message;
mod common;
mod crash_notice;
mod dialogs;
mod edge_cases;
mod editable_views;
mod escape;
mod extension_panels;
mod extension_views;
mod file_history;
mod follow;
mod formatting;
mod git_hooks;
mod github;
mod handoff;
mod info_plist;
mod integration;
mod language_server;
mod link_page;
mod links;
mod linters;
mod machine_chats;
mod machines;
mod main_chat;
mod markdown_preview;
mod mcp_header;
mod menus;
mod one_window;
mod pairing;
mod panels;
mod perf_log;
mod preview;
mod profiles;
mod project_host;
mod pull_requests;
mod qa_editor_keys;
mod qa_robustness;
mod queue;
mod review_comments;
mod russian;
mod send_to_machine;
mod several_agents;
mod source_control;
mod task_cli;
mod terminal_chats;
mod title_bar_counts;
mod toasts;
mod tools;
mod ui_font;
mod untrusted_chat;
mod updater;
mod usage;
mod viewers;
mod work;
mod work_cleanup;
mod work_fix;
mod work_loop;
mod work_runner;
mod work_schedule;
mod workspace;
mod worktree_setup;
mod worktrees;
mod youtrack;
mod zoom;
