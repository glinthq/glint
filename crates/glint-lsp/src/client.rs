//! A connection to one language server: its process (or any pair of pipes),
//! one ordered outbox, the requests waiting for answers, and the server's own
//! messages handed to a handler.
//!
//! Three threads per connection, as `glint-agent` runs its CLIs: one writes
//! the outbox in order, one reads stdout (answers complete their
//! [`Response`]; requests and notifications go to the handler), one keeps the
//! end of stderr for "could not start" messages.
//!
//! - **Ordering.** A message takes its place in the outbox when it is sent
//!   (a request when [`Client::request`] is called, not when its answer is
//!   awaited), so a request made right after an edit reaches the server after
//!   the edit's `didChange`.
//! - **The initialize gate.** Until [`Client::release`], only messages sent
//!   with the `_now` variants go out (`initialize`, `initialized`, answers to
//!   the server); everything else waits in order, as the protocol asks.
//! - **Cancelling.** A [`Response`] dropped before its answer came sends
//!   `$/cancelRequest`; an answer nobody waits for any more is dropped.
//! - **Answers to the server.** A request the handler does not answer is
//!   answered with an error when its [`Responder`] is dropped: a server is
//!   never left waiting (several block their start-up until answered).

use std::collections::HashMap;
use std::fmt;
use std::io::{BufRead, BufReader, Read, Write};
use std::marker::PhantomData;
use std::pin::Pin;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::framing;
use crate::rpc::{Message, RequestId, ResponseError, codes};
use crate::signal::lock;

/// How much of the end of stderr is kept.
const STDERR_TAIL: usize = 8 * 1024;

/// The pipes of a server: usually its process's stdio.
pub struct Transport {
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
    stderr: Option<Box<dyn Read + Send>>,
    child: Option<Child>,
}

impl Transport {
    /// Starts `command` with piped stdin, stdout and stderr.
    pub fn spawn(mut command: Command) -> std::io::Result<Self> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // One program at a time (glint_platform::process::Spawn): on macOS a
        // program started at the same moment would take the server's pipes.
        let mut child = glint_platform::process::Spawn::spawn_alone(&mut command)?;
        let missing = || std::io::Error::other("a pipe of the server is missing");
        let writer = child.stdin.take().ok_or_else(missing)?;
        let reader = child.stdout.take().ok_or_else(missing)?;
        let stderr = child.stderr.take();
        Ok(Self {
            reader: Box::new(reader),
            writer: Box::new(writer),
            stderr: stderr.map(|s| Box::new(s) as Box<dyn Read + Send>),
            child: Some(child),
        })
    }

    /// Any pair of pipes (an in-process server, a test).
    pub fn pipes(reader: impl Read + Send + 'static, writer: impl Write + Send + 'static) -> Self {
        Self {
            reader: Box::new(reader),
            writer: Box::new(writer),
            stderr: None,
            child: None,
        }
    }
}

/// How a connection ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Exit {
    /// The process's exit code (`None`: killed by a signal, or not a process).
    pub code: Option<i32>,
    /// The end of what it wrote to stderr.
    pub stderr: String,
}

/// What the server sent that is not an answer.
pub enum Incoming {
    /// A request: answer it through `reply`.
    Request {
        /// The method (`workspace/configuration`).
        method: String,
        /// Its params.
        params: Value,
        /// Answers it.
        reply: Responder,
    },
    /// A notification.
    Notification {
        /// The method (`textDocument/publishDiagnostics`).
        method: String,
        /// Its params.
        params: Value,
    },
    /// The connection ended (the server exited or closed its output).
    Closed(Exit),
}

/// Why a request got no result.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// No answer in time.
    Timeout {
        /// The request's method.
        method: String,
    },
    /// The server is gone.
    Exited,
    /// The server answered with an error.
    Server(ResponseError),
    /// The answer did not have the expected shape.
    Json {
        /// The request's method.
        method: String,
        /// What did not fit.
        message: String,
    },
    /// The server is still starting.
    NotReady,
    /// The server does not offer this.
    Unsupported,
}

