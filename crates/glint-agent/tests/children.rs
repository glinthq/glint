//! The MCP server chats start other chats through, as an agent's connection sees it.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use glint_agent::children::Policy;
use glint_agent::children::letters::{self, Came, Told};
use glint_agent::children::server::{self, Offer, Request, Server, ServerError};
use glint_agent::children::tools::{self, Call};
use glint_agent::search;
use glint_platform::temp::run_dir;
use glint_platform::timing::HANG_GUARD;
use serde_json::{Value, json};

/// A server that passes its calls to the test.
fn server() -> (Server, Receiver<Request>) {
    let (calls, asked) = channel();
    let server = Server::start(move |request| {
        calls.send(request).ok();
    })
    .unwrap();
    server.offer(
        "secret",
        Offer {
            instructions: tools::instructions(Policy::of_a_chat(4)),
            tools: tools::list(Policy::of_a_chat(4), &[]),
        },
    );
    (server, asked)
}

/// An agent's end of a connection.
struct Agent {
    out: TcpStream,
    lines: BufReader<TcpStream>,
}

impl Agent {
    fn connect(server: &Server, token: &str) -> Agent {
        let mut out = TcpStream::connect(("127.0.0.1", server.port())).unwrap();
        writeln!(out, "{token}").unwrap();
        out.set_read_timeout(Some(HANG_GUARD)).unwrap();
        let lines = BufReader::new(out.try_clone().unwrap());
        Agent { out, lines }
    }

    fn say(&mut self, message: &Value) {
        writeln!(self.out, "{message}").unwrap();
    }

    fn call(&mut self, id: u64, tool: &str, arguments: Value) {
        self.say(&json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": { "name": tool, "arguments": arguments },
        }));
    }

    fn hear(&mut self) -> Value {
        let mut line = String::new();
        self.lines.read_line(&mut line).unwrap();
        assert!(line.ends_with('\n'), "closed after {line:?}");
        serde_json::from_str(&line).unwrap()
    }
}

fn asked(calls: &Receiver<Request>) -> Request {
    calls.recv_timeout(HANG_GUARD).expect("no call came")
}

#[test]
fn the_server_speaks_mcp() {
    let (server, calls) = server();
    let mut agent = Agent::connect(&server, "secret");

    agent.say(&json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" },
    }}));
    let hello = agent.hear();
    assert_eq!(hello["id"], 0);
    assert_eq!(hello["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(hello["result"]["serverInfo"]["name"], "glint");
    assert!(hello["result"]["capabilities"]["tools"].is_object());
    assert!(
        hello["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("only when the person asks")
    );
    // A notification is not answered; a version it does not know is met with its newest.
    agent.say(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    agent.say(
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2030-01-01",
        }}),
    );
    let hello = agent.hear();
    assert_eq!(hello["id"], 1);
    assert_eq!(hello["result"]["protocolVersion"], "2025-11-25");

    agent.say(&json!({ "jsonrpc": "2.0", "id": "two", "method": "tools/list" }));
    let list = agent.hear();
    assert_eq!(list["id"], "two");
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "start_chat",
            "send_to_chat",
            "wait_for_chats",
            "read_chat",
            "stop_chat",
            "list_chats"
        ]
    );

    agent.call(3, "start_chat", json!({ "prompt": "Review the diff" }));
    let request = asked(&calls);
    assert_eq!(request.token, "secret");
    assert!(matches!(&request.call, Call::Start(start) if start.prompt == "Review the diff"));
    request.answer("Started chat-1: Codex");
    assert_eq!(
        agent.hear(),
        json!({ "jsonrpc": "2.0", "id": 3, "result": {
            "content": [{ "type": "text", "text": "Started chat-1: Codex" }], "isError": false,
        }})
    );

    // What the tool cannot do is the tool's answer, for the model to read.
    agent.call(4, "read_chat", json!({ "chat": "chat-9" }));
    asked(&calls).refuse("There is no chat \"chat-9\".");
    let refused = agent.hear();
    assert_eq!(refused["result"]["isError"], true);
    agent.call(5, "start_chat", json!({}));
    let wrong = agent.hear();
    assert_eq!(wrong["result"]["isError"], true);
    assert_eq!(
        wrong["result"]["content"][0]["text"],
        "\"prompt\" is missing or empty."
    );
    // One the app drops is answered all the same.
    agent.call(6, "list_chats", json!({}));
    drop(asked(&calls));
    assert_eq!(agent.hear()["result"]["isError"], true);

    // What the protocol does not know is the protocol's error.
    agent.call(7, "delete_chat", json!({}));
    assert_eq!(agent.hear()["error"]["code"], -32602);
    agent.say(&json!({ "jsonrpc": "2.0", "id": 8, "method": "server/discover" }));
    assert_eq!(agent.hear()["error"]["code"], -32601);
    agent.say(&json!({ "jsonrpc": "2.0", "id": 9 }));
    assert_eq!(agent.hear()["error"]["code"], -32600);
    writeln!(agent.out, "{{not json").unwrap();
    assert_eq!(agent.hear()["error"]["code"], -32700);
    agent.say(&json!({ "jsonrpc": "2.0", "id": 10, "method": "ping" }));
    assert_eq!(agent.hear()["result"], json!({}));
}

