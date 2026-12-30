//! # glint-agent-ui
//!
//! The agent chats in the window, and the changes they leave, over `glint-tools`' shared parts:
//!
//! - [`agent`]: a chat ([`agent::AgentView`]) and everything of one: its tool calls, queue, usage,
//!   worktree, pull request and checks, the chats it started, past chats, the project's main chat.
//! - [`changes`]: [`changes::ChangesTool`]: a branch against the one it left (`main → feature`, each a menu), its pull request, the files with their lines, a read-only diff of the selected one.
//!
//! The views say what the person asked for through typed events; the host acts on them. Work
//! (`glint-work-ui`) stands on this crate and is not named here.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

// GPUI derive macros (`IntoElement`, `Action`) emit `gpui::` paths.
extern crate gpui_kit as gpui;

pub mod agent;
pub mod changes;

use glint_tools::ToolCommand;
use gpui_kit::App;

/// Binds the default keys of the chat and of Changes. Call after `glint_git_ui::init`.
pub fn init(cx: &mut App) {
    let platform = glint_theme::platform(cx);
    cx.bind_keys(changes::key_bindings(platform));
    cx.bind_keys(agent::key_bindings(platform));
}

/// Every command of the chat and of Changes, with the key context to bind it in, as
/// [`glint_tools::commands`] lists the tools'.
pub fn commands() -> Vec<ToolCommand> {
    [
        (agent::command_actions(), agent::KEY_CONTEXT),
        (changes::command_actions(), changes::KEY_CONTEXT),
    ]
    .into_iter()
    .flat_map(|(actions, context)| {
        actions.into_iter().map(move |(id, action)| ToolCommand {
            id,
            action,
            context,
        })
    })
    .collect()
}