impl Error {
    /// The server says the document changed under the request
    /// (`ContentModified`) or cancelled it: not worth telling anyone.
    pub fn is_benign(&self) -> bool {
        matches!(
            self,
            Error::Server(ResponseError {
                code: codes::CONTENT_MODIFIED | codes::SERVER_CANCELLED | codes::REQUEST_CANCELLED,
                ..
            })
        )
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Timeout { method } => write!(f, "{method}: no answer in time"),
            Error::Exited => write!(f, "the language server exited"),
            Error::Server(error) => write!(f, "{error}"),
            Error::Json { method, message } => write!(f, "{method}: unexpected answer ({message})"),
            Error::NotReady => write!(f, "the language server is starting"),
            Error::Unsupported => write!(f, "the language server does not offer this"),
        }
    }
}

impl std::error::Error for Error {}

enum Outgoing {
    Message { body: Vec<u8>, gated: bool },
    Release,
    Close,
}

/// Where an answer lands.
struct Slot {
    state: Mutex<SlotState>,
    ready: Condvar,
}

enum SlotState {
    Waiting(Option<Waker>),
    Done(Result<Value, Error>),
    Taken,
}

impl Slot {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(SlotState::Waiting(None)),
            ready: Condvar::new(),
        })
    }

    fn complete(&self, result: Result<Value, Error>) {
        let waker = {
            let mut state = lock(&self.state);
            match std::mem::replace(&mut *state, SlotState::Done(result)) {
                SlotState::Waiting(waker) => waker,
                // Already answered: keep the first answer.
                done => {
                    *state = done;
                    None
                }
            }
        };
        self.ready.notify_all();
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

struct Inner {
    name: String,
    outbox: Sender<Outgoing>,
    pending: Mutex<HashMap<RequestId, Arc<Slot>>>,
    closed: AtomicBool,
    next_id: AtomicI64,
    child: Arc<Mutex<Option<Child>>>,
    pid: Option<u32>,
    stderr: Arc<Mutex<String>>,
}

impl Inner {
    fn send(&self, message: &Message, gated: bool) {
        let body = message.to_bytes();
        self.outbox.send(Outgoing::Message { body, gated }).ok();
    }

    fn complete(&self, id: &RequestId, result: Result<Value, Error>) {
        // Nobody waits for it any more (cancelled, timed out): dropped.
        let slot = lock(&self.pending).remove(id);
        if let Some(slot) = slot {
            slot.complete(result);
        }
    }

    /// The connection ended: every waiting request fails.
    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        for (_, slot) in lock(&self.pending).drain() {
            slot.complete(Err(Error::Exited));
        }
        self.outbox.send(Outgoing::Close).ok();
    }

    fn kill(&self) {
        if let Some(child) = lock(&self.child).as_mut() {
            glint_platform::process::kill_tree(child);
        }
    }
}

impl Drop for Inner {
    /// The owner let go without [`Client::shutdown`]: the server is asked to
    /// leave, then killed if it is still there a moment later. Never blocks.
    fn drop(&mut self) {
        if self.closed.load(Ordering::SeqCst) {
            return;
        }
        let shutdown = Message::Request {
            id: RequestId::Str("glint-shutdown".into()),
            method: "shutdown".into(),
            params: Value::Null,
        };
        let exit = Message::Notification {
            method: "exit".into(),
            params: Value::Null,
        };
        for message in [shutdown, exit] {
            self.outbox
                .send(Outgoing::Message {
                    body: message.to_bytes(),
                    gated: false,
                })
                .ok();
        }
        self.outbox.send(Outgoing::Close).ok();
        let child = self.child.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("glint-lsp-reap".into())
            .spawn(move || {
                std::thread::sleep(Duration::from_secs(2));
                if let Some(child) = lock(&child).as_mut()
                    && matches!(child.try_wait(), Ok(None))
                {
                    glint_platform::process::kill_tree(child);
                }
            })
        {
            log::warn!("could not start a thread: {error}");
        }
    }
}

/// Answers one request of the server. Dropped unanswered, it answers with an
/// error.
pub struct Responder {
    id: Option<RequestId>,
    outbox: Sender<Outgoing>,
}

impl Responder {
    /// Answers with `result`.
    pub fn send(mut self, result: Result<Value, ResponseError>) {
        if let Some(id) = self.id.take() {
            let message = Message::Response { id, result };
            self.outbox
                .send(Outgoing::Message {
                    body: message.to_bytes(),
                    gated: false,
                })
                .ok();
        }
    }

