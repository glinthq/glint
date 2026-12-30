//! What the agents report about MCP servers, in one shape.
//!
//! Claude Code reports in its `init` event (`mcp_servers`) and in answer to `mcp_status`;
//! Codex in `mcpServer/startupStatus/updated` and `mcpServerStatus/list`. An ACP agent
//! reports nothing: a server given to it is [`State::Given`], and nothing claims more.

use serde_json::Value;

/// One server's state in one chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// Connected; its tools, when the agent listed them.
    Connected,
    /// The agent is still connecting ("pending", "starting").
    Starting,
    /// The server wants a sign-in.
    NeedsSignIn,
    /// The agent could not connect: its error.
    Failed(String),
    /// Off: in the list, for this chat, or in the agent.
    Off,
    /// Given to an agent that reports nothing (ACP).
    Given,
}

/// A tool of a server, as an agent listed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tool {
    /// The tool's name, as the server names it.
    pub name: String,
    /// What it does, when the server says.
    pub description: Option<String>,
}

/// Where an agent's own server comes from: Claude Code's scopes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Given by Glint (Claude Code's `dynamic`; any of Codex's that Glint gave).
    Glint,
    /// A claude.ai connector: "works in Claude Code chats only", no Import.
    ClaudeAi,
    /// The agent's own, with its scope as the agent names it (`user`, `local`, `plugin`,
    /// `project`), if it names one.
    Own(Option<String>),
}

/// One server as an agent reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerStatus {
    /// Its name, as the agent knows it.
    pub name: String,
    /// Its state.
    pub state: State,
    /// Glint's, or the agent's own.
    pub scope: Scope,
    /// Its tools; empty when the agent did not list them.
    pub tools: Vec<Tool>,
}

impl ServerStatus {
    /// The words the menu shows at the right: "Connected · 24 tools", "Starting…",
    /// "Needs sign-in", "Failed: …", "Off", "Given to Cursor".
    pub fn label(&self, agent: &str) -> String {
        match &self.state {
            State::Connected if self.tools.len() == 1 => "Connected · 1 tool".to_owned(),
            State::Connected if !self.tools.is_empty() => {
                format!("Connected · {} tools", self.tools.len())
            }
            State::Connected => "Connected".to_owned(),
            State::Starting => "Starting…".to_owned(),
            State::NeedsSignIn => "Needs sign-in".to_owned(),
            State::Failed(error) => format!("Failed: {error}"),
            State::Off => "Off".to_owned(),
            State::Given => format!("Given to {agent}"),
        }
    }
}

/// Claude Code's statuses: the `init` event's `mcp_servers` (`[{name, status}]`) or the
/// `mcp_status` reply's `mcpServers` (`[{name, status, error, scope, tools}]`). `glint`:
/// the names Glint gave, which are its own whatever scope the CLI says.
pub fn claude_code(servers: &Value, glint: &[String]) -> Vec<ServerStatus> {
    let Some(servers) = servers.as_array() else {
        return Vec::new();
    };
    servers
        .iter()
        .filter_map(|server| {
            let name = server.get("name")?.as_str()?.to_owned();
            let state = match server.get("status").and_then(Value::as_str) {
                Some("connected") => State::Connected,
                Some("pending") => State::Starting,
                Some("needs-auth") => State::NeedsSignIn,
                Some("disabled") => State::Off,
                Some("failed") => State::Failed(
                    server
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("could not connect")
                        .to_owned(),
                ),
                _ => State::Starting,
            };
            let scope_name = server.get("scope").and_then(Value::as_str);
            let scope = if glint.contains(&name) || scope_name == Some("dynamic") {
                Scope::Glint
            } else if scope_name == Some("claudeai") || name.starts_with("claude.ai ") {
                Scope::ClaudeAi
            } else {
                Scope::Own(scope_name.map(str::to_owned))
            };
            Some(ServerStatus {
                name,
                state,
                scope,
                tools: tools(server.get("tools")),
            })
        })
        .collect()
}

/// The tools of an array of `{name, description?}`, or an object of them by name.
fn tools(value: Option<&Value>) -> Vec<Tool> {
    let tool = |tool: &Value, key: Option<&str>| {
        Some(Tool {
            name: tool.get("name").and_then(Value::as_str).or(key)?.to_owned(),
            description: tool
                .get("description")
                .and_then(Value::as_str)
                .map(str::to_owned),
        })
    };
    match value {
        Some(Value::Array(items)) => items.iter().filter_map(|t| tool(t, None)).collect(),
        Some(Value::Object(items)) => items
            .iter()
            .filter_map(|(key, t)| tool(t, Some(key)))
            .collect(),
        _ => Vec::new(),
    }
}

/// Codex's `mcpServer/startupStatus/updated` params: `{name, status: starting | ready |
/// failed | cancelled, error, failureReason}`.
pub fn codex_startup(params: &Value, glint: &[String]) -> Option<ServerStatus> {
    let name = params.get("name")?.as_str()?.to_owned();
    let error = params.get("error").and_then(Value::as_str);
    let state = match params.get("status").and_then(Value::as_str) {
        Some("ready") => State::Connected,
        Some("starting") => State::Starting,
        Some("cancelled") => State::Off,
        Some("failed")
            if params.get("failureReason").and_then(Value::as_str)
                == Some("reauthenticationRequired") =>
        {
            State::NeedsSignIn
        }
        Some("failed") => State::Failed(error.unwrap_or("could not connect").to_owned()),
        _ => return None,
    };
    Some(ServerStatus {
        scope: codex_scope(&name, glint),
        name,
        state,
        tools: Vec::new(),
    })
}

