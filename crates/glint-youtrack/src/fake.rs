//! A stand-in for a YouTrack server in tests: an HTTP server on `127.0.0.1` (a `std::net`
//! listener, one thread per connection) that keeps issues, answers the requests Glint makes
//! about them in the shape the documentation gives, and records every request, headers
//! included. No test of Glint talks to a real YouTrack.
//!
//! ```no_run
//! use glint_youtrack::fake::{FakeIssue, Server, TOKEN};
//! let server = Server::start();
//! server.put(FakeIssue::new("2-1", "ADM-1", "The caret blinks twice"));
//! // … a `Client` of `server.url()` with `TOKEN` asks it …
//! assert!(server.requests().iter().all(|request| request.method == "GET"));
//! ```

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{Value, json};

/// The token the stand-in accepts.
pub const TOKEN: &str = "perm:c3RhbmQtaW4.c2VjcmV0";

/// A longer wait than any test needs: a held answer whose test died goes on after it.
const HANG_GUARD: Duration = Duration::from_secs(60);

/// What the stand-in answers instead of its issues.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// The HTTP status; 0 closes the connection unanswered.
    pub status: u16,
    /// Headers besides `Content-Length` and `Connection`.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Vec<u8>,
}

impl Reply {
    /// A JSON answer.
    pub fn json(status: u16, body: &str) -> Self {
        Self::of(status, "application/json", body.as_bytes().to_vec())
    }

    /// A web page: what another server at the address gives.
    pub fn html(status: u16, body: &str) -> Self {
        Self::of(status, "text/html", body.as_bytes().to_vec())
    }

    /// A redirect to `location`.
    pub fn redirect(location: &str) -> Self {
        Self {
            status: 302,
            headers: vec![("Location".into(), location.into())],
            body: Vec::new(),
        }
    }

    /// No answer: the connection closes, as when a network drops it.
    pub fn hang_up() -> Self {
        Self {
            status: 0,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    fn of(status: u16, kind: &str, body: Vec<u8>) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".into(), kind.into())],
            body,
        }
    }
}

/// One request the stand-in got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// `GET`, …
    pub method: String,
    /// The path with its query, percent-decoded.
    pub path: String,
    /// The headers, names in lower case.
    pub headers: Vec<(String, String)>,
}

impl Request {
    /// The value of the header `name` (in lower case), if the request had it.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.as_str())
    }
}

/// An issue the stand-in keeps.
#[derive(Clone, Debug)]
pub struct FakeIssue {
    entity: String,
    value: Value,
    mine: bool,
    comments: Vec<Value>,
    files: Vec<(Value, Vec<u8>)>,
}

impl FakeIssue {
    /// An open issue assigned to the token's account, In Progress, priority Major.
    pub fn new(entity: &str, id: &str, title: &str) -> Self {
        Self {
            entity: entity.into(),
            value: json!({
                "id": entity, "idReadable": id, "summary": title, "description": "",
                "created": 1_797_900_000_000_i64, "updated": 1_797_928_025_000_i64,
                "resolved": null,
                "reporter": {"login": "jane.doe", "fullName": "Jane Doe", "$type": "User"},
                "customFields": [],
                "$type": "Issue",
            }),
            mine: true,
            comments: Vec::new(),
            files: Vec::new(),
        }
        .field(
            "StateIssueCustomField",
            "state[1]",
            "State",
            json!({"name": "In Progress", "$type": "StateBundleElement"}),
        )
        .field(
            "SingleEnumIssueCustomField",
            "enum[1]",
            "Priority",
            json!({"name": "Major", "$type": "EnumBundleElement"}),
        )
    }

    /// With this description.
    pub fn description(mut self, text: &str) -> Self {
        self.value["description"] = text.into();
        self
    }

    /// Last changed at this moment, in Unix milliseconds.
    pub fn updated(mut self, at: i64) -> Self {
        self.value["updated"] = at.into();
        self
    }

    /// Assigned to somebody else.
    pub fn not_mine(mut self) -> Self {
        self.mine = false;
        self
    }