    /// Answers with a result.
    pub fn ok(self, value: Value) {
        self.send(Ok(value));
    }
}

impl Drop for Responder {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            let message = Message::Response {
                id,
                result: Err(ResponseError::new(
                    codes::METHOD_NOT_FOUND,
                    "not handled by Glint",
                )),
            };
            self.outbox
                .send(Outgoing::Message {
                    body: message.to_bytes(),
                    gated: false,
                })
                .ok();
        }
    }
}

/// A connection. Cheap to clone; when the last clone goes, the server is
/// asked to exit (see [`Client::shutdown`] for the orderly way).
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

impl Client {
    /// Starts the threads of a connection over `transport`. `handler` runs on
    /// the reader thread for each request and notification of the server, and
    /// once with [`Incoming::Closed`] at the end.
    pub fn start(
        name: &str,
        transport: Transport,
        mut handler: impl FnMut(Incoming) + Send + 'static,
    ) -> Client {
        let Transport {
            reader,
            writer,
            stderr,
            child,
        } = transport;
        let (outbox, received) = mpsc::channel::<Outgoing>();
        let pid = child.as_ref().map(Child::id);
        let child = Arc::new(Mutex::new(child));
        let tail = Arc::new(Mutex::new(String::new()));
        let inner = Arc::new(Inner {
            name: name.to_string(),
            outbox: outbox.clone(),
            pending: Mutex::new(HashMap::new()),
            closed: AtomicBool::new(false),
            next_id: AtomicI64::new(1),
            child: child.clone(),
            pid,
            stderr: tail.clone(),
        });

        let thread = |what: &str| format!("glint-lsp-{what}");
        let label = name.to_string();
        if let Err(error) = std::thread::Builder::new()
            .name(thread("write"))
            .spawn(move || write_loop(&label, writer, received))
        {
            log::warn!("could not start a thread: {error}");
        }

        let stderr_done = stderr.and_then(|stderr| {
            let tail = tail.clone();
            let label = name.to_string();
            std::thread::Builder::new()
                .name(thread("stderr"))
                .spawn(move || {
                    let mut lines = BufReader::new(stderr);
                    let mut line = Vec::new();
                    while lines.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                        let text = String::from_utf8_lossy(&line);
                        log::debug!("{label}: {}", text.trim_end());
                        let mut tail = lock(&tail);
                        tail.push_str(&text);
                        if tail.len() > STDERR_TAIL {
                            let mut cut = tail.len() - STDERR_TAIL;
                            while !tail.is_char_boundary(cut) {
                                cut += 1;
                            }
                            tail.drain(..cut);
                        }
                        line.clear();
                    }
                })
                .ok()
        });

        let weak = Arc::downgrade(&inner);
        let label = name.to_string();
        if let Err(error) = std::thread::Builder::new()
            .name(thread("read"))
            .spawn(move || {
                read_loop(&label, reader, &weak, &outbox, &mut handler);
                if let Some(inner) = weak.upgrade() {
                    inner.close();
                }
                let code = reap(&child);
                // stderr ends with the process; a child of the server that
                // still holds it open is not waited for.
                if let Some(done) = stderr_done {
                    let deadline = Instant::now() + Duration::from_millis(300);
                    while !done.is_finished() && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
                let stderr = lock(&tail).trim().to_string();
                handler(Incoming::Closed(Exit { code, stderr }));
            })
        {
            log::warn!("could not start a thread: {error}");
        }
        Client { inner }
    }

    /// The server's name (for logs).
    pub fn name(&self) -> &str {
        &self.inner.name
    }

    /// Sends a request; the answer comes through the returned [`Response`].
    /// Held back until [`Client::release`].
    pub fn request<T: DeserializeOwned>(&self, method: &str, params: Value) -> Response<T> {
        self.request_with(method, params, true)
    }

    /// Sends a request at once, before [`Client::release`] (`initialize`,
    /// `shutdown`).
    pub fn request_now<T: DeserializeOwned>(&self, method: &str, params: Value) -> Response<T> {
        self.request_with(method, params, false)
    }

