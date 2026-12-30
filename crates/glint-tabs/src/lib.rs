//! # glint-tabs
//!
//! What a tab shows. Each kind is a `glint_base::item::TabItem`; the window puts them into its
//! panes and is not named here. Stands on `glint-base`, `glint-extensions-ui`, `glint-pickers` and
//! `glint-project-host`.
//!
//! | Module | What it does |
//! |---|---|
//! | [`items`] | The contents of tabs: editors, comparisons, tools, terminals, media, extensions, release notes |
//! | [`chats`], [`main_chat`] | The Chats list, and every project's main chat |
//! | [`preview`] | The dev servers of a chat's folder |
//! | [`working_agents`] | The question before quitting while agents work |

#![forbid(unsafe_code)]
#![warn(missing_docs)]

// GPUI derive macros (`Action`, `IntoElement`) emit `gpui::` paths.
extern crate gpui_kit as gpui;

pub mod chats;
pub mod items;
pub mod main_chat;
pub mod preview;
pub mod working_agents;
