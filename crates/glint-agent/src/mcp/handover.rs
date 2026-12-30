//! Glint's list in each agent's own form, and what is not given and why.
//!
//! Each chat gives its agent the servers that are on for it, every variable resolved
//! ([`super::resolve`]), and what they run found. Secrets travel only over the agent's
//! stdin: every form here is sent as a message, never as an argument of the agent.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::{McpServer, Origin, Transport};

/// The servers of one chat: `yours` with the project's allowed ones over them (a project
/// server takes the place of yours of the same name, as in Claude Code and Cursor), less
/// those switched off for the chat. Yours come first, in their order, then the project's
/// new ones.
pub fn chat_servers(
    yours: &[McpServer],
    project_allowed: &[McpServer],
    off_for_chat: &[String],
) -> Vec<McpServer> {
    let mut out: Vec<McpServer> = yours
        .iter()
        .map(|server| {
            project_allowed
                .iter()
                .find(|project| project.name == server.name)
                .unwrap_or(server)
                .clone()
        })
        .collect();
    for project in project_allowed {
        if !out.iter().any(|server| server.name == project.name) {
            out.push(project.clone());
        }
    }
    out.retain(|server| !off_for_chat.contains(&server.name));
    out
}

/// What the person changes of a connector's server: the partial entry of the same name in
/// `glint.mcp.servers`. The server itself stays in the extension.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changes {
    /// `false`: the server goes to no agent and shows as off.
    pub enabled: bool,
    /// Tools switched off.
    pub disabled_tools: Vec<String>,
    /// Variables set over the server's own (a setting's value, `${secret:…}` for a secret).
    pub env: BTreeMap<String, String>,
    /// Headers set over the server's own (a token's, a setting's).
    pub headers: BTreeMap<String, String>,
    /// How it is signed in to, when the person chose (a token over OAuth).
    pub sign_in: Option<super::SignIn>,
}

impl Default for Changes {
    fn default() -> Self {
        Changes {
            enabled: true,
            disabled_tools: Vec::new(),
            env: BTreeMap::new(),
            headers: BTreeMap::new(),
            sign_in: None,
        }
    }
}

impl Changes {
    /// `server` with these changes over it.
    pub fn over(&self, server: &McpServer) -> McpServer {
        let mut out = server.clone();
        out.env.extend(self.env.clone());
        out.headers.extend(self.headers.clone());
        if self.sign_in.is_some() {
            out.sign_in = self.sign_in;
        }
        for tool in &self.disabled_tools {
            if !out.disabled_tools.contains(tool) {
                out.disabled_tools.push(tool.clone());
            }
        }
        out
    }
}

/// The person's list with the store's servers joined.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Joined {
    /// The servers that go to the agents: yours, then the store's, each with the person's
    /// changes over it.
    pub on: Vec<McpServer>,
    /// The store's servers the person switched off, changes over them: shown as off.
    pub off: Vec<McpServer>,
    /// Changes no installed connector takes: "linear: no installed connector gives this
    /// server", a quiet note in the settings' problems.
    pub problems: Vec<super::Problem>,
}

/// Joins `store` (the servers of installed, enabled connectors, origin
/// [`Origin::Store`]) to `yours` (the person's whole servers that are on). `changes` are
/// the person's partial entries by name, each merged over the store's server of its name;
/// one with no such server is left out with its note. A whole entry of yours with a store
/// server's name takes its place, as a project's takes the place of yours.
pub fn join_store(
    yours: &[McpServer],
    yours_off: &[String],
    store: &[McpServer],
    changes: &BTreeMap<String, Changes>,
) -> Joined {
    let mut joined = Joined {
        on: yours.to_vec(),
        ..Joined::default()
    };
    for server in store {
        if yours.iter().any(|mine| mine.name == server.name) || yours_off.contains(&server.name) {
            continue;
        }
        match changes.get(&server.name) {
            Some(change) if !change.enabled => joined.off.push(change.over(server)),
            Some(change) => joined.on.push(change.over(server)),
            None => joined.on.push(server.clone()),
        }
    }
    for name in changes.keys() {
        if !store.iter().any(|server| server.name == *name) {
            joined.problems.push(super::Problem::new(
                name,
                format!("{name}: no installed connector gives this server"),
            ));
        }
    }
    joined
}

