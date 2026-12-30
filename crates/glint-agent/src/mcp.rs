//! MCP servers, one list handed to every agent.
//!
//! Glint keeps the list and each agent connects: Glint starts no MCP server. Glint signs in to
//! remote servers itself ([`oauth`]) and hands every agent the one sign-in. The app gives the
//! servers as values ([`McpServer`]), read from the person's `glint.mcp.servers` and a project's
//! `.mcp.json`; this module names them as every agent will ([`agent_name`], [`name_all`]), fills in
//! their variables ([`resolve`]), says what each agent is given and what not and why
//! ([`handover`]), and reads what the agents report back ([`status`]).

pub mod handover;
pub mod oauth;
pub mod question;
pub mod registry;
pub mod resolve;
pub mod status;

use std::collections::BTreeMap;
use std::path::Path;

/// Where a server of Glint's list comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Origin {
    /// The person's own `glint.mcp.servers`.
    Yours,
    /// The project's `.mcp.json`, once the person allowed it.
    Project,
    /// An installed, enabled connector of Glint's store: "From the store".
    Store,
    /// Glint itself: the tools a chat starts other chats with. In no list the person edits; its
    /// agent runs its tools without asking.
    Glint,
}

/// How a server is reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Transport {
    /// A local program over its standard input and output.
    Stdio,
    /// A remote server over streamable HTTP.
    Http,
    /// A remote server over server-sent events.
    Sse,
}

impl Transport {
    /// Whether the server is remote.
    pub fn is_remote(self) -> bool {
        !matches!(self, Transport::Stdio)
    }
}

/// How a server is signed in to (`signIn`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SignIn {
    /// The agent signs in with OAuth.
    Oauth,
    /// A header carries a token from the keychain.
    Token,
    /// No sign-in.
    None,
}

/// One MCP server of Glint's list, as the app gives it: before [`resolve`] its strings may
/// hold `${env:…}`, `${secret:…}` and `${workspaceFolder}`; after, they are the values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpServer {
    /// Its name in Glint's list (the key of `glint.mcp.servers` or `.mcp.json`).
    pub name: String,
    /// Where it comes from.
    pub origin: Origin,
    /// How it is reached.
    pub transport: Transport,
    /// A local server's program.
    pub command: Option<String>,
    /// A local server's arguments.
    pub args: Vec<String>,
    /// A local server's environment.
    pub env: BTreeMap<String, String>,
    /// A remote server's address.
    pub url: Option<String>,
    /// A remote server's headers.
    pub headers: BTreeMap<String, String>,
    /// How it is signed in to; `None`: as the agents report.
    pub sign_in: Option<SignIn>,
    /// Tools switched off, as the server names them.
    pub disabled_tools: Vec<String>,
    /// The command a CLI runs for the server's `Authorization` header, when Glint is signed in to
    /// it: `<glint> --mcp-header <address>`. Set by [`handover::with_sign_ins`], never read from
    /// settings.
    pub headers_helper: Option<String>,
}

impl McpServer {
    /// A local server running `command` with `args`, with nothing else set.
    pub fn local(name: &str, command: &str, args: &[&str]) -> Self {
        McpServer {
            name: name.to_owned(),
            origin: Origin::Yours,
            transport: Transport::Stdio,
            command: Some(command.to_owned()),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            env: BTreeMap::new(),
            url: None,
            headers: BTreeMap::new(),
            sign_in: None,
            disabled_tools: Vec::new(),
            headers_helper: None,
        }
    }

    /// A remote server at `url` over `transport`, with nothing else set.
    pub fn remote(name: &str, transport: Transport, url: &str) -> Self {
        McpServer {
            transport,
            command: None,
            url: Some(url.to_owned()),
            ..McpServer::local(name, "", &[])
        }
    }
}

/// A server left out, and why: "postgres: DATABASE_URL is not set".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The server's name in Glint's list.
    pub server: String,
    /// Why, in words the menu and the window show.
    pub message: String,
}

impl Problem {
    /// A problem of `server`.
    pub fn new(server: &str, message: impl Into<String>) -> Self {
        Problem {
            server: server.to_owned(),
            message: message.into(),
        }
    }
}

/// A sign-in to an MCP server through the chat's agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpSignIn {
    /// The server, as the agent names it.
    pub server: String,
    /// Where it stands.
    pub step: McpSignInStep,
}