    fn request_with<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Value,
        gated: bool,
    ) -> Response<T> {
        let id = RequestId::Int(self.inner.next_id.fetch_add(1, Ordering::SeqCst));
        let slot = Slot::new();
        if self.is_closed() {
            slot.complete(Err(Error::Exited));
        } else {
            lock(&self.inner.pending).insert(id.clone(), slot.clone());
            let message = Message::Request {
                id: id.clone(),
                method: method.to_string(),
                params,
            };
            self.inner.send(&message, gated);
        }
        Response {
            id,
            method: method.to_string(),
            slot,
            inner: Arc::downgrade(&self.inner),
            finished: false,
            _result: PhantomData,
        }
    }

    /// Sends a notification. Held back until [`Client::release`].
    pub fn notify(&self, method: &str, params: Value) {
        self.notify_with(method, params, true);
    }

    /// Sends a notification at once (`initialized`, `exit`).
    pub fn notify_now(&self, method: &str, params: Value) {
        self.notify_with(method, params, false);
    }

    fn notify_with(&self, method: &str, params: Value, gated: bool) {
        let message = Message::Notification {
            method: method.to_string(),
            params,
        };
        self.inner.send(&message, gated);
    }

    /// Opens the initialize gate: what was held back goes out, in order.
    pub fn release(&self) {
        self.inner.outbox.send(Outgoing::Release).ok();
    }

    /// Whether the connection ended.
    pub fn is_closed(&self) -> bool {
        self.inner.closed.load(Ordering::SeqCst)
    }

    /// The server's process id, if it is a process.
    pub fn pid(&self) -> Option<u32> {
        self.inner.pid
    }

    /// The end of what the server wrote to stderr.
    pub fn stderr_tail(&self) -> String {
        lock(&self.inner.stderr).trim().to_string()
    }

    /// Kills the server (and what it started).
    pub fn kill(&self) {
        self.inner.kill();
    }

    /// The orderly end: `shutdown` (answered within `grace`), `exit`, its
    /// input closed, then killed if it is still there after `grace`. Blocks:
    /// not on the UI thread.
    pub fn shutdown(&self, grace: Duration) {
        if self.is_closed() {
            return;
        }
        let answer: Response<Value> = self.request_now("shutdown", Value::Null);
        if let Err(error) = answer.wait(grace) {
            log::warn!("could not wait for a process: {error}");
        }
        self.notify_now("exit", Value::Null);
        self.inner.outbox.send(Outgoing::Close).ok();
        let deadline = Instant::now() + grace;
        while !self.is_closed() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        if !self.is_closed() {
            self.kill();
        }
    }
}

fn write_loop(name: &str, mut writer: Box<dyn Write + Send>, received: mpsc::Receiver<Outgoing>) {
    let mut open = false;
    let mut held: Vec<Vec<u8>> = Vec::new();
    let mut broken = false;
    let mut write = |body: &[u8], broken: &mut bool| {
        if !*broken && let Err(error) = framing::write_message(&mut writer, body) {
            log::debug!("{name}: no longer reads its input ({error})");
            *broken = true;
        }
    };
    for message in received {
        match message {
            Outgoing::Message { body, gated } if gated && !open => held.push(body),
            Outgoing::Message { body, .. } => write(&body, &mut broken),
            Outgoing::Release => {
                open = true;
                for body in held.drain(..) {
                    write(&body, &mut broken);
                }
            }
            Outgoing::Close => break,
        }
    }
    // Dropping the writer closes the server's input.
}

fn read_loop(
    name: &str,
    reader: Box<dyn Read + Send>,
    inner: &Weak<Inner>,
    outbox: &Sender<Outgoing>,
    handler: &mut impl FnMut(Incoming),
) {
    let mut reader = BufReader::new(reader);
    loop {
        let body = match framing::read_message(&mut reader) {
            Ok(Some(body)) => body,
            Ok(None) => return,
            Err(error) => {
                log::warn!("{name}: unreadable output ({error})");
                return;
            }
        };
        match Message::parse(&body) {
            Ok(Message::Response { id, result }) => {
                if let Some(inner) = inner.upgrade() {
                    inner.complete(&id, result.map_err(Error::Server));
                }
            }
            Ok(Message::Request { id, method, params }) => handler(Incoming::Request {
                method,
                params,
                reply: Responder {
                    id: Some(id),
                    outbox: outbox.clone(),
                },
            }),
            // Our answers are sent at once: nothing to cancel.
            Ok(Message::Notification { method, .. }) if method == "$/cancelRequest" => {}
            Ok(Message::Notification { method, params }) => {
                handler(Incoming::Notification { method, params })
            }
            Err(error) => log::warn!("{name}: skipped a message ({error})"),
        }
    }
}