    /// Resolved, in the state `state`.
    pub fn resolved(self, state: &str) -> Self {
        let mut issue = self.state(state);
        issue.value["resolved"] = issue.value["updated"].clone();
        issue
    }

    /// In the state `state`.
    pub fn state(mut self, state: &str) -> Self {
        if let Some(fields) = self.value["customFields"].as_array_mut() {
            for field in fields {
                if field["$type"] == "StateIssueCustomField" {
                    field["value"]["name"] = state.into();
                }
            }
        }
        self
    }

    /// Under another readable id: moved to another project.
    pub fn moved_to(mut self, id: &str) -> Self {
        self.value["idReadable"] = id.into();
        self
    }

    /// One more custom field, of the API's `$type` and the field type's id.
    pub fn field(mut self, kind: &str, type_id: &str, name: &str, value: Value) -> Self {
        if let Some(fields) = self.value["customFields"].as_array_mut() {
            fields.push(json!({
                "$type": kind, "name": name, "value": value,
                "projectCustomField": {"field": {"name": name, "fieldType": {"id": type_id}}},
            }));
        }
        self
    }

    /// One more comment by Jane Doe.
    pub fn comment(mut self, text: &str, limited: bool) -> Self {
        let n = self.comments.len();
        self.comments.push(json!({
            "id": format!("4-{n}"), "text": text, "deleted": false,
            "created": 1_797_910_000_000_i64 + i64::try_from(n).unwrap_or_default() * 60_000,
            "author": {"login": "jane.doe", "fullName": "Jane Doe"},
            "visibility": {"$type": visibility(limited)},
        }));
        self
    }

    /// One more file with these bytes.
    pub fn file(self, name: &str, bytes: &[u8], limited: bool) -> Self {
        let size = bytes.len() as u64;
        self.file_of_size(name, bytes, size, limited)
    }

    /// One more file whose size the list gives as `size`, whatever `bytes` holds.
    pub fn file_of_size(mut self, name: &str, bytes: &[u8], size: u64, limited: bool) -> Self {
        let n = self.files.len();
        self.files.push((
            json!({
                "id": format!("8-{n}"), "name": name, "size": size, "removed": false,
                "draft": false,
                "url": format!("/api/files/{}-{n}?sign=signed", self.entity),
                "visibility": {"$type": visibility(limited)}, "comment": null,
            }),
            bytes.to_vec(),
        ));
        self
    }
}

fn visibility(limited: bool) -> &'static str {
    if limited {
        "LimitedVisibility"
    } else {
        "UnlimitedVisibility"
    }
}

#[derive(Default)]
struct State {
    issues: Vec<FakeIssue>,
    routes: Vec<(String, Reply)>,
    holds: Vec<(String, Arc<Gate>)>,
    requests: Vec<Request>,
}

/// Holds the answers to some requests until it is opened ([`Server::hold`]).
#[derive(Default)]
pub struct Gate {
    open: Mutex<bool>,
    changed: Condvar,
}

impl Gate {
    /// Lets the held answers go.
    pub fn open(&self) {
        *self.open.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.changed.notify_all();
    }

    fn wait(&self) {
        let open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        drop(
            self.changed
                .wait_timeout_while(open, HANG_GUARD, |open| !*open),
        );
    }
}

/// The stand-in server. It stops when dropped.
pub struct Server {
    origin: String,
    base: String,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
}

impl Server {
    /// A stand-in without issues.
    pub fn start() -> Self {
        Self::start_at("")
    }

    /// A stand-in whose YouTrack is under the path `base` (`/youtrack`).
    pub fn start_at(base: &str) -> Self {
        let listener = match TcpListener::bind("127.0.0.1:0") {
            Ok(listener) => listener,
            Err(error) => panic!("the stand-in server could not listen: {error}"),
        };
        let origin = match listener.local_addr() {
            Ok(address) => format!("http://{address}"),
            Err(error) => panic!("the stand-in server has no address: {error}"),
        };
        let state = Arc::new(Mutex::new(State::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (shared, stopping, path) = (state.clone(), stop.clone(), base.to_owned());
        std::thread::Builder::new()
            .name("glint-youtrack-fake".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if stopping.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    let (shared, path) = (shared.clone(), path.clone());
                    std::thread::Builder::new()
                        .name("glint-youtrack-fake-conn".into())
                        .spawn(move || serve(stream, &path, &shared))
                        .ok();
                }
            })
            .ok();
        Self {
            origin,
            base: base.to_owned(),
            state,
            stop,
        }
    }

