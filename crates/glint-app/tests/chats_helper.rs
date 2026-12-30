//! The program an agent reaches Glint's own MCP server through: `Glint --mcp-chats`, run as an
//! agent runs it, on every system.

use std::io::{BufRead as _, BufReader, Write as _};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use glint_agent::children::Policy;
use glint_agent::children::server::{self, Offer, Request, Server};
use glint_agent::children::tools::{self, Call};
#[cfg(unix)]
use glint_agent::mcp::McpServer;
use glint_platform::process::Spawn as _;
use glint_platform::timing::HANG_GUARD;
use serde_json::{Value, json};

/// Glint's MCP server as an agent has it: a program it writes lines to and reads lines from.
pub struct Helper {
    child: Child,
    input: Option<ChildStdin>,
    /// What it wrote, a line each.
    pub answers: Receiver<Value>,
}

impl Helper {
    fn run(program: &str, args: &[String], env: &[(String, String)]) -> Helper {
        let mut child = Command::new(program)
            .args(args)
            .env_remove(server::PORT_VAR)
            .env_remove(server::TOKEN_VAR)
            .envs(env.iter().cloned())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn_alone()
            .expect("the helper runs");
        let output = child.stdout.take().expect("its output");
        let (say, answers) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                let line = serde_json::from_str(&line).expect("a line of JSON");
                if say.send(line).is_err() {
                    break;
                }
            }
        });
        Helper {
            input: child.stdin.take(),
            child,
            answers,
        }
    }

    /// The one `server` names, as it was given to an agent.
    #[cfg(unix)]
    pub fn of(server: &McpServer) -> Helper {
        let env: Vec<(String, String)> = server.env.clone().into_iter().collect();
        let program = server.command.as_deref().expect("a program");
        Helper::run(program, &server.args, &env)
    }

    /// Writes it a line.
    pub fn say(&mut self, line: Value) {
        let input = self.input.as_mut().expect("its input is open");
        writeln!(input, "{line}").expect("it reads");
    }

    /// Its next line.
    pub fn hear(&self) -> Value {
        self.answers.recv_timeout(HANG_GUARD).expect("an answer")
    }

    /// Calls a tool.
    pub fn call(&mut self, id: u64, tool: &str, arguments: Value) {
        self.say(json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments}}));
    }

    /// Closes its input, as an agent that ends does, and waits for it to end.
    pub fn end(&mut self) -> ExitStatus {
        self.input = None;
        let started = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().expect("wait") {
                return status;
            }
            if started.elapsed() > HANG_GUARD {
                self.child.kill().expect("it is stopped");
                panic!("the helper did not end");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        // A test that failed leaves none behind; one that ended is reaped already.
        self.child.kill().ok();
        self.child.wait().ok();
    }
}

/// The built program carries lines both ways, opens no window, and ends when the agent closes its
/// input or Glint is gone.
#[test]
fn the_helper_carries_lines() {
    let glint = env!("CARGO_BIN_EXE_Glint");
    let args = [server::HELPER_ARG.to_owned()];
    let running = Server::start(|request: Request| match &request.call {
        Call::Read { chat, .. } => {
            let text = format!("{chat} said: ü, \"quoted\"\nand more");
            request.answer(&text);
        }
        _ => request.refuse("not that one"),
    })
    .expect("the server");
    let token = server::token();
    let policy = Policy {
        running: 4,
        levels: 1,
    };
    running.offer(
        &token,
        Offer {
            instructions: tools::instructions(policy),
            tools: tools::list(policy, &[]),
        },
    );
    let env = |token: &str| {
        [
            (server::PORT_VAR.to_owned(), running.port().to_string()),
            (server::TOKEN_VAR.to_owned(), token.to_owned()),
        ]
    };
    let mut helper = Helper::run(glint, &args, &env(&token));
    helper.say(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {}}}));
    assert_eq!(helper.hear()["result"]["serverInfo"]["name"], "glint");
    helper.call(2, "read_chat", json!({"chat": "chat-1"}));
    let answer = helper.hear();
    assert_eq!(answer["id"], 2);
    assert_eq!(
        answer["result"]["content"][0]["text"],
        "chat-1 said: ü, \"quoted\"\nand more"
    );
    assert!(helper.end().success());

    // One Glint does not know is turned away, and ends.
    let mut stranger = Helper::run(glint, &args, &env("not-a-token"));
    assert!(stranger.end().success());
    // Started by hand, and by an agent that outlived its Glint: an error, and no window.
    let mut alone = Helper::run(glint, &args, &[]);
    assert_eq!(alone.end().code(), Some(2));
    let gone = env(&token);
    drop(running);
    let mut orphan = Helper::run(glint, &args, &gone);
    assert!(orphan.end().code().is_some());
}
