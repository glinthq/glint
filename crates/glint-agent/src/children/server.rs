//! The MCP server the tools come from, on the loopback inside Glint.
//!
//! An agent starts its MCP servers itself, as programs that speak over their standard
//! input and output. Glint gives it Glint's own program ([`relay`]), which carries the lines
//! between the agent and the Glint that runs, and says a token first: each chat has its own,
//! so a call is known to be that chat's, and a connection without one is closed.
//!
//! What a call does is the app's ([`Request`]). A connection reads on while calls are
//! answered, so one that waits (`wait_for_chats`) holds no other, and a call the agent gave
//! up is known ([`Request::is_gone`]).

use std::collections::HashMap;
use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};

use super::tools::{self, Call};

/// The argument Glint's own program is run with as the helper of [`relay`].
pub const HELPER_ARG: &str = "--mcp-chats";
/// The environment variable that tells the helper Glint's port.
pub const PORT_VAR: &str = "GLINT_CHATS_PORT";
/// The environment variable that tells the helper its chat's token: never an argument,
/// which every program of the machine can see.
pub const TOKEN_VAR: &str = "GLINT_CHATS_TOKEN";

/// The versions of MCP this server speaks, the newest first. A client of a later one, which
/// has no `initialize`, is answered as an older server answers it and takes the older way.
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// The longest line taken: a prompt with a large file in it is far below.
const LONGEST_LINE: u64 = 32 * 1024 * 1024;

/// How long a connection may take to say its token.
const TOKEN_WAIT: Duration = Duration::from_secs(10);

/// Why the server does not run, or the helper carries nothing.
#[derive(Debug)]
pub enum ServerError {
    /// No port of the loopback could be listened on.
    Listen(io::Error),
    /// One of its threads did not start.
    Thread {
        /// What the thread is called.
        name: &'static str,
        /// What the system said.
        source: io::Error,
    },
    /// The helper found no Glint at `port`: it quit, or never listened there.
    Connect {
        /// The port it was told ([`PORT_VAR`]).
        port: u16,
        /// What the system said.
        source: io::Error,
    },
    /// The connection to the Glint at `port` broke, or the agent's end of the helper did.
    Carry {
        /// The port it was told ([`PORT_VAR`]).
        port: u16,
        /// What the system said.
        source: io::Error,
    },
}

impl fmt::Display for ServerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ServerError::Listen(source) => {
                write!(f, "no port of this machine can be listened on: {source}")
            }
            ServerError::Thread { name, source } => {
                write!(f, "the thread {name} did not start: {source}")
            }
            ServerError::Connect { port, source } => {
                write!(f, "no Glint answers at port {port}: {source}")
            }
            ServerError::Carry { port, source } => {
                write!(
                    f,
                    "the connection to the Glint at port {port} broke: {source}"
                )
            }
        }
    }
}

impl std::error::Error for ServerError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ServerError::Listen(source)
            | ServerError::Thread { source, .. }
            | ServerError::Connect { source, .. }
            | ServerError::Carry { source, .. } => Some(source),
        }
    }
}

/// What one chat is offered: what `initialize` and `tools/list` answer it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Offer {
    /// What the server tells the agent about itself.
    pub instructions: String,
    /// The tools, as MCP describes them.
    pub tools: Vec<Value>,
}

/// A tool an agent called, to be answered once, from any thread. One dropped unanswered is
/// answered as an error.
pub struct Request {
    /// The token of the chat that called.
    pub token: String,
    /// What it called.
    pub call: Call,
    gone: Arc<AtomicBool>,
    reply: Option<Reply>,
}

impl Request {
    /// A call and where its answer goes (the server makes them; tests too).
    pub fn new(token: &str, call: Call) -> (Request, Answer) {
        let (out, lines) = channel();
        let gone = Arc::new(AtomicBool::new(false));
        let request = Request {
            token: token.to_owned(),
            call,
            gone: gone.clone(),
            reply: Some(Reply {
                id: Value::Null,
                out,
            }),
        };
        (request, Answer { lines, gone })
    }

