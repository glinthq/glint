//! A live check of the MCP servers a chat gives its agent, with the real Claude Code, Codex and
//! Cursor, signed in: what the scripted agents of the tests cannot show is seen here. It spends the
//! accounts' requests.
//!
//! ```text
//! cargo run -p glint-agent --example mcp_live -- [claude] [codex] [cursor] [helper-claude] [helper-codex]
//! ```
//!
//! With no arguments everything runs, one after another:
//!
//! - `claude`, `codex`, `cursor`: with the server of `examples/mcp_echo.rs` in the list, one turn
//!   of that agent calls its `echo` tool and the chat shows the call; Claude Code and Codex report
//!   it connected; switched off for the chat mid-conversation, the next turn has no `echo` tool.
//! - `helper-claude`, `helper-codex`: that agent connects to a remote server that wants a token
//!   only a header helper has. Not on Windows.
//!
//! `PASS` or `FAIL` with why is printed for each. The exit code is the number of checks that
//! failed.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use glint_agent::mcp::McpServer;
use glint_agent::mcp::handover::{self, AgentKind, Given};
use glint_agent::mcp::status::{Scope, State};
use glint_agent::{Agent, Decision, EntryKind, Level, Session};
use glint_platform::timing::HANG_GUARD;

#[path = "mcp_echo.rs"]
mod mcp_echo;

/// Given this, the program is the echo server: an agent starts it by the path of the check itself.
const SERVE: &str = "--serve-echo";

/// How long one turn may take.
const PATIENCE: Duration = Duration::from_secs(300);

/// `Err` says why the check failed.
type Outcome = Result<(), String>;