    /// Its address, as a person would type it.
    pub fn url(&self) -> String {
        format!("{}{}", self.origin, self.base)
    }

    /// Keeps `issue`, in place of the one with its database id.
    pub fn put(&self, issue: FakeIssue) {
        let mut state = self.lock();
        match state.issues.iter_mut().find(|i| i.entity == issue.entity) {
            Some(known) => *known = issue,
            None => state.issues.push(issue),
        }
    }

    /// Deletes the issue with this database id.
    pub fn delete(&self, entity: &str) {
        self.lock().issues.retain(|issue| issue.entity != entity);
    }

    /// Answers every request whose decoded path (after the base) starts with `prefix` with
    /// `reply`, until [`Server::unroute`].
    pub fn route(&self, prefix: &str, reply: Reply) {
        self.lock().routes.push((prefix.to_owned(), reply));
    }

    /// Takes the replies for `prefix` away.
    pub fn unroute(&self, prefix: &str) {
        self.lock().routes.retain(|(known, _)| known != prefix);
    }

    /// Holds the answers to the requests whose decoded path contains `part` until the gate
    /// is opened.
    pub fn hold(&self, part: &str) -> Arc<Gate> {
        let gate = Arc::new(Gate::default());
        self.lock().holds.push((part.to_owned(), gate.clone()));
        gate
    }

    /// Every request so far, in the order they came.
    pub fn requests(&self) -> Vec<Request> {
        self.lock().requests.clone()
    }

    /// Forgets the requests so far.
    pub fn clear_requests(&self) {
        self.lock().requests.clear();
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for (_, gate) in &self.lock().holds {
            gate.open();
        }
        // Wakes the accept loop so that it sees the flag.
        if let Some(address) = self.origin.strip_prefix("http://") {
            TcpStream::connect(address).ok();
        }
    }
}

fn serve(stream: TcpStream, base: &str, state: &Mutex<State>) {
    stream.set_read_timeout(Some(HANG_GUARD)).ok();
    let Ok(reader) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(reader);
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_owned();
    let path = decode(parts.next().unwrap_or(""));
    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim_end().is_empty() {
            break;
        }
        if let Some((name, value)) = header.trim_end().split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
        }
    }
    let request = Request {
        method,
        path,
        headers,
    };
    let held = {
        let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
        state.requests.push(request.clone());
        state
            .holds
            .iter()
            .find(|(part, _)| request.path.contains(part))
            .map(|(_, gate)| gate.clone())
    };
    if let Some(gate) = held {
        gate.wait();
    }
    let reply = answer(
        &request,
        base,
        &state.lock().unwrap_or_else(|e| e.into_inner()),
    );
    if reply.status == 0 {
        stream.shutdown(std::net::Shutdown::Both).ok();
        return;
    }
    let mut out = stream;
    let mut head = format!("HTTP/1.1 {} Status\r\n", reply.status);
    for (name, value) in &reply.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        reply.body.len()
    ));
    out.write_all(head.as_bytes()).ok();
    out.write_all(&reply.body).ok();
    out.flush().ok();
}