    /// Whether the agent gave the call up or is gone: what is answered reaches nobody.
    pub fn is_gone(&self) -> bool {
        self.gone.load(Ordering::Acquire)
    }

    /// Answers with `text`.
    pub fn answer(mut self, text: &str) {
        self.reply_with(text, false);
    }

    /// Answers that it could not be done, and why.
    pub fn refuse(mut self, why: &str) {
        self.reply_with(why, true);
    }

    fn reply_with(&mut self, text: &str, is_error: bool) {
        if let Some(reply) = self.reply.take()
            && !self.is_gone()
        {
            reply.result(json!({
                "content": [{ "type": "text", "text": text }],
                "isError": is_error,
            }));
        }
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        self.reply_with("Glint gave no answer. Try again.", true);
    }
}

/// Where the answer to a [`Request::new`] comes.
#[derive(Debug)]
pub struct Answer {
    lines: Receiver<Out>,
    gone: Arc<AtomicBool>,
}

impl Answer {
    /// The answer, if there is one by now: its text, and whether it is an error.
    pub fn now(&self) -> Option<(String, bool)> {
        let Ok(Out::Line(line)) = self.lines.try_recv() else {
            return None;
        };
        let result = &line["result"];
        Some((
            result["content"][0]["text"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            result["isError"] == true,
        ))
    }

    /// Gives the call up, as an agent does.
    pub fn give_up(&self) {
        self.gone.store(true, Ordering::Release);
    }
}

/// What a connection's writer is told.
#[derive(Debug)]
enum Out {
    Line(Value),
    Close,
}

/// Where one message's answer goes.
#[derive(Clone, Debug)]
struct Reply {
    id: Value,
    out: Sender<Out>,
}

impl Reply {
    fn result(&self, result: Value) {
        self.send(json!({ "jsonrpc": "2.0", "id": self.id, "result": result }));
    }

    fn error(&self, code: i64, message: &str) {
        self.send(json!({
            "jsonrpc": "2.0",
            "id": self.id,
            "error": { "code": code, "message": message },
        }));
    }

    fn send(&self, line: Value) {
        // A writer that is gone means the agent is: there is nobody to tell.
        self.out.send(Out::Line(line)).ok();
    }
}

type Offers = Arc<Mutex<HashMap<String, Offer>>>;

/// The server: it listens while Glint runs.
pub struct Server {
    port: u16,
    offers: Offers,
}

impl Server {
    /// Listens on the loopback. Each call goes to `handle`, on a thread of the server's:
    /// it must only pass it on.
    pub fn start(handle: impl Fn(Request) + Send + Sync + 'static) -> Result<Server, ServerError> {
        const NAME: &str = "glint-chats";
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(ServerError::Listen)?;
        let port = listener.local_addr().map_err(ServerError::Listen)?.port();
        let offers = Offers::default();
        let handle: Arc<dyn Fn(Request) + Send + Sync> = Arc::new(handle);
        let known = offers.clone();
        std::thread::Builder::new()
            .name(NAME.into())
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { continue };
                    let (known, handle) = (known.clone(), handle.clone());
                    let served = std::thread::Builder::new()
                        .name("glint-chats-agent".into())
                        .spawn(move || {
                            if let Err(error) = serve(stream, &known, &*handle) {
                                log::debug!("an agent's connection for chats: {error}");
                            }
                        });
                    if let Err(error) = served {
                        log::warn!("could not serve an agent's connection for chats: {error}");
                    }
                }
            })
            .map_err(|source| ServerError::Thread { name: NAME, source })?;
        Ok(Server { port, offers })
    }

    /// The port the helper connects to.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// What the chat with `token` is offered from now on.
    pub fn offer(&self, token: &str, offer: Offer) {
        lock(&self.offers).insert(token.to_owned(), offer);
    }

    /// The chat with `token` is offered nothing any more: a new connection is turned away,
    /// and a call on an old one is refused.
    pub fn withdraw(&self, token: &str) {
        lock(&self.offers).remove(token);
    }
}