/// The server of `yours` an allowed project server replaces, if one has its name: the
/// project card's "Replaces your github (https://api.githubcopilot.com/mcp/)".
pub fn replaced<'a>(project: &McpServer, yours: &'a [McpServer]) -> Option<&'a McpServer> {
    (project.origin == Origin::Project)
        .then(|| yours.iter().find(|server| server.name == project.name))
        .flatten()
}

/// The agent a chat hands its servers to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentKind {
    /// Claude Code's CLI.
    ClaudeCode,
    /// Codex's app-server.
    Codex,
    /// An agent over ACP (Cursor's too): its name, and the remote transports its
    /// `agentCapabilities.mcpCapabilities` allow.
    Acp {
        /// The agent's name, as the chat shows it.
        name: String,
        /// `mcpCapabilities.http`.
        http: bool,
        /// `mcpCapabilities.sse`.
        sse: bool,
    },
}

/// A server not given to the agent, and why, in the menu's and the window's words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotGiven {
    /// The server's name.
    pub server: String,
    /// Why: "Needs Node.js", "Codex does not take SSE servers", ….
    pub reason: String,
    /// The runtime it needs, when that is why: the card's Install Guide.
    pub needs: Option<Runtime>,
}

/// A program a local server is run by that is often missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Runtime {
    /// `npx`.
    Node,
    /// `uvx`.
    Uv,
    /// `docker`.
    Docker,
}

impl Runtime {
    /// The runtime of a server run by `command`, if it is one of these.
    pub fn of(command: &str) -> Option<Runtime> {
        let program = Path::new(command)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(command);
        match program {
            "npx" => Some(Runtime::Node),
            "uvx" => Some(Runtime::Uv),
            "docker" => Some(Runtime::Docker),
            _ => None,
        }
    }

    /// "Needs Node.js", "Needs uv", "Needs Docker".
    pub fn needs(self) -> &'static str {
        match self {
            Runtime::Node => "Needs Node.js",
            Runtime::Uv => "Needs uv",
            Runtime::Docker => "Needs Docker",
        }
    }
}

/// What a chat's agent is given.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Given {
    /// The servers given, a local one's `command` as found where the agent needs a path.
    pub servers: Vec<McpServer>,
    /// The others, each with why.
    pub not_given: Vec<NotGiven>,
}

/// Which of `servers` (resolved) `agent` is given, and why the others are not. `find`
/// finds a program as Glint finds programs (the login shell's `PATH`).
pub fn hand_over(
    servers: &[McpServer],
    agent: &AgentKind,
    find: &dyn Fn(&str) -> Option<PathBuf>,
) -> Given {
    let mut given = Given::default();
    for server in servers {
        let mut server = server.clone();
        let refuse = |reason: String, needs| NotGiven {
            server: server.name.clone(),
            reason,
            needs,
        };
        match (server.transport, agent) {
            (Transport::Stdio, _) => {
                let command = server.command.clone().unwrap_or_default();
                let found = find(&command);
                if found.is_none()
                    && let Some(runtime) = Runtime::of(&command)
                {
                    given
                        .not_given
                        .push(refuse(runtime.needs().to_owned(), Some(runtime)));
                    continue;
                }
                if let AgentKind::Acp { .. } = agent {
                    // ACP takes an absolute path.
                    match found {
                        Some(path) => server.command = Some(path.to_string_lossy().into_owned()),
                        None => {
                            given
                                .not_given
                                .push(refuse(format!("{command} was not found"), None));
                            continue;
                        }
                    }
                }
            }
            (Transport::Sse, AgentKind::Codex) => {
                given
                    .not_given
                    .push(refuse("Codex does not take SSE servers".to_owned(), None));
                continue;
            }
            (Transport::Http, AgentKind::Acp { name, http, sse })
            | (Transport::Sse, AgentKind::Acp { name, sse, http }) => {
                let takes = if server.transport == Transport::Http {
                    *http
                } else {
                    *sse
                };
                if !takes {
                    let reason = refusal(name, server.transport, *http, *sse);
                    given.not_given.push(refuse(reason, None));
                    continue;
                }
            }
            _ => {}
        }
        given.servers.push(server);
    }
    given
}

