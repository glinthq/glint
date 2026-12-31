//! Glint's agent backend, without UI: drives a coding agent installed on the
//! machine — Claude Code's CLI over its stream-json protocol (what the Claude
//! Agent SDK speaks), OpenAI Codex's server over JSON-RPC, or an agent that
//! speaks the Agent Client Protocol (Cursor's) — and models the conversation
//! for a chat view to draw. Every agent fills the same model, so the view
//! knows no wire format.
//!
//! - [`agent`]: which agent a chat talks to.
//! - [`protocol`]: the wire messages, both ways.
//! - [`process`]: the `claude` child process, found and pumped off the UI thread.
//! - [`thread`]: the conversation as a list of entries, built from the messages.
//! - [`session`]: one chat (a thread and its process): send, stop, permissions,
//!   mode and model.
//! - [`mode`], [`models`]: how much a chat's agent may do without asking, and the models it
//!   offers.
//! - [`launch`]: what starts an agent's program, and why there is none to start.
//! - [`accounts`]: asking every signed-in account how much of its limits is left.
//! - [`queue`]: the person's messages sent while a turn runs, queued or steered into it.
//! - [`side`]: questions about a chat answered beside it, which it knows nothing of.
//! - [`skills`]: skills found on disk, whose text goes to an agent that does not know the command.
//! - [`tools`]: how a tool call reads ("Edited src/lib.rs +4 −2") and what it
//!   shows expanded.
//! - [`history`]: past sessions of a project, listed and loaded from disk.
//! - [`search`]: what chats say, as search reads it, found as typed, and kept in Glint's data
//!   folder.
//! - [`attachment`]: pictures, files and folders a message carries.
//! - [`checkpoint`]: Glint's snapshots of a chat's worktree at each message, put back when the chat
//!   goes back.
//! - [`children`]: chats an agent starts: the MCP server and tools, how much a child may do, what
//!   is told between the chats and what is still to be told.
//! - [`remote_chat`]: what is kept here of a chat whose agent runs on another machine.
//! - [`rewind`]: where an agent's new session starts when a chat goes back to a message or is
//!   forked, and why a message has no such point.
//! - [`auth`]: signing in from the IDE (`claude auth login`, run and watched).
//! - [`program_path`]: the `PATH` a CLI runs with (the login shell's, which an app
//!   started from the Dock lacks; in an untrusted folder without its relative entries).
//! - [`codex`]: Codex as the agent — its server, its items told in the chat's
//!   terms, its past threads.
//! - [`acp`]: agents that speak the Agent Client Protocol (Cursor's) — the
//!   session, its updates told in the chat's terms.
//! - [`fake`]: a scripted stand-in for the CLI, for tests and screenshots.
//! - [`mcp`]: MCP servers, one list handed to every agent.
//! - [`profile`]: several accounts of one agent, each with a config folder of its own.
//! - [`workflow`]: Claude Code's Workflow runs: their phases, agents and end.
//! - [`worktree`]: a chat that works in a git worktree of its own, and what its
//!   agent is told about it.
//!
//! It runs on macOS, Windows and Linux. What differs between them by
//! convention (where a CLI is installed, the command that installs it, how a
//! path or a `file://` address is written) is decided from a
//! [`glint_platform::Platform`] value, so each system's answer is tested on
//! any machine; `cfg` is left to the calls into the system itself.

#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

pub mod accounts;
pub mod acp;
pub mod agent;
mod amounts;
pub mod attachment;
pub mod auth;
pub mod checkpoint;
pub mod children;
pub mod codex;
mod effect;
pub mod fake;
pub mod goal;
pub mod handoff;
pub mod history;
pub mod http;
pub mod icons;
pub mod launch;
pub mod links;
pub mod main_chat;
pub mod mcp;
pub mod mode;
pub mod models;
pub mod one_shot;
mod paths;
pub mod process;
pub mod profile;
pub mod program_path;
pub mod protocol;
pub mod queue;
pub mod registry;
pub mod remote;
pub mod remote_chat;
pub mod rewind;
mod saved;
pub mod search;
pub mod session;
pub mod side;
pub mod skills;
pub mod switch;
#[cfg(test)]
mod test_chat;
#[cfg(test)]
mod test_server;
pub mod thread;
pub mod tools;
mod ultracode;
pub mod untrusted;
pub mod usage;
pub mod workflow;
pub mod worktree;
pub mod worktree_setup;

pub use agent::{Added, Agent};
pub use attachment::{Attachment, AttachmentKind, Image};
pub use goal::{CommandNote, Goal, GoalLine, GoalState};
pub use mode::PermissionMode;
pub use models::{
    EFFORT_LEVELS, ModelInfo, NoModel, SlashCommand, bare_model_id, claude_models, current_models,
    effort_label, more_models,
};
pub use process::Signal;
pub use profile::Profile;
pub use protocol::{Control, Decision, Incoming, PermissionRequest};
pub use queue::{FollowUp, Queued, Went};
pub use rewind::{FilesAnswer, FilesError, FindError, ForkPoint, Found, Plan, Rewound, WhyNot};
pub use session::{
    GoalClearing, QuestionWrite, Session, WrittenQuestion, choose_model, known_models, model_title,
};
pub use side::{NoSide, Side, SideFailure, SideQuestion, SideState};
pub use thread::{
    ChangeMark, Changed, Entry, EntryId, EntryKind, Level, Outdated, PendingPermission, Thread,
    ToolCall, ToolResult, ToolStatus, TurnSummary,
};
pub use ultracode::NoUltracode;
pub use workflow::{WorkflowAgentState, WorkflowRun, WorkflowState};
pub use worktree::ChatWorktree;