fn answer(request: &Request, base: &str, state: &State) -> Reply {
    let not_here = || Reply::html(404, "<html>Not Found</html>");
    let Some(path) = request.path.strip_prefix(base) else {
        return not_here();
    };
    if let Some((_, reply)) = state.routes.iter().find(|(p, _)| path.starts_with(p)) {
        return reply.clone();
    }
    let Some(rest) = path.strip_prefix("/api") else {
        return not_here();
    };
    if let Some(name) = rest.strip_prefix("/files/") {
        let bytes = state
            .issues
            .iter()
            .flat_map(|issue| &issue.files)
            .find(|(file, _)| {
                file["url"]
                    .as_str()
                    .is_some_and(|url| url.ends_with(&format!("/files/{name}")))
            });
        return match bytes {
            Some((_, bytes)) => Reply::of(200, "application/octet-stream", bytes.clone()),
            None => not_here(),
        };
    }
    if request.header("authorization") != Some(&format!("Bearer {TOKEN}")) {
        return Reply::json(
            401,
            r#"{"error":"Unauthorized","error_description":"Not logged in"}"#,
        );
    }
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let parameter = |name: &str| {
        query
            .split('&')
            .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
            .unwrap_or_default()
    };
    let skip: usize = parameter("$skip").parse().unwrap_or(0);
    // Without `$top` most of YouTrack's lists give 42.
    let top: usize = parameter("$top").parse().unwrap_or(42);
    let page = |all: Vec<Value>| {
        let some: Vec<Value> = all.into_iter().skip(skip).take(top).collect();
        Reply::json(200, &Value::Array(some).to_string())
    };
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let find = |id: &str| {
        state
            .issues
            .iter()
            .find(|issue| issue.entity == id || issue.value["idReadable"] == id)
    };
    let missing = || {
        Reply::json(
            404,
            r#"{"error":"Not Found","error_description":"Entity with id not found"}"#,
        )
    };
    match segments.as_slice() {
        ["users", "me"] => Reply::json(
            200,
            r#"{"id":"1-2","login":"anna","fullName":"Anna Example","guest":false,"$type":"Me"}"#,
        ),
        ["issues"] => page(found(&state.issues, parameter("query"))),
        ["issues", id] => match find(id) {
            Some(issue) => Reply::json(200, &issue.value.to_string()),
            None => missing(),
        },
        ["issues", id, "comments"] => match find(id) {
            Some(issue) => page(issue.comments.clone()),
            None => missing(),
        },
        ["issues", id, "attachments"] => match find(id) {
            Some(issue) => {
                let files = issue.files.iter().map(|(file, _)| {
                    let mut file = file.clone();
                    // The address in the list already has the base path.
                    file["url"] =
                        format!("{base}{}", file["url"].as_str().unwrap_or_default()).into();
                    file
                });
                page(files.collect())
            }
            None => missing(),
        },
        _ => missing(),
    }
}

/// The issues of a query, newest change first. It knows what Glint's tests ask: `issue ID:`
/// with a list, `for: me`, `#Unresolved`, `project: X`, and words of the title.
fn found(issues: &[FakeIssue], query: &str) -> Vec<Value> {
    let query = query.split("sort by:").next().unwrap_or_default().trim();
    let mut some: Vec<&FakeIssue> = if let Some(ids) = query.strip_prefix("issue ID:") {
        let ids: Vec<&str> = ids.split(',').map(str::trim).collect();
        issues
            .iter()
            .filter(|issue| ids.iter().any(|id| issue.value["idReadable"] == *id))
            .collect()
    } else {
        let words: Vec<&str> = query.split_whitespace().collect();
        issues
            .iter()
            .filter(|issue| {
                words.iter().enumerate().all(|(at, word)| {
                    let after = at.checked_sub(1).and_then(|at| words.get(at));
                    match (after.copied(), *word) {
                        (_, "for:" | "project:") => true,
                        (Some("for:"), "me") => issue.mine,
                        (Some("project:"), project) => issue.value["idReadable"]
                            .as_str()
                            .is_some_and(|id| id.starts_with(&format!("{project}-"))),
                        (_, "#Unresolved") => issue.value["resolved"].is_null(),
                        (_, word) => issue.value["summary"]
                            .as_str()
                            .unwrap_or_default()
                            .to_lowercase()
                            .contains(&word.to_lowercase()),
                    }
                })
            })
            .collect()
    };
    some.sort_by_key(|issue| std::cmp::Reverse(issue.value["updated"].as_i64()));
    some.into_iter().map(|issue| issue.value.clone()).collect()
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let byte = (bytes[at] == b'%')
            .then(|| text.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match byte {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