/// Why an ACP agent named `name` that takes remote servers over `http` and `sse` as
/// its `mcpCapabilities` say does not take a server over `transport`.
pub fn refusal(name: &str, transport: Transport, http: bool, sse: bool) -> String {
    match transport {
        _ if !http && !sse => format!("{name} does not take remote servers"),
        Transport::Sse => format!("{name} does not take SSE servers"),
        _ => format!("{name} does not take HTTP servers"),
    }
}

/// Glint's own sign-ins a chat hands over.
#[derive(Clone, PartialEq, Eq)]
pub struct SignIns {
    /// Glint's program, which `--mcp-header` runs as a header helper; `None` when it
    /// cannot be named (the header goes as a value then).
    pub program: Option<String>,
    /// The `Authorization` value of each server Glint is signed in to, by canonical
    /// address ([`super::oauth::canonical_url`]).
    pub headers: BTreeMap<String, String>,
    /// How the helper's command is quoted for the CLI's shell.
    pub platform: glint_platform::Platform,
}

// Written by hand: the headers are bearer tokens.
impl std::fmt::Debug for SignIns {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignIns")
            .field("program", &self.program)
            .field("signed_in", &self.headers.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl Default for SignIns {
    fn default() -> Self {
        SignIns {
            program: None,
            headers: BTreeMap::new(),
            platform: glint_platform::Platform::native(),
        }
    }
}

impl SignIns {
    /// Whether Glint is signed in to the server at `url`.
    pub fn signed_in(&self, url: &str) -> bool {
        super::oauth::canonical_url(url).is_some_and(|key| self.headers.contains_key(&key))
    }
}

/// Whether `server` carries a token of its own (Use a Token…, an `Authorization`
/// header): a token wins over a sign-in.
pub fn has_token(server: &McpServer) -> bool {
    server.sign_in == Some(super::SignIn::Token)
        || server
            .headers
            .keys()
            .any(|name| name.eq_ignore_ascii_case("authorization"))
}

/// The command Claude Code and Codex run, through their shell, for a server's header:
/// `'<glint>' --mcp-header '<address>'`, quoted for `platform`'s shell.
pub fn helper_command(
    program: &str,
    canonical: &str,
    platform: glint_platform::Platform,
) -> String {
    let quote = |text: &str| {
        if platform.is_windows() {
            format!("\"{}\"", text.replace('"', ""))
        } else {
            format!("'{}'", text.replace('\'', "'\\''"))
        }
    };
    format!("{} --mcp-header {}", quote(program), quote(canonical))
}

/// `servers` (as [`hand_over`] gave them) with Glint's sign-ins: a remote server Glint is
/// signed in to, without a token of its own, gets the header helper for Claude Code and
/// Codex, and the header's value for an ACP agent (or when Glint's program is unknown).
pub fn with_sign_ins(
    servers: Vec<McpServer>,
    agent: &AgentKind,
    sign_ins: &SignIns,
) -> Vec<McpServer> {
    servers
        .into_iter()
        .map(|mut server| {
            if !server.transport.is_remote() || has_token(&server) {
                return server;
            }
            let Some(canonical) = server.url.as_deref().and_then(super::oauth::canonical_url)
            else {
                return server;
            };
            let Some(header) = sign_ins.headers.get(&canonical) else {
                return server;
            };
            match (agent, &sign_ins.program) {
                (AgentKind::ClaudeCode | AgentKind::Codex, Some(program)) => {
                    server.headers_helper =
                        Some(helper_command(program, &canonical, sign_ins.platform));
                }
                _ => {
                    server
                        .headers
                        .insert("Authorization".to_owned(), header.clone());
                }
            }
            server
        })
        .collect()
}

/// Claude Code's `mcp_set_servers` `servers`: `{name: {"type":"stdio", command, args,
/// env}}` (`args` always, `[]` when empty: 2.1.332 fails without it) or `{"type":"http" |
/// "sse", url, headers}`, with `headersHelper` for a server Glint is signed in to.
pub fn claude_code_servers(servers: &[McpServer]) -> Value {
    let mut out = Map::new();
    for server in servers {
        let entry = match server.transport {
            Transport::Stdio => json!({
                "type": "stdio",
                "command": server.command.clone().unwrap_or_default(),
                "args": server.args,
                "env": server.env,
            }),
            Transport::Http | Transport::Sse => {
                let mut entry = json!({
                    "type": if server.transport == Transport::Http { "http" } else { "sse" },
                    "url": server.url.clone().unwrap_or_default(),
                    "headers": server.headers,
                });
                if let Some(helper) = &server.headers_helper {
                    entry["headersHelper"] = json!(helper);
                }
                entry
            }
        };
        out.insert(server.name.clone(), entry);
    }
    Value::Object(out)
}

/// Claude Code's deny rules for the tools switched off: `mcp__<name>__<tool>`.
pub fn claude_code_deny_rules(servers: &[McpServer]) -> Vec<String> {
    servers
        .iter()
        .flat_map(|server| {
            server
                .disabled_tools
                .iter()
                .map(move |tool| format!("mcp__{}__{tool}", server.name))
        })
        .collect()
}

/// Claude Code's allow rules for the servers whose tools run without asking: Glint's own,
/// `mcp__<name>__*`.
pub fn claude_code_allow_rules(servers: &[McpServer]) -> Vec<String> {
    servers
        .iter()
        .filter(|server| server.origin == Origin::Glint)
        .map(|server| format!("mcp__{}__*", server.name))
        .collect()
}

/// Codex's thread `config`: one key per server, `"mcp_servers.<name>"`, since a whole `mcp_servers`
/// table would replace the person's own. Local: `{command, args, env}`; remote (`http` only):
/// `{url, http_headers}`, with `http_headers_helper` (one command line, run through Codex's shell)
/// for a server Glint is signed in to; with `disabled_tools`. Glint's own server says that its
/// tools run without asking.
pub fn codex_config(servers: &[McpServer]) -> Map<String, Value> {
    let mut out = Map::new();
    for server in servers {
        let mut entry = match server.transport {
            Transport::Stdio => json!({
                "command": server.command.clone().unwrap_or_default(),
                "args": server.args,
                "env": server.env,
            }),
            Transport::Http => {
                let mut entry = json!({
                    "url": server.url.clone().unwrap_or_default(),
                    "http_headers": server.headers,
                });
                if let Some(helper) = &server.headers_helper {
                    entry["http_headers_helper"] = json!(helper);
                }
                entry
            }
            // Not given: `hand_over` says why.
            Transport::Sse => continue,
        };
        if !server.disabled_tools.is_empty() {
            entry["disabled_tools"] = json!(server.disabled_tools);
        }
        if server.origin == Origin::Glint {
            entry["default_tools_approval_mode"] = json!("approve");
        }
        out.insert(format!("mcp_servers.{}", server.name), entry);
    }
    out
}

/// ACP's `mcpServers`: `{name, command, args, env: [{name, value}]}` for a local server
/// (its `command` an absolute path, as [`hand_over`] found it), `{type, name, url,
/// headers: [{name, value}]}` for a remote one.
pub fn acp_servers(servers: &[McpServer]) -> Value {
    let pairs = |map: &BTreeMap<String, String>| -> Vec<Value> {
        map.iter()
            .map(|(name, value)| json!({ "name": name, "value": value }))
            .collect()
    };
    Value::Array(
        servers
            .iter()
            .map(|server| match server.transport {
                Transport::Stdio => json!({
                    "name": server.name,
                    "command": server.command.clone().unwrap_or_default(),
                    "args": server.args,
                    "env": pairs(&server.env),
                }),
                Transport::Http | Transport::Sse => json!({
                    "type": if server.transport == Transport::Http { "http" } else { "sse" },
                    "name": server.name,
                    "url": server.url.clone().unwrap_or_default(),
                    "headers": pairs(&server.headers),
                }),
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only Glint's own server's tools run without asking, each agent told in its own way; its
    /// token goes in the environment, never in an argument.
    #[test]
    fn glints_own_server_runs_unasked() {
        let glint = McpServer {
            origin: Origin::Glint,
            env: BTreeMap::from([("GLINT_CHATS_TOKEN".to_owned(), "secret".to_owned())]),
            ..McpServer::local("glint", "/Applications/Glint", &["--mcp-chats"])
        };
        let others = [Origin::Yours, Origin::Project, Origin::Store].map(|origin| McpServer {
            origin,
            ..McpServer::local(&format!("{origin:?}"), "/bin/files", &[])
        });
        let mut servers = others.to_vec();
        servers.push(glint);

        assert_eq!(claude_code_allow_rules(&servers), ["mcp__glint__*"]);
        assert_eq!(
            claude_code_servers(&servers)["glint"]["args"],
            json!(["--mcp-chats"])
        );

        let codex = codex_config(&servers);
        assert_eq!(
            codex["mcp_servers.glint"],
            json!({
                "command": "/Applications/Glint",
                "args": ["--mcp-chats"],
                "env": { "GLINT_CHATS_TOKEN": "secret" },
                "default_tools_approval_mode": "approve",
            })
        );
        for other in &others {
            let entry = &codex[&format!("mcp_servers.{}", other.name)];
            assert!(
                entry.get("default_tools_approval_mode").is_none(),
                "{entry}"
            );
        }

        let acp = acp_servers(&servers);
        assert_eq!(
            acp[3],
            json!({
                "name": "glint",
                "command": "/Applications/Glint",
                "args": ["--mcp-chats"],
                "env": [{ "name": "GLINT_CHATS_TOKEN", "value": "secret" }],
            })
        );
    }

    /// A signed-in server goes to Claude Code with `headersHelper`, to Codex with
    /// `http_headers_helper`, to an ACP agent with the header's value; a token entry still wins.
    #[test]
    fn signed_in_server_for_each_agent() {
        let linear = McpServer {
            sign_in: Some(super::super::SignIn::Oauth),
            ..McpServer::remote("linear", Transport::Http, "https://MCP.linear.app/mcp/")
        };
        let token = McpServer {
            sign_in: Some(super::super::SignIn::Token),
            headers: BTreeMap::from([("Authorization".to_owned(), "Bearer pasted".to_owned())]),
            ..McpServer::remote("sentry", Transport::Http, "https://mcp.sentry.dev/mcp")
        };
        let local = McpServer::local("files", "/bin/files", &[]);
        let sign_ins = SignIns {
            program: Some("/Applications/Glint.app/Contents/MacOS/Glint".to_owned()),
            headers: BTreeMap::from([
                (
                    "https://mcp.linear.app/mcp".to_owned(),
                    "Bearer glint".to_owned(),
                ),
                (
                    "https://mcp.sentry.dev/mcp".to_owned(),
                    "Bearer glint-sentry".to_owned(),
                ),
            ]),
            platform: glint_platform::Platform::Mac,
        };
        let servers = vec![linear, token, local];
        let helper = "'/Applications/Glint.app/Contents/MacOS/Glint' --mcp-header 'https://mcp.linear.app/mcp'";

        let claude = with_sign_ins(servers.clone(), &AgentKind::ClaudeCode, &sign_ins);
        let value = claude_code_servers(&claude);
        assert_eq!(value["linear"]["headersHelper"], helper);
        assert_eq!(value["linear"]["headers"], json!({}));
        assert_eq!(value["sentry"]["headers"]["Authorization"], "Bearer pasted");
        assert!(value["sentry"].get("headersHelper").is_none());
        assert!(value["files"].get("headersHelper").is_none());

        let codex = codex_config(&with_sign_ins(
            servers.clone(),
            &AgentKind::Codex,
            &sign_ins,
        ));
        assert_eq!(codex["mcp_servers.linear"]["http_headers_helper"], helper);
        assert!(
            codex["mcp_servers.sentry"]
                .get("http_headers_helper")
                .is_none()
        );
        assert_eq!(
            codex["mcp_servers.sentry"]["http_headers"]["Authorization"],
            "Bearer pasted"
        );

        let cursor = AgentKind::Acp {
            name: "Cursor".to_owned(),
            http: true,
            sse: true,
        };
        let acp = acp_servers(&with_sign_ins(servers.clone(), &cursor, &sign_ins));
        let headers = |name: &str| {
            acp.as_array()
                .and_then(|list| list.iter().find(|s| s["name"] == name))
                .map(|s| s["headers"].clone())
        };
        assert_eq!(
            headers("linear"),
            Some(json!([{ "name": "Authorization", "value": "Bearer glint" }]))
        );
        assert_eq!(
            headers("sentry"),
            Some(json!([{ "name": "Authorization", "value": "Bearer pasted" }]))
        );

        // Not signed in: the servers go as they are.
        let none = with_sign_ins(servers.clone(), &AgentKind::ClaudeCode, &SignIns::default());
        assert_eq!(none, servers);
        // Windows quotes for cmd.
        assert_eq!(
            helper_command(
                r"C:\Glint\Glint.exe",
                "https://a",
                glint_platform::Platform::Windows
            ),
            r#""C:\Glint\Glint.exe" --mcp-header "https://a""#
        );
        assert_eq!(
            helper_command(
                "/opt/it's/glint",
                "https://a",
                glint_platform::Platform::Linux
            ),
            r"'/opt/it'\''s/glint' --mcp-header 'https://a'"
        );
    }

    fn found(names: &[&'static str]) -> impl Fn(&str) -> Option<PathBuf> {
        move |name: &str| {
            names
                .contains(&name)
                .then(|| PathBuf::from(format!("/usr/local/bin/{name}")))
        }
    }

    /// An installed connector's servers join the list as From the store; the person's partial entry
    /// of the same name merges over them; one with no connector is left out with its note; a
    /// connector that is not given (disabled, uninstalled) gives nothing.
    #[test]
    fn servers_from_extensions() {
        let mine = McpServer::local("mine", "/opt/mine", &[]);
        let store = |name: &str, url: &str| McpServer {
            origin: Origin::Store,
            sign_in: Some(super::super::SignIn::Oauth),
            ..McpServer::remote(name, Transport::Http, url)
        };
        let linear = store("linear", "https://mcp.linear.app/mcp");
        let sentry = store("sentry", "https://mcp.sentry.dev/mcp");
        let playwright = McpServer {
            origin: Origin::Store,
            env: BTreeMap::from([("BROWSER".to_owned(), "chromium".to_owned())]),
            ..McpServer::local("playwright", "npx", &["-y", "@playwright/mcp@0.0.70"])
        };

        // Nothing changed: yours first, then the store's as they are.
        let joined = join_store(
            std::slice::from_ref(&mine),
            &[],
            &[linear.clone(), playwright.clone()],
            &BTreeMap::new(),
        );
        assert_eq!(
            joined.on,
            [mine.clone(), linear.clone(), playwright.clone()]
        );
        assert!(joined.off.is_empty() && joined.problems.is_empty());
        assert_eq!(joined.on[1].origin, Origin::Store);

        // The person's changes merge over the connector's server.
        let changes = BTreeMap::from([
            (
                "linear".to_owned(),
                Changes {
                    headers: BTreeMap::from([(
                        "Authorization".to_owned(),
                        "Bearer ${secret:token}".to_owned(),
                    )]),
                    sign_in: Some(super::super::SignIn::Token),
                    disabled_tools: vec!["delete_issue".to_owned()],
                    ..Changes::default()
                },
            ),
            (
                "playwright".to_owned(),
                Changes {
                    env: BTreeMap::from([("BROWSER".to_owned(), "firefox".to_owned())]),
                    ..Changes::default()
                },
            ),
            (
                "sentry".to_owned(),
                Changes {
                    enabled: false,
                    ..Changes::default()
                },
            ),
            ("gone".to_owned(), Changes::default()),
        ]);
        let joined = join_store(
            std::slice::from_ref(&mine),
            &[],
            &[linear.clone(), sentry, playwright],
            &changes,
        );
        let names: Vec<_> = joined.on.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["mine", "linear", "playwright"]);
        let linear_on = &joined.on[1];
        assert_eq!(linear_on.url.as_deref(), Some("https://mcp.linear.app/mcp"));
        assert_eq!(linear_on.headers["Authorization"], "Bearer ${secret:token}");
        assert_eq!(linear_on.sign_in, Some(super::super::SignIn::Token));
        assert_eq!(linear_on.disabled_tools, ["delete_issue"]);
        assert_eq!(joined.on[2].env["BROWSER"], "firefox");
        assert_eq!(joined.on[2].command.as_deref(), Some("npx"));
        assert_eq!(
            joined
                .off
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            ["sentry"],
            "switched off: shown, given to no agent"
        );
        assert_eq!(joined.problems.len(), 1);
        assert_eq!(joined.problems[0].server, "gone");
        assert_eq!(
            joined.problems[0].message,
            "gone: no installed connector gives this server"
        );

        // A whole entry of yours with a connector's name takes its place.
        let my_linear = McpServer::remote("linear", Transport::Http, "https://example.com/mcp");
        let joined = join_store(
            std::slice::from_ref(&my_linear),
            &[],
            std::slice::from_ref(&linear),
            &BTreeMap::new(),
        );
        assert_eq!(joined.on, [my_linear]);

        // Disabled or uninstalled: the app gives no store servers, and the changes kept
        // are only noted.
        let joined = join_store(std::slice::from_ref(&mine), &[], &[], &changes);
        assert_eq!(joined.on, [mine]);
        assert_eq!(joined.problems.len(), 4);
    }

    /// An allowed project server takes the place of yours of the same name, in that project's chats
    /// only.
    #[test]
    fn the_project_comes_first_once_allowed() {
        let yours = vec![
            McpServer::remote(
                "github",
                Transport::Http,
                "https://api.githubcopilot.com/mcp/",
            ),
            McpServer::local("playwright", "npx", &["@playwright/mcp"]),
        ];
        let mut project_github = McpServer::local("github", "node", &["scripts/gh-mcp.js"]);
        project_github.origin = Origin::Project;
        let mut sentry = McpServer::remote("sentry", Transport::Http, "https://mcp.sentry.dev/mcp");
        sentry.origin = Origin::Project;
        let allowed = vec![project_github.clone(), sentry.clone()];

        let in_project = chat_servers(&yours, &allowed, &[]);
        assert_eq!(
            in_project
                .iter()
                .map(|s| (s.name.as_str(), s.origin))
                .collect::<Vec<_>>(),
            [
                ("github", Origin::Project),
                ("playwright", Origin::Yours),
                ("sentry", Origin::Project),
            ]
        );
        assert_eq!(
            replaced(&project_github, &yours),
            Some(&yours[0]),
            "the card says what it replaces"
        );
        assert_eq!(replaced(&sentry, &yours), None);

        // Another project (nothing allowed there) keeps yours.
        let elsewhere = chat_servers(&yours, &[], &[]);
        assert_eq!(elsewhere, yours);

        // Switched off for the chat.
        let off = chat_servers(&yours, &allowed, &["github".to_owned()]);
        assert_eq!(
            off.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["playwright", "sentry"]
        );
    }

    /// A server whose program is not there is not given and says what it needs, and neither is one
    /// of a kind the agent does not take.
    #[test]
    #[rustfmt::skip]
    fn what_each_agent_is_not_given_and_why() {
        let servers = [
            McpServer::local("playwright", "npx", &["-y", "@playwright/mcp"]),
            McpServer::local("fetch", "uvx", &["mcp-server-fetch"]),
            McpServer::local("github", "docker", &["run", "ghcr.io/github/github-mcp-server"]),
            McpServer::local("mine", "/opt/mine/mcp", &[]),
            McpServer::remote("linear", Transport::Http, "https://mcp.linear.app/mcp"),
            McpServer::remote("old", Transport::Sse, "https://old.example/sse"),
        ];
        let programs = [
            ("playwright", "Needs Node.js", Some(Runtime::Node)),
            ("fetch", "Needs uv", Some(Runtime::Uv)),
            ("github", "Needs Docker", Some(Runtime::Docker)),
        ];
        let acp = |name: &str, http, sse| AgentKind::Acp { name: name.into(), http, sse };
        for (agent, given, refused) in [
            (AgentKind::ClaudeCode, &["mine", "linear", "old"][..], &[][..]),
            (AgentKind::Codex, &["mine", "linear"], &[("old", "Codex does not take SSE servers")]),
            (acp("Cursor", true, false), &["mine", "linear"], &[("old", "Cursor does not take SSE servers")]),
            (acp("Kiro", false, true), &["mine", "old"], &[("linear", "Kiro does not take HTTP servers")]),
            (acp("Gemini CLI", false, false), &["mine"],
                &[("linear", "Gemini CLI does not take remote servers"), ("old", "Gemini CLI does not take remote servers")]),
        ] {
            let handed = hand_over(&servers, &agent, &found(&["/opt/mine/mcp"]));
            let names: Vec<_> = handed.servers.iter().map(|server| server.name.as_str()).collect();
            assert_eq!(names, given, "{agent:?}");
            let why = handed.not_given.iter().map(|one| (one.server.as_str(), one.reason.as_str(), one.needs));
            let refused = refused.iter().map(|(server, why)| (*server, *why, None));
            let expected: Vec<_> = programs.into_iter().chain(refused).collect();
            assert_eq!(why.collect::<Vec<_>>(), expected, "{agent:?}");
        }
        let all = hand_over(&servers, &AgentKind::ClaudeCode, &found(&["npx", "uvx", "docker"]));
        assert_eq!(all.servers.len(), 6, "Claude Code finds the rest itself");
        assert_eq!(all.servers[0].command.as_deref(), Some("npx"), "as written");
    }

    #[test]
    fn each_agents_form() {
        let mut local = McpServer::local("db", "/usr/local/bin/db-mcp", &[]);
        local.env.insert("TOKEN".into(), "t".into());
        local.disabled_tools = vec!["drop_table".into()];
        let mut remote = McpServer::remote("gh", Transport::Http, "https://gh.example/mcp");
        remote
            .headers
            .insert("Authorization".into(), "Bearer x".into());
        let servers = vec![local, remote];

        assert_eq!(
            claude_code_servers(&servers),
            json!({
                "db": { "type": "stdio", "command": "/usr/local/bin/db-mcp", "args": [], "env": { "TOKEN": "t" } },
                "gh": { "type": "http", "url": "https://gh.example/mcp", "headers": { "Authorization": "Bearer x" } }
            })
        );
        assert_eq!(claude_code_deny_rules(&servers), ["mcp__db__drop_table"]);
        assert_eq!(
            Value::Object(codex_config(&servers)),
            json!({
                "mcp_servers.db": { "command": "/usr/local/bin/db-mcp", "args": [], "env": { "TOKEN": "t" }, "disabled_tools": ["drop_table"] },
                "mcp_servers.gh": { "url": "https://gh.example/mcp", "http_headers": { "Authorization": "Bearer x" } }
            })
        );
        assert_eq!(
            acp_servers(&servers),
            json!([
                { "name": "db", "command": "/usr/local/bin/db-mcp", "args": [], "env": [{ "name": "TOKEN", "value": "t" }] },
                { "type": "http", "name": "gh", "url": "https://gh.example/mcp", "headers": [{ "name": "Authorization", "value": "Bearer x" }] }
            ])
        );
    }
}