/// Where a sign-in stands: the card's "Waiting for Linear…" or why it failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpSignInStep {
    /// The agent was asked; no page yet.
    Asking,
    /// The page is open: waiting for the person to finish there.
    Waiting,
    /// The agent refused, in words the card shows ("Claude Code could not sign you in to
    /// Linear: …").
    Failed(String),
}

/// The file Claude Code reads a project's servers from, in the chat's folder.
pub const MCP_JSON: &str = ".mcp.json";

/// The server names of `folder`'s `.mcp.json` (Claude Code's `mcpServers` keys), whatever
/// the folder's trust: reading runs nothing. Comments and trailing commas are taken, as
/// Glint's settings reader takes them. Empty when there is no file or it cannot be read.
pub fn project_names(folder: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(folder.join(MCP_JSON)) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&plain_json(&text)) else {
        return Vec::new();
    };
    value
        .get("mcpServers")
        .and_then(serde_json::Value::as_object)
        .map(|servers| servers.keys().cloned().collect())
        .unwrap_or_default()
}

/// `text` without `//` and `/* */` comments and trailing commas, which JSONC allows and
/// JSON does not. Strings are left as they are.
fn plain_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => {
                    if let Some(next) = chars.next() {
                        out.push(next);
                    }
                }
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            (',', _) => {
                // Dropped when the next significant character closes a list or an object.
                if !matches!(next_significant(chars.clone()), Some('}' | ']')) {
                    out.push(c);
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// The next character of `chars` that is not white space or in a comment.
fn next_significant(mut chars: std::iter::Peekable<std::str::Chars>) -> Option<char> {
    loop {
        let c = chars.next()?;
        match (c, chars.peek()) {
            (c, _) if c.is_whitespace() => {}
            ('/', Some('/')) => {
                chars.find(|c| *c == '\n')?;
            }
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            (c, _) => return Some(c),
        }
    }
}

/// The name every agent gets for a server named `name`: letters, digits, `_` and `-`, any
/// other character `_`, as Claude Code names its tools (`mcp__<name>__<tool>`).
pub fn agent_name(name: &str) -> String {
    let named: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if named.is_empty() {
        "_".to_owned()
    } else {
        named
    }
}

/// `servers` with the names every agent takes ([`agent_name`]); of two that become one
/// name, the second is left out with a problem.
pub fn name_all(servers: Vec<McpServer>) -> (Vec<McpServer>, Vec<Problem>) {
    let mut named: Vec<McpServer> = Vec::with_capacity(servers.len());
    let mut problems = Vec::new();
    for mut server in servers {
        let name = agent_name(&server.name);
        if named.iter().any(|other| other.name == name) {
            problems.push(Problem::new(
                &server.name,
                format!(
                    "{}: its agents' name `{name}` is taken by another server; it is left out",
                    server.name
                ),
            ));
            continue;
        }
        server.name = name;
        named.push(server);
    }
    (named, problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every agent gets the same sanitised name; two that become one leave the second out with a
    /// problem.
    #[test]
    fn names_every_agent_takes() {
        assert_eq!(agent_name("github"), "github");
        assert_eq!(agent_name("my.server"), "my_server");
        assert_eq!(agent_name("Linear (work)"), "Linear__work_");
        assert_eq!(agent_name("a-b_c9"), "a-b_c9");
        assert_eq!(agent_name("сервер"), "______");
        assert_eq!(agent_name(""), "_");

        let (named, problems) = name_all(vec![
            McpServer::local("my.server", "a", &[]),
            McpServer::local("my_server", "b", &[]),
            McpServer::local("other", "c", &[]),
        ]);
        assert_eq!(
            named.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["my_server", "other"]
        );
        assert_eq!(named[0].command.as_deref(), Some("a"), "the first stays");
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].server, "my_server");
        assert!(
            problems[0].message.contains("taken"),
            "{}",
            problems[0].message
        );
    }

    #[test]
    fn project_names_read_jsonc() {
        let dir = glint_platform::temp::run_dir("glint-agent-mcp-names");
        std::fs::create_dir_all(&dir).expect("dir");
        assert!(project_names(&dir).is_empty(), "no file");
        std::fs::write(
            dir.join(MCP_JSON),
            "{\n  // Ours.\n  \"mcpServers\": {\n    \"a\": { \"command\": \"x // not a comment\", },\n    /* b */ \"b\": { \"url\": \"https://b\" },\n  },\n}\n",
        )
        .expect("write");
        assert_eq!(project_names(&dir), ["a", "b"]);
        std::fs::remove_dir_all(&dir).ok();
    }
}
