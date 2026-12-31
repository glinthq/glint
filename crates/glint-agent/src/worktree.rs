//! A chat that works in a git worktree of its own: a separate checkout of the project on a branch,
//! so several agents can work at once without touching each other's files or the person's.
//!
//! Every agent is given the worktree as its folder (Claude Code's process directory, the
//! `cwd` of Codex's threads and turns, the `cwd` of ACP's sessions). The agents that already
//! take Glint's instructions, Claude Code (`--append-system-prompt`) and Codex
//! (`developerInstructions`), are also told where they are ([`instructions`]). Glint gives
//! Cursor and other ACP agents no instructions, so for them the folder is what keeps them in.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::links::FILE_LINKS;

/// The worktree a chat works in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatWorktree {
    /// The chat's folder in the worktree (the worktree, or the project's subfolder in it).
    #[serde(with = "crate::saved::path")]
    pub path: PathBuf,
    /// The worktree's branch (`glint/fix-the-caret-blink`).
    pub branch: String,
}

impl ChatWorktree {
    /// What the agent is told about it.
    pub fn line(&self) -> String {
        format!(
            "You are working in a git worktree at {}, on the branch {}. Change files only inside it.",
            self.path.display(),
            self.branch
        )
    }
}

/// What an agent that takes Glint's instructions is told at the start of a chat, on top of
/// its own: how to write file links, and the worktree when the chat works in one.
pub fn instructions(worktree: Option<&ChatWorktree>) -> String {
    match worktree {
        Some(worktree) => format!("{FILE_LINKS}\n\n{}", worktree.line()),
        None => FILE_LINKS.to_owned(),
    }
}