fn lock(offers: &Offers) -> MutexGuard<'_, HashMap<String, Offer>> {
    offers.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A token no other program can guess: 32 random bytes.
pub fn token() -> String {
    crate::mcp::oauth::flow::random()
}

/// One agent's connection, from its token to its end.
fn serve(stream: TcpStream, offers: &Offers, handle: &dyn Fn(Request)) -> io::Result<()> {
    stream.set_read_timeout(Some(TOKEN_WAIT))?;
    let mut input = BufReader::new(stream.try_clone()?);
    let mut token = String::new();
    (&mut input).take(1024).read_line(&mut token)?;
    let token = token.trim_end().to_owned();
    if !lock(offers).contains_key(&token) {
        stream.shutdown(Shutdown::Both)?;
        return Err(io::Error::other("a connection without a chat's token"));
    }
    stream.set_read_timeout(None)?;
    let (out, lines) = channel();
    let writer = std::thread::Builder::new()
        .name("glint-chats-answers".into())
        .spawn(move || write(stream, &lines))?;
    let mut connection = Connection {
        token,
        offers,
        handle,
        out,
        calls: HashMap::new(),
    };
    let read = connection.read(input);
    // The agent is gone: nobody waits for what is still being answered.
    for gone in connection.calls.values() {
        gone.store(true, Ordering::Release);
    }
    connection.out.send(Out::Close).ok();
    if writer.join().is_err() {
        log::warn!("the writer of an agent's connection for chats panicked");
    }
    read
}

fn write(mut stream: TcpStream, lines: &Receiver<Out>) {
    while let Ok(Out::Line(line)) = lines.recv() {
        if let Err(error) = writeln!(stream, "{line}") {
            log::debug!("an agent's connection for chats: {error}");
            break;
        }
    }
    // Ends the reading too, if the agent only stopped listening. An error means that the
    // connection is closed already.
    stream.shutdown(Shutdown::Both).ok();
}

struct Connection<'a> {
    token: String,
    offers: &'a Offers,
    handle: &'a dyn Fn(Request),
    out: Sender<Out>,
    /// Each call not known to be over, by its message's id: whether it is given up.
    calls: HashMap<String, Arc<AtomicBool>>,
}

