//! One question to an ACP agent in a throwaway chat: the agent starts as a chat starts it, gets a
//! new session with no MCP servers and one prompt, and is ended once it answered. The text of its
//! message is the answer.
//!
//! The chat changes nothing: every permission the agent asks for is answered `cancelled`,
//! and Cursor is put in its `ask` mode, which only reads, when the agent offers it.

use std::io;
use std::path::Path;

use serde_json::{Value, json};

use super::AcpAgent;
use super::history::{Call, Ending};
use crate::paths;

/// The mode of Cursor's agent that answers questions and changes nothing.
const ASK_MODE: &str = "ask";

/// Asks `agent`, in `cwd`, `prompt`; `ending` may end the wait at any moment with its error
/// (a stop, a time limit). The answer is the text of the agent's message, as it sent it.
///
/// A refusal for want of a sign-in comes back as [`io::ErrorKind::PermissionDenied`], after
/// Cursor tried its stored sign-in.
pub fn ask(agent: &AcpAgent, cwd: &Path, prompt: &str, ending: Ending) -> io::Result<String> {
    // The folder as other programs name it (see [`paths::plain`]).
    let cwd = &paths::plain(cwd);
    let mut call = Call::open_ending(agent, cwd, Some(ending))?;
    let (session, _) =
        call.request_signed_in("session/new", json!({ "cwd": cwd, "mcpServers": [] }))?;
    let Some(id) = session.get("sessionId").and_then(Value::as_str) else {
        return Err(io::Error::other("the agent started no session"));
    };
    let id = id.to_string();
    let offers_ask = session
        .pointer("/modes/availableModes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|mode| mode.get("id").and_then(Value::as_str) == Some(ASK_MODE));
    if offers_ask {
        // Best effort: an agent that refuses still has every permission answered
        // `cancelled`.
        let set = call.request(
            "session/set_mode",
            json!({ "sessionId": id, "modeId": ASK_MODE }),
        );
        if let Err(error) = set
            && matches!(
                error.kind(),
                io::ErrorKind::Interrupted | io::ErrorKind::TimedOut
            )
        {
            return Err(error);
        }
    }
    let (result, updates) = call.request(
        "session/prompt",
        json!({ "sessionId": id, "prompt": [{ "type": "text", "text": prompt }] }),
    )?;
    if result.get("stopReason").and_then(Value::as_str) == Some("refusal") {
        return Err(io::Error::other("it refused"));
    }
    Ok(message_text(&updates))
}

/// The text of the agent's message in a turn's `session/update`s: its
/// `agent_message_chunk`s, joined.
fn message_text(updates: &[Value]) -> String {
    updates
        .iter()
        .filter(|update| {
            update.get("sessionUpdate").and_then(Value::as_str) == Some("agent_message_chunk")
        })
        .filter_map(|update| update.pointer("/content/text").and_then(Value::as_str))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_message_is_the_answer() {
        let updates = [
            json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "hmm"}}),
            json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Parser: "}}),
            json!({"sessionUpdate": "tool_call", "toolCallId": "t", "title": "Read"}),
            json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "read tabs"}}),
        ];
        assert_eq!(message_text(&updates), "Parser: read tabs");
    }
}
