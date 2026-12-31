//! # glint-pickers
//!
//! The palette and the pickers, and the work with another machine they lead to. A picker is a
//! delegate of `glint_ui`'s picker: it lists, filters and says what was taken; what then happens is
//! the window's, which made it. Stands on `glint-base`.
//!
//! | Module | What it picks |
//! |---|---|
//! | [`popup`] | The CommandPopup (Go to · Actions · Tools · Search) |
//! | [`branches`], [`clone_picker`], [`workflow_picker`] | A branch, a repository to clone, a workflow to run |
//! | [`theme_picker`], [`locale_picker`], [`formatter_picker`], [`snippet_picker`], [`status_picker`] | A theme, the language of the interface, a formatter, a snippet, what the status bar offers |
//! | [`agents_picker`], [`profiles_picker`], [`mcp_picker`] | An agent, a profile, an MCP server |
//! | [`machines_picker`], [`setup_card`] | This machine and the others, and what is left before tasks can run on one |
//! | [`ssh_picker`], [`host_card`] | A machine to add over SSH; this machine as one that runs another Glint's agents |
//! | [`terminal_profiles`] | The shells a new terminal can run |
//! | [`locations_picker`] | One of several places in code |
//!
//! [`machines`], [`machine_setup`] and [`add_machine`] pick nothing: they are the known machines and what is asked of
//! one over SSH or the link, a task sent there and brought back included, what a machine lacks and installing it. They
//! block, so they are called off the main thread. [`account`] is what the pages say of an agent's account.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

// GPUI derive macros (`Action`, `IntoElement`) emit `gpui::` paths.
extern crate gpui_kit as gpui;

pub mod account;
pub mod add_machine;
pub mod agents_picker;
pub mod branches;
pub mod clone_picker;
pub mod formatter_picker;
pub mod host_card;
pub mod locale_picker;
pub mod locations_picker;
mod machine_parts;
pub mod machine_setup;
pub mod machines;
pub mod machines_picker;
pub mod mcp_picker;
pub mod popup;
pub mod profiles_picker;
pub mod setup_card;
pub mod snippet_picker;
pub mod ssh_picker;
pub mod status_picker;
pub mod terminal_profiles;
pub mod theme_picker;
pub mod workflow_picker;
