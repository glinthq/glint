//! What a backend read from its agent, as a change to the chat's [`crate::thread::Thread`].

use serde_json::Value;

use crate::protocol::Incoming;

/// What an item does to the thread.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Effect {
    Message(Incoming),
    /// The person said no to this tool call (its result reads "Declined").
    Denied(String),
    /// A tool call's input became known in full.
    Revise(String, Value),
    /// A tool call turned out to be another tool: its name and input.
    Retool(String, String, Value),
    /// A point in the agent's record that a new session can start from: after what was said so far
    /// (a Codex turn that ended, an ACP agent's cursor), or, with `before_message`, just before the
    /// person's next message.
    Point {
        at: String,
        before_message: bool,
    },
    /// The person's last message was sent into a running turn (a recorded Codex turn that
    /// took more than one).
    Joined,
}