/// No token, a wrong one and one taken back open nothing.
#[test]
fn a_stranger_is_turned_away() {
    let (server, calls) = server();
    for token in ["", "guess", "GET / HTTP/1.1"] {
        let mut stranger = Agent::connect(&server, token);
        // The other end may be closed by now, which is what is being checked.
        writeln!(
            stranger.out,
            "{}",
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })
        )
        .ok();
        let mut heard = String::new();
        // Closed with the line unread, some systems say "reset" rather than end the reading.
        stranger.lines.read_to_string(&mut heard).ok();
        assert_eq!(heard, "", "{token}");
    }
    // A chat that may not any more: its open connection is told so.
    let mut agent = Agent::connect(&server, "secret");
    agent.say(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }));
    agent.hear();
    server.withdraw("secret");
    agent.call(2, "list_chats", json!({}));
    let refused = agent.hear();
    assert_eq!(refused["result"]["isError"], true, "{refused}");
    assert!(calls.try_recv().is_err());
    assert_ne!(server::token(), server::token());
}

/// A call that waits holds no other, and one the agent takes back, or leaves behind as it ends, is
/// known to be gone.
#[test]
fn a_waiting_call_holds_no_other_and_a_cancelled_one_is_known() {
    let (server, calls) = server();
    let mut agent = Agent::connect(&server, "secret");
    agent.call(1, "wait_for_chats", json!({}));
    agent.call(2, "wait_for_chats", json!({}));
    let (first, second) = (asked(&calls), asked(&calls));
    agent.call(3, "list_chats", json!({}));
    asked(&calls).answer("None.");
    assert_eq!(agent.hear()["id"], 3);
    agent.say(
        &json!({ "jsonrpc": "2.0", "method": "notifications/cancelled",
        "params": { "requestId": 1, "reason": "stopped" } }),
    );
    until(|| first.is_gone());
    assert!(!second.is_gone());
    // It is not answered: what the agent hears next is the other one's answer.
    first.answer("too late");
    second.answer("chat-1 finished");
    assert_eq!(agent.hear()["id"], 2);
    agent.call(4, "wait_for_chats", json!({}));
    let last = asked(&calls);
    agent.out.shutdown(Shutdown::Both).unwrap();
    until(|| last.is_gone());
}

/// The helper's own part: lines go both ways as they come, and the agent's closing its input ends
/// it. One whose Glint is gone says at which port it looked.
#[test]
fn the_relay_carries_lines_or_says_what_it_missed() {
    let (server, calls) = server();
    let (input, mut say) = std::io::pipe().unwrap();
    let (hear, output) = std::io::pipe().unwrap();
    let port = server.port();
    let relay = std::thread::spawn(move || server::relay(port, "secret", input, output));
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "list_chats" } });
    writeln!(say, "{call}").unwrap();
    asked(&calls).answer("None.");
    let mut line = String::new();
    BufReader::new(hear).read_line(&mut line).unwrap();
    assert!(line.contains("None."), "{line}");
    drop(say);
    relay.join().unwrap().unwrap();

    // A port that was free a moment ago, with nobody listening.
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))
        .and_then(|listener| listener.local_addr())
        .unwrap()
        .port();
    let error = server::relay(port, "secret", std::io::empty(), std::io::sink()).unwrap_err();
    let connect = matches!(&error, ServerError::Connect { port: at, .. } if *at == port);
    assert!(connect, "{error:?}");
    assert!(error.to_string().contains(&port.to_string()), "{error}");
}

/// Search reads what another chat wrote as the chat shows it: the words without what Glint
/// put around them, and nothing of the card of results.
#[test]
fn search_reads_the_words() {
    let folder = run_dir("children-search");
    std::fs::create_dir_all(&folder).unwrap();
    let told = Told {
        chat: "chat-1".into(),
        title: "Look".into(),
        agent: "Codex".into(),
        came: Came::Finished,
        about: String::new(),
        place: String::new(),
        reply: "Two bugs.".into(),
        whole: None,
        newest: true,
    };
    let line = |uuid: &str, text: &str| {
        json!({ "type": "user", "sessionId": "s", "uuid": uuid,
            "message": { "role": "user", "content": text } })
    };
    let path = folder.join("s.jsonl");
    std::fs::write(
        &path,
        format!(
            "{}\n{}\n{}\n",
            line("u-1", "Hello"),
            line("u-2", &letters::results(&[told])),
            line("u-3", &letters::from_parent("Plan", "Only in <src>"))
        ),
    )
    .unwrap();
    let said: Vec<String> = search::transcript_text(&path)
        .unwrap()
        .into_iter()
        .map(|part| part.text)
        .collect();
    assert_eq!(said, ["Hello", "Only in <src>"]);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Waits for what another thread does, looking at it.
fn until(done: impl Fn() -> bool) {
    let deadline = Instant::now() + HANG_GUARD;
    while !done() {
        assert!(Instant::now() < deadline, "it never happened");
        std::thread::sleep(Duration::from_millis(1));
    }
}