/// Waits a moment for the process to end after its output closed, then
/// kills it.
fn reap(child: &Mutex<Option<Child>>) -> Option<i32> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let mut guard = lock(child);
        let process = guard.as_mut()?;
        match process.try_wait() {
            Ok(Some(status)) => return status.code(),
            Ok(None) if Instant::now() < deadline => {}
            _ => {
                glint_platform::process::kill_tree(process);
                return process.wait().ok().and_then(|status| status.code());
            }
        }
        drop(guard);
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The answer to a request. Await it, or [`Response::wait`] for it on a
/// background thread. Dropped before the answer came, it cancels the request.
pub struct Response<T> {
    id: RequestId,
    method: String,
    slot: Arc<Slot>,
    inner: Weak<Inner>,
    finished: bool,
    _result: PhantomData<fn() -> T>,
}

impl<T: DeserializeOwned> Response<T> {
    /// The request's id.
    pub fn id(&self) -> &RequestId {
        &self.id
    }

    fn parse(&mut self, result: Result<Value, Error>) -> Result<T, Error> {
        self.finished = true;
        let value = result?;
        serde_json::from_value(value).map_err(|error| Error::Json {
            method: self.method.clone(),
            message: error.to_string(),
        })
    }

    /// Blocks until the answer comes, or `timeout` passes (then the request
    /// is cancelled).
    pub fn wait(mut self, timeout: Duration) -> Result<T, Error> {
        let deadline = Instant::now() + timeout;
        let slot = self.slot.clone();
        let mut state = lock(&slot.state);
        loop {
            if matches!(*state, SlotState::Done(_))
                && let SlotState::Done(result) = std::mem::replace(&mut *state, SlotState::Taken)
            {
                drop(state);
                return self.parse(result);
            }
            let now = Instant::now();
            if now >= deadline {
                drop(state);
                return Err(Error::Timeout {
                    method: self.method.clone(),
                });
            }
            state = slot
                .ready
                .wait_timeout(state, deadline - now)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }
}

impl<T: DeserializeOwned> std::future::Future for Response<T> {
    type Output = Result<T, Error>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let slot = self.slot.clone();
        let mut state = lock(&slot.state);
        match std::mem::replace(&mut *state, SlotState::Taken) {
            SlotState::Done(result) => {
                drop(state);
                Poll::Ready(self.parse(result))
            }
            SlotState::Waiting(_) => {
                *state = SlotState::Waiting(Some(cx.waker().clone()));
                Poll::Pending
            }
            SlotState::Taken => {
                drop(state);
                Poll::Ready(Err(Error::Exited))
            }
        }
    }
}