/// A check: its name on the command line, and what it does.
type Check = (&'static str, fn() -> Outcome);

const CHECKS: &[Check] = &[
    ("claude", || calls_echo(Agent::Claude)),
    ("codex", || calls_echo(Agent::Codex)),
    ("cursor", || calls_echo(Agent::Cursor)),
    #[cfg(unix)]
    ("helper-claude", || helper(Agent::Claude)),
    #[cfg(unix)]
    ("helper-codex", || helper(Agent::Codex)),
];

fn main() {
    let named: Vec<String> = std::env::args().skip(1).collect();
    if named.iter().any(|name| name == SERVE) {
        return mcp_echo::main();
    }
    if let Some(unknown) = named
        .iter()
        .find(|name| !CHECKS.iter().any(|(check, _)| check == name))
    {
        let known: Vec<&str> = CHECKS.iter().map(|(name, _)| *name).collect();
        eprintln!("no check is called {unknown}: {}", known.join(", "));
        std::process::exit(64);
    }
    let mut failed = 0;
    for (name, check) in CHECKS {
        if !named.is_empty() && !named.iter().any(|asked| asked == name) {
            continue;
        }
        match check() {
            Ok(()) => println!("PASS {name}"),
            Err(why) => {
                failed += 1;
                println!("FAIL {name}: {why}");
            }
        }
    }
    std::process::exit(failed);
}

fn kind(agent: Agent) -> AgentKind {
    match agent {
        Agent::Claude => AgentKind::ClaudeCode,
        Agent::Codex => AgentKind::Codex,
        _ => AgentKind::Acp {
            name: agent.product().to_owned(),
            http: false,
            sse: false,
        },
    }
}

/// What a chat with `agent` is given: the echo server, which is this program again.
fn echo_server(agent: Agent) -> Result<Given, String> {
    let program =
        std::env::current_exe().map_err(|error| format!("this program's path: {error}"))?;
    let echo = McpServer::local("echo", &program.display().to_string(), &[SERVE]);
    Ok(hand_over(echo, agent))
}

fn hand_over(server: McpServer, agent: Agent) -> Given {
    handover::hand_over(&[server], &kind(agent), &|command| {
        Some(PathBuf::from(command))
    })
}

/// Sends `prompt` and runs the turn to its end, allowing what the agent asks.
fn turn(session: &mut Session, prompt: &str) -> Outcome {
    session.send(prompt, &[], Instant::now());
    let deadline = Instant::now() + PATIENCE;
    loop {
        session.pump(Instant::now());
        for request in session.thread().pending_permissions().to_vec() {
            session.decide(
                &request.request_id,
                Decision::Allow {
                    input: request.request.input.clone(),
                    permissions: Vec::new(),
                },
            );
        }
        if !session.thread().is_running() {
            let entries = session.thread().entries();
            if entries
                .iter()
                .any(|entry| matches!(entry.kind, EntryKind::TurnEnd(_)))
            {
                return Ok(());
            }
            // The agent's program did not start, or is gone: the chat says why.
            if let Some(why) = entries.iter().rev().find_map(|entry| match &entry.kind {
                EntryKind::Notice {
                    level: Level::Error,
                    text,
                } => Some(text.clone()),
                _ => None,
            }) {
                return Err(why);
            }
        }
        if Instant::now() > deadline {
            return Err(format!("the turn did not end in {} s", PATIENCE.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Asks the agent about its servers until `connected` says that the one in question is there.
fn until_connected(session: &mut Session, connected: impl Fn(&Session) -> bool) -> Outcome {
    session.refresh_mcp(Instant::now());
    let deadline = Instant::now() + HANG_GUARD;
    loop {
        session.pump(Instant::now());
        if connected(session) {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err(format!(
                "the server was not reported connected: {:?}",
                session.mcp_statuses()
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A folder of the check's own, for the agent to work in.
fn folder(name: &str, agent: Agent) -> Result<PathBuf, String> {
    let folder = glint_platform::temp::run_dir(&format!("{name}-{}", agent.as_str()));
    std::fs::create_dir_all(&folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    Ok(folder)
}

/// The echo tool calls the chat shows, oldest first.
fn echo_calls(session: &Session) -> usize {
    session
        .thread()
        .entries()
        .iter()
        .filter(|entry| matches!(&entry.kind, EntryKind::Tool(tool) if tool.name.contains("echo")))
        .count()
}

fn calls_echo(agent: Agent) -> Outcome {
    let folder = folder("glint-mcp-live", agent)?;
    let mut session = Session::with_agent(agent, &folder, "");
    session.set_mcp(echo_server(agent)?);
    turn(
        &mut session,
        "Call the `echo` tool of the `echo` MCP server with the text \"glint\", then say what it answered.",
    )?;
    let before = echo_calls(&session);
    if before == 0 {
        return Err("the chat shows no call of echo".into());
    }
    if !agent.speaks_acp() {
        until_connected(&mut session, |session| {
            session.mcp_statuses().iter().any(|status| {
                status.name == "echo"
                    && status.scope == Scope::Glint
                    && status.state == State::Connected
            })
        })?;
    }

    // Switched off for the chat: the next turn has no echo tool to call.
    session.set_mcp(Given::default());
    turn(
        &mut session,
        "If you have a tool named `echo`, call it with the text \"again\". If you do not, say \"no echo tool\".",
    )?;
    if echo_calls(&session) != before {
        return Err("echo was still called after it was switched off".into());
    }
    std::fs::remove_dir_all(&folder).ok();
    Ok(())
}

/// The token the fake server takes, and the helper prints.
#[cfg(unix)]
const HELPER_TOKEN: &str = "Bearer helper-token";

/// A remote MCP server on 127.0.0.1 that answers only with [`HELPER_TOKEN`], and counts
/// the `tools/list` calls that carried it. Returns its URL and the count.
#[cfg(unix)]
fn token_server() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}/mcp", listener.local_addr().expect("address"));
    let listed = Arc::new(AtomicUsize::new(0));
    let count = listed.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let count = count.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut stream = stream;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let method = line.split(' ').next().unwrap_or("").to_owned();
                    let (mut length, mut auth) = (0usize, String::new());
                    loop {
                        let mut header = String::new();
                        if reader.read_line(&mut header).unwrap_or(0) == 0 {
                            return;
                        }
                        let header = header.trim_end();
                        if header.is_empty() {
                            break;
                        }
                        if let Some((name, value)) = header.split_once(':') {
                            match name.to_ascii_lowercase().as_str() {
                                "content-length" => length = value.trim().parse().unwrap_or(0),
                                "authorization" => auth = value.trim().to_owned(),
                                _ => {}
                            }
                        }
                    }
                    let mut body = vec![0; length];
                    if reader.read_exact(&mut body).is_err() {
                        return;
                    }
                    let answer = |status: &str, json: Option<String>| {
                        let json = json.unwrap_or_default();
                        format!(
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                             Content-Length: {}\r\n\r\n{json}",
                            json.len()
                        )
                    };
                    let reply = if method != "POST" {
                        answer("405 Method Not Allowed", None)
                    } else if auth != HELPER_TOKEN {
                        answer("401 Unauthorized", None)
                    } else {
                        let request: serde_json::Value =
                            serde_json::from_slice(&body).unwrap_or_default();
                        match (request.get("id"), request["method"].as_str()) {
                            (None, _) => answer("202 Accepted", None),
                            (Some(id), method) => {
                                let result = match method {
                                    Some("initialize") => serde_json::json!({
                                        "protocolVersion": request["params"]["protocolVersion"],
                                        "capabilities": {"tools": {}},
                                        "serverInfo": {"name": "token-server", "version": "1"}
                                    }),
                                    Some("tools/list") => {
                                        count.fetch_add(1, Ordering::SeqCst);
                                        serde_json::json!({"tools": [{
                                            "name": "ping", "description": "Answers pong.",
                                            "inputSchema": {"type": "object"}
                                        }]})
                                    }
                                    _ => serde_json::json!({}),
                                };
                                let json = serde_json::json!(
                                    {"jsonrpc": "2.0", "id": id, "result": result}
                                );
                                answer("200 OK", Some(json.to_string()))
                            }
                        }
                    };
                    if stream.write_all(reply.as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    (url, listed)
}

/// The agent is given the token server with a header helper only; it connects and lists
/// the server's tools with the helper's header.
#[cfg(unix)]
fn helper(agent: Agent) -> Outcome {
    use std::os::unix::fs::PermissionsExt as _;
    use std::sync::atomic::Ordering;
    let (url, listed) = token_server();
    let folder = folder("glint-mcp-helper", agent)?;
    // A path with a space, as an app bundle's can have.
    let script = folder.join("my helper.sh");
    std::fs::write(
        &script,
        format!("#!/bin/sh\necho '{{\"Authorization\":\"{HELPER_TOKEN}\"}}'\n"),
    )
    .and_then(|()| std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)))
    .map_err(|error| format!("{}: {error}", script.display()))?;
    let mut server = McpServer::remote("tokened", glint_agent::mcp::Transport::Http, &url);
    server.headers_helper = Some(format!("'{}' --mcp-header '{url}'", script.display()));
    let mut session = Session::with_agent(agent, &folder, "");
    session.set_mcp(hand_over(server, agent));
    turn(&mut session, "Say \"ok\" and nothing else.")?;
    until_connected(&mut session, |session| {
        listed.load(Ordering::SeqCst) > 0
            && session
                .mcp_statuses()
                .iter()
                .any(|status| status.name.contains("tokened") && status.state == State::Connected)
    })?;
    std::fs::remove_dir_all(&folder).ok();
    Ok(())
}