/// Codex's `mcpServerStatus/list` result: `{data: [{name, runtimeStatus, authStatus,
/// tools: {name: {name, description}}}]}`.
pub fn codex_list(result: &Value, glint: &[String]) -> Vec<ServerStatus> {
    let Some(servers) = result.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    servers
        .iter()
        .filter_map(|server| {
            let name = server.get("name")?.as_str()?.to_owned();
            let auth = server.get("authStatus").and_then(Value::as_str);
            let state = match server.get("runtimeStatus").and_then(Value::as_str) {
                Some("connected") => State::Connected,
                Some("authenticationRequired") => State::NeedsSignIn,
                Some("failed") if auth == Some("notLoggedIn") => State::NeedsSignIn,
                Some("failed") => State::Failed(
                    server
                        .get("toolsError")
                        .and_then(Value::as_str)
                        .unwrap_or("could not connect")
                        .to_owned(),
                ),
                Some("disabled") | Some("cancelled") => State::Off,
                Some("starting") | Some("notStarted") => State::Starting,
                _ if auth == Some("notLoggedIn") => State::NeedsSignIn,
                _ => State::Starting,
            };
            Some(ServerStatus {
                scope: codex_scope(&name, glint),
                name,
                state,
                tools: tools(server.get("tools")),
            })
        })
        .collect()
}

fn codex_scope(name: &str, glint: &[String]) -> Scope {
    if glint.iter().any(|given| given == name) {
        Scope::Glint
    } else {
        Scope::Own(None)
    }
}

/// The statuses of servers given to an agent that reports nothing (ACP): each
/// [`State::Given`].
pub fn given(names: &[String]) -> Vec<ServerStatus> {
    names
        .iter()
        .map(|name| ServerStatus {
            name: name.clone(),
            state: State::Given,
            scope: Scope::Glint,
            tools: Vec::new(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Claude Code's `init.mcp_servers` and `mcp_status` replies.
    #[test]
    fn claude_code_statuses() {
        let glint = vec!["linear".to_owned(), "echo".to_owned()];
        let init = json!([
            { "name": "linear", "status": "needs-auth" },
            { "name": "echo", "status": "pending" },
            { "name": "mydb", "status": "connected" },
        ]);
        let read = claude_code(&init, &glint);
        assert_eq!(read[0].state, State::NeedsSignIn);
        assert_eq!(read[0].scope, Scope::Glint);
        assert_eq!(read[1].state, State::Starting);
        assert_eq!(read[1].label("Claude Code"), "Starting…");
        assert_eq!(read[2].scope, Scope::Own(None));

        let reply = json!([
            { "name": "echo", "status": "connected", "scope": "dynamic",
              "tools": [{ "name": "echo", "description": "Says it back" }, { "name": "add" }] },
            { "name": "mydb", "status": "failed", "error": "spawn ENOENT", "scope": "user" },
            { "name": "claude.ai Linear", "status": "connected", "scope": "claudeai" },
            { "name": "proj", "status": "disabled", "scope": "local" },
            { "name": "plug", "status": "connected", "scope": "plugin", "tools": [{ "name": "one" }] },
        ]);
        let read = claude_code(&reply, &glint);
        assert_eq!(read[0].state, State::Connected);
        assert_eq!(read[0].scope, Scope::Glint);
        assert_eq!(
            read[0].tools,
            [
                Tool {
                    name: "echo".into(),
                    description: Some("Says it back".into())
                },
                Tool {
                    name: "add".into(),
                    description: None
                },
            ]
        );
        assert_eq!(read[0].label("Claude Code"), "Connected · 2 tools");
        assert_eq!(read[1].state, State::Failed("spawn ENOENT".into()));
        assert_eq!(read[1].label("Claude Code"), "Failed: spawn ENOENT");
        assert_eq!(read[1].scope, Scope::Own(Some("user".into())));
        assert_eq!(
            read[2].scope,
            Scope::ClaudeAi,
            "a claude.ai connector, marked"
        );
        assert_eq!(read[3].state, State::Off);
        assert_eq!(read[4].label("Claude Code"), "Connected · 1 tool");
        assert_eq!(read[4].scope, Scope::Own(Some("plugin".into())));
    }

    #[test]
    fn codex_statuses() {
        let glint = vec!["echo".to_owned()];
        let started =
            codex_startup(&json!({ "name": "echo", "status": "ready" }), &glint).expect("read");
        assert_eq!(
            (started.state, started.scope),
            (State::Connected, Scope::Glint)
        );
        let auth = codex_startup(
            &json!({ "name": "linear", "status": "failed", "failureReason": "reauthenticationRequired" }),
            &glint,
        )
        .expect("read");
        assert_eq!(auth.state, State::NeedsSignIn);
        assert_eq!(auth.scope, Scope::Own(None));
        let failed = codex_startup(
            &json!({ "name": "x", "status": "failed", "error": "boom" }),
            &glint,
        );
        assert_eq!(failed.map(|s| s.state), Some(State::Failed("boom".into())));

        let list = json!({ "data": [
            { "name": "echo", "runtimeStatus": "connected", "authStatus": "unsupported",
              "tools": { "echo": { "name": "echo", "description": "Says it back", "inputSchema": {} } } },
            { "name": "figma", "runtimeStatus": null, "authStatus": "notLoggedIn", "tools": {} },
            { "name": "off", "runtimeStatus": "disabled", "authStatus": "unknown", "tools": {} },
        ], "nextCursor": null });
        let read = codex_list(&list, &glint);
        assert_eq!(read[0].label("Codex"), "Connected · 1 tool");
        assert_eq!(
            read[0].tools[0].description.as_deref(),
            Some("Says it back")
        );
        assert_eq!(read[1].state, State::NeedsSignIn);
        assert_eq!(read[2].state, State::Off);
    }
}