impl<T> Drop for Response<T> {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        if let Some(inner) = self.inner.upgrade()
            && lock(&inner.pending).remove(&self.id).is_some()
        {
            let cancel = Message::Notification {
                method: "$/cancelRequest".into(),
                params: json!({ "id": self.id }),
            };
            inner.send(&cancel, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_platform::timing::HANG_GUARD;
    use std::io::PipeReader;

    /// A scripted peer on the other end of the pipes: reads what the client
    /// writes, answers through `respond`.
    struct Peer {
        reader: BufReader<PipeReader>,
        writer: std::io::PipeWriter,
    }

    impl Peer {
        fn read(&mut self) -> Message {
            let body = framing::read_message(&mut self.reader)
                .expect("reads")
                .expect("a message");
            Message::parse(&body).expect("parses")
        }

        fn write(&mut self, message: &Message) {
            framing::write_message(&mut self.writer, &message.to_bytes()).expect("writes");
        }
    }

    fn connect(handler: impl FnMut(Incoming) + Send + 'static) -> (Client, Peer) {
        let (client_read, peer_write) = std::io::pipe().expect("pipe");
        let (peer_read, client_write) = std::io::pipe().expect("pipe");
        let client = Client::start("test", Transport::pipes(client_read, client_write), handler);
        let peer = Peer {
            reader: BufReader::new(peer_read),
            writer: peer_write,
        };
        (client, peer)
    }

    fn method(message: &Message) -> &str {
        match message {
            Message::Request { method, .. } | Message::Notification { method, .. } => method,
            Message::Response { .. } => "<response>",
        }
    }

    /// Answers in any order find their requests, one that nobody waits for any more is dropped,
    /// and a server that never answers ends the wait in time.
    #[test]
    fn answers_reach_their_requests_and_silence_ends_in_time() {
        let (client, mut peer) = connect(|_| {});
        client.release();
        let a: Response<i32> = client.request("a", Value::Null);
        let b: Response<String> = client.request("b", Value::Null);
        let c: Response<Value> = client.request("c", Value::Null);
        let wrong: Response<Vec<u32>> = client.request("wrong", Value::Null);
        let ids: Vec<RequestId> = (0..4)
            .map(|_| match peer.read() {
                Message::Request { id, .. } => id,
                other => panic!("{other:?}"),
            })
            .collect();
        drop(c);
        assert_eq!(method(&peer.read()), "$/cancelRequest");
        let modified = ResponseError::new(codes::CONTENT_MODIFIED, "modified");
        for (id, result) in [
            (3, Ok(json!({"not": "a list"}))),
            (2, Ok(json!("late"))),
            (1, Ok(json!("bee"))),
            (0, Err(modified)),
        ] {
            let id = ids[id].clone();
            peer.write(&Message::Response { id, result });
        }
        assert_eq!(b.wait(HANG_GUARD), Ok("bee".to_string()));
        let error = a.wait(HANG_GUARD).expect_err("an error");
        assert!(error.is_benign(), "{error:?}");
        assert!(matches!(wrong.wait(HANG_GUARD), Err(Error::Json { .. })));

        let silent: Response<Value> = client.request("silent", Value::Null);
        peer.read();
        // The wait's own timeout is what this part is about, and the server never
        // answers: not a hang guard.
        let answer = silent.wait(Duration::from_millis(50));
        let silence = matches!(&answer, Err(Error::Timeout { method }) if method == "silent");
        assert!(silence, "{answer:?}");
        assert_eq!(method(&peer.read()), "$/cancelRequest");
    }

    #[test]
    fn server_requests_are_always_answered_and_the_end_fails_what_waits() {
        let (seen, saw) = mpsc::channel::<String>();
        let (client, mut peer) = connect(move |incoming| match incoming {
            Incoming::Request { method, reply, .. } if method == "workspace/configuration" => {
                reply.ok(json!([{"a": 1}]));
            }
            // Dropped unanswered: an error goes back.
            Incoming::Request { method, .. } => seen.send(method).expect("send"),
            Incoming::Notification { method, .. } => seen.send(method).expect("send"),
            Incoming::Closed(exit) => seen.send(format!("closed {:?}", exit.code)).expect("send"),
        });
        peer.write(&Message::Request {
            id: RequestId::Str("c1".into()),
            method: "workspace/configuration".into(),
            params: json!({"items": [{"section": "a"}]}),
        });
        peer.write(&Message::Request {
            id: RequestId::Int(7),
            method: "custom/thing".into(),
            params: Value::Null,
        });
        peer.write(&Message::Notification {
            method: "window/logMessage".into(),
            params: json!({"type": 4, "message": "hi"}),
        });
        assert_eq!(
            peer.read(),
            Message::Response {
                id: RequestId::Str("c1".into()),
                result: Ok(json!([{"a": 1}])),
            }
        );
        let Message::Response { id, result } = peer.read() else {
            panic!("a response")
        };
        assert_eq!(id, RequestId::Int(7));
        assert_eq!(result.expect_err("an error").code, codes::METHOD_NOT_FOUND);
        assert_eq!(saw.recv().expect("seen"), "custom/thing");
        assert_eq!(saw.recv().expect("seen"), "window/logMessage");

        client.release();
        let waiting: Response<Value> = client.request("never", Value::Null);
        let _ = peer.read();
        drop(peer);
        assert_eq!(waiting.wait(HANG_GUARD), Err(Error::Exited));
        assert_eq!(saw.recv().expect("closed"), "closed None");
        assert!(client.is_closed());
        let after: Response<Value> = client.request("after", Value::Null);
        assert_eq!(after.wait(HANG_GUARD), Err(Error::Exited));
    }
}
