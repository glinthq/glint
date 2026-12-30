//! # glint-extensions-ui
//!
//! Extensions as the app shows and uses them. Stands on `glint-base`; the window, the tabs and a
//! folder's host use it and are not named here.
//!
//! | Module | What it does |
//! |---|---|
//! | [`extensions_picker`], [`extensions_query`], [`extension_pick`] | The Extensions tool's list and its search, picking one |
//! | [`extensions_store`], [`store_install`], [`store_reviews`], [`extension_updates`] | Glint's store: its index, installs, reviews, updates |
//! | [`open_vsx`], [`mcp_registry`] | What Open VSX and the MCP Registry answered, kept for the app |
//! | [`connectors`], [`connector_words`], [`mcp_servers`], [`mcp_secrets`], [`mcp_form`] | MCP connectors, their secrets, and the form of one |
//! | [`dev_tools`] | The developer tools extensions bring |
//! | [`themes`], [`snippets`] | The color themes and snippets in use |

#![forbid(unsafe_code)]
#![warn(missing_docs)]

// GPUI derive macros (`Action`, `IntoElement`) emit `gpui::` paths.
extern crate gpui_kit as gpui;

pub mod connector_words;
pub mod connectors;
pub mod dev_tools;
pub mod extension_pick;
pub mod extension_updates;
pub mod extensions_picker;
pub mod extensions_query;
pub mod extensions_store;
pub mod mcp_form;
pub mod mcp_registry;
pub mod mcp_secrets;
pub mod mcp_servers;
pub mod open_vsx;
pub mod snippets;
pub mod store_install;
pub mod store_reviews;
pub mod themes;
