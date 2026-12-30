//! The smallest MCP server: one tool, `echo`, that answers with the text it is given. Spoken to
//! over standard input and output, a JSON-RPC message a line, as MCP's stdio transport is. The live
//! check (`examples/mcp_live.rs`) gives it to each agent.
//!
//! ```text
//! cargo build -p glint-agent --example mcp_echo
//! ```

use std::io::{BufRead as _, Write as _};

use serde_json::{Value, json};

pub fn main() {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        // A notification (no id) needs no answer.
        let Some(id) = message.get("id").cloned() else {
            continue;
        };
        let method = message.get("method").and_then(Value::as_str).unwrap_or("");
        let result = match method {
            "initialize" => json!({
                "protocolVersion": message["params"]["protocolVersion"]
                    .as_str()
                    .unwrap_or("2025-06-18"),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "echo", "version": "1.0.0"},
            }),
            "tools/list" => json!({"tools": [{
                "name": "echo",
                "description": "Answers with the text it is given.",
                "inputSchema": {
                    "type": "object",
                    "properties": {"text": {"type": "string", "description": "What to echo"}},
                    "required": ["text"],
                },
            }]}),
            "tools/call" => {
                let text = message["params"]["arguments"]["text"]
                    .as_str()
                    .unwrap_or_default();
                json!({"content": [{"type": "text", "text": format!("echo: {text}")}]})
            }
            "ping" => json!({}),
            _ => {
                let reply = json!({"jsonrpc": "2.0", "id": id,
                    "error": {"code": -32601, "message": format!("no method {method}")}});
                writeln!(stdout, "{reply}").ok();
                stdout.flush().ok();
                continue;
            }
        };
        let reply = json!({"jsonrpc": "2.0", "id": id, "result": result});
        writeln!(stdout, "{reply}").ok();
        stdout.flush().ok();
    }
}
