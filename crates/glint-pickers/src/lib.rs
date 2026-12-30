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
//! | [`add_machine`], [`link_picker`] | Another machine: adding one, pairing one by code |
//! | [`terminal_profiles`] | The shells a new terminal can run |
//! | [`locations_picker`] | One of several places in code |
//!
//! [`machines`] picks nothing: it is the known machines and what is asked of one over SSH or the link, a task sent
//! there and brought back included. It blocks, so it is called off the main thread; `add_machine` and Work use it.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

// GPUI derive macros (`Action`, `IntoElement`) emit `gpui::` paths.
extern crate gpui_kit as gpui;

pub mod add_machine;
pub mod agents_picker;
pub mod branches;
pub mod clone_picker;
pub mod formatter_picker;
pub mod link_picker;
pub mod locale_picker;
pub mod locations_picker;
pub mod machines;
pub mod mcp_picker;
pub mod popup;
pub mod profiles_picker;
pub mod snippet_picker;
pub mod status_picker;
pub mod terminal_profiles;
pub mod theme_picker;
pub mod workflow_picker;
