//! # glint-base
//!
//! What every part of the app stands on. The window (`glint-app`) and the parts it is put together
//! from use this crate; it names none of them.
//!
//! | Module | What it does |
//! |---|---|
//! | [`config`] | glint-settings `LiveConfig` → theme, fonts, keymap rebinding, through [`config::Hooks`] |
//! | [`persistence`] | `layout.json` per workspace, recent workspaces, first-run flag |
//! | [`notifications`] | The record behind the bell |
//! | [`actions`], [`command_hub`] | Workspace actions, and command id → GPUI action |
//! | [`item`], [`tools`], [`tool_id`] | The [`item::TabItem`] seam for everything in a tab, and the tools' registry |
//! | [`windows`] | The open windows, and what a part may ask of one |
//! | [`followers`] | What follows a change of the extensions, their store, the language or a sign-in |
//! | [`project`], [`github`], [`askpass`] | A folder's project, the GitHub account and runs, Git's questions |
//! | [`highlight`] | A file's preview with highlighting, and the theme's color of each kind |
//! | [`extensions`], [`formatters`] | The extensions that are on, and the formatters known |
//! | [`link`], [`known_machines`], [`mcp_oauth`] | Paired machines, and the sign-ins the system keychain keeps |
//! | [`updater`], [`notes_page`] | Updates and the release notes |

#![warn(missing_docs)]

// GPUI derive macros (`Action`, `IntoElement`) emit `gpui::` paths.
extern crate gpui_kit as gpui;

pub mod accounts;
pub mod actions;
pub mod askpass;
pub mod command_hub;
pub mod config;
pub mod extensions;
pub mod followers;
pub mod formatters;
pub mod github;
pub mod highlight;
pub mod item;
pub mod known_machines;
pub mod link;
pub mod mcp_oauth;
pub mod notes_page;
pub mod notifications;
pub mod open_menu;
pub mod panel;
pub mod persistence;
pub mod project;
pub mod tool_id;
pub mod tools;
pub mod updater;
pub mod windows;
pub mod word_wrap;