impl Connection<'_> {
    fn read(&mut self, mut input: BufReader<TcpStream>) -> io::Result<()> {
        loop {
            let mut line = Vec::new();
            (&mut input)
                .take(LONGEST_LINE)
                .read_until(b'\n', &mut line)?;
            if line.is_empty() {
                return Ok(());
            }
            if !line.ends_with(b"\n") && line.len() as u64 == LONGEST_LINE {
                return Err(io::Error::other("a line too long"));
            }
            let line = line.trim_ascii();
            if line.is_empty() {
                continue;
            }
            match serde_json::from_slice::<Value>(line) {
                Ok(message) => self.take(&message),
                Err(_) => self.reply(Value::Null).error(-32700, "Parse error"),
            }
        }
    }

    fn reply(&self, id: Value) -> Reply {
        Reply {
            id,
            out: self.out.clone(),
        }
    }

    fn take(&mut self, message: &Value) {
        let params = &message["params"];
        let Some(method) = message["method"].as_str() else {
            // An answer to something this server never asks, or no message at all.
            if message.get("result").is_none() && message.get("error").is_none() {
                self.reply(message["id"].clone())
                    .error(-32600, "Invalid request");
            }
            return;
        };
        let Some(id) = message.get("id").filter(|id| !id.is_null()) else {
            if method == "notifications/cancelled"
                && let Some(gone) = self.calls.remove(&params["requestId"].to_string())
            {
                gone.store(true, Ordering::Release);
            }
            return;
        };
        let reply = self.reply(id.clone());
        let offer = lock(self.offers).get(&self.token).cloned();
        match method {
            "initialize" => {
                let asked = params["protocolVersion"].as_str().unwrap_or_default();
                let version = VERSIONS
                    .into_iter()
                    .find(|version| *version == asked)
                    .unwrap_or(VERSIONS[0]);
                reply.result(json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "glint",
                        "title": "Glint",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "instructions": offer.unwrap_or_default().instructions,
                }));
            }
            "ping" => reply.result(json!({})),
            "tools/list" => reply.result(json!({ "tools": offer.unwrap_or_default().tools })),
            "tools/call" => self.call(id, params, offer.as_ref(), reply),
            _ => reply.error(-32601, "Method not found"),
        }
    }

    fn call(&mut self, id: &Value, params: &Value, offer: Option<&Offer>, reply: Reply) {
        let Some(name) = params["name"].as_str() else {
            reply.error(-32602, "A call without a tool's name");
            return;
        };
        let refuse = |why: &str| {
            reply.result(json!({
                "content": [{ "type": "text", "text": why }],
                "isError": true,
            }));
        };
        let Some(offer) = offer else {
            refuse(
                "This chat may not start other chats any more: the person turned it off in Glint.",
            );
            return;
        };
        if !offer.tools.iter().any(|tool| tool["name"] == name) {
            reply.error(-32602, &format!("Unknown tool: {name}"));
            return;
        }
        let call = match tools::read(name, &params["arguments"]) {
            Ok(call) => call,
            Err(error) => {
                refuse(&error.to_string());
                return;
            }
        };
        // The answered ones are over: only their reply held the flag with this map.
        self.calls.retain(|_, gone| Arc::strong_count(gone) > 1);
        let gone = Arc::new(AtomicBool::new(false));
        self.calls.insert(id.to_string(), gone.clone());
        (self.handle)(Request {
            token: self.token.clone(),
            call,
            gone,
            reply: Some(reply),
        });
    }
}

/// The helper an agent runs as its MCP server: says `token` to the Glint at `port`, then
/// carries `input` to it and what it answers to `output`, until either ends.
pub fn relay(
    port: u16,
    token: &str,
    mut input: impl Read + Send + 'static,
    mut output: impl Write + Send + 'static,
) -> Result<(), ServerError> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .map_err(|source| ServerError::Connect { port, source })?;
    let broke = |source| ServerError::Carry { port, source };
    stream.set_nodelay(true).map_err(broke)?;
    writeln!(stream, "{token}").map_err(broke)?;
    let mut answers = stream.try_clone().map_err(broke)?;
    let (ended, ends) = channel();
    let glint_ended = ended.clone();
    // Copied as it comes: `io::copy` would hold a line back in a buffered output.
    let no_thread = |name| move |source| ServerError::Thread { name, source };
    std::thread::Builder::new()
        .name("answers".into())
        .spawn(move || glint_ended.send(carry(&mut answers, &mut output)))
        .map_err(no_thread("answers"))?;
    std::thread::Builder::new()
        .name("calls".into())
        .spawn(move || ended.send(carry(&mut input, &mut stream)))
        .map_err(no_thread("calls"))?;
    // Whichever ends first ends both: an agent that closed its input wants no more, and
    // without Glint there is nobody to ask.
    ends.recv()
        .unwrap_or_else(|gone| Err(io::Error::other(gone)))
        .map_err(broke)
}

fn carry(from: &mut impl Read, to: &mut impl Write) -> io::Result<()> {
    let mut piece = [0; 16 * 1024];
    loop {
        match from.read(&mut piece) {
            Ok(0) => return Ok(()),
            Ok(read) => {
                to.write_all(&piece[..read])?;
                to.flush()?;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}
