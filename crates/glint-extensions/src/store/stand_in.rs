//! A stand-in store on this machine, for tests here and in the app: it serves `/index.json` and
//! `/a/<id>-<version>.tar.gz` as `extensions.tryglint.dev` does, signs its index with a test key of
//! its own, counts what was asked, holds an archive half-way, serves other bytes than it published,
//! or answers every request with an error. It keeps reviews as the store's worker does, and stands
//! in for GitHub's sign-in as well.
//!
//! ```no_run
//! use glint_extensions::store::stand_in::StoreStandIn;
//! let store = StoreStandIn::start().expect("a port on this machine");
//! store
//!     .publish(&[("glint-extension.json", br#"{ "id": "notes" }"#.as_slice())])
//!     .expect("published");
//! let source = store.store(); // its address and its public key
//! # let _ = source;
//! ```

use std::collections::BTreeMap;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{Value, json};

use super::Store;
use super::index::{Index, Publisher, Source, Time, Withdrawn, signed_file, verify};
use super::key::SecretKey;
use super::publish::{self, Built};

#[derive(Default)]
struct State {
    built: Vec<Built>,
    archives: BTreeMap<String, Vec<u8>>,
    withdrawn: Vec<Withdrawn>,
    sequence: u64,
    clock: Option<Time>,
    index: String,
    raw: Option<String>,
    requests: Vec<Asked>,
    offline: bool,
    /// Its worker has no database: no counts, no reviews.
    no_reviews: bool,
    installs: BTreeMap<String, u64>,
    reviews: Vec<Written>,
    /// Who reported which review.
    reports: Vec<(String, u64)>,
    /// The accounts GitHub knows, by login: how many days old each is.
    accounts: BTreeMap<String, u64>,
    sign_in: SignInState,
}

/// Where the sign-in under way is.
#[derive(Clone, Default)]
enum SignInState {
    #[default]
    Waiting,
    Approved(String),
    Denied,
}

/// A request the stand-in got.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    /// Its method and path: `GET /index.json`.
    pub line: String,
    /// Its `Authorization` header, if it had one.
    pub authorization: Option<String>,
    /// Its body.
    pub body: String,
}

/// A review the stand-in keeps.
struct Written {
    id: u64,
    extension: String,
    login: String,
    stars: u64,
    text: String,
    edited: bool,
    hidden: bool,
}

impl Written {
    fn json(&self) -> Value {
        json!({
            "id": self.id.to_string(), "login": self.login, "stars": self.stars,
            "text": self.text, "written": "2026-12-01T10:00:00.000Z",
            "edited": self.edited.then_some("2026-12-02T10:00:00.000Z"),
        })
    }

    /// As its author is shown it.
    fn own_json(&self) -> Value {
        let mut review = self.json();
        review["hidden"] = self.hidden.into();
        review
    }
}

/// The stand-in store. It stops when dropped.
pub struct StoreStandIn {
    base: String,
    key: SecretKey,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    port: u16,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl StoreStandIn {
    /// Starts it on a free port of `127.0.0.1`, with a new test key and an
    /// empty index.
    pub fn start() -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let base = format!("http://127.0.0.1:{port}");
        let key = SecretKey::generate().map_err(std::io::Error::other)?;
        let state = Arc::new(Mutex::new(State::default()));
        let stop = Arc::new(AtomicBool::new(false));
        {
            let (state, stop) = (state.clone(), stop.clone());
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    let state = state.clone();
                    std::thread::spawn(move || serve(stream, &state));
                }
            });
        }
        let stand_in = Self {
            base,
            key,
            state,
            stop,
            port,
        };
        stand_in.sign();
        Ok(stand_in)
    }

    /// The store it stands in for: its address and its public key.
    pub fn store(&self) -> Store {
        Store {
            sign_in: Some(super::reviews::SignIn {
                github: self.base.clone(),
                client_id: "stand-in-app".into(),
            }),
            ..Store::new(self.base.clone(), self.key.public_key())
        }
    }

    /// Its address.
    pub fn url(&self) -> &str {
        &self.base
    }

    /// Its signing key.
    pub fn key(&self) -> &SecretKey {
        &self.key
    }

    /// Signs the index again: the next sequence, published at the clock.
    pub fn sign(&self) {
        let mut state = lock(&self.state);
        state.sequence += 1;
        let now = state.clock.unwrap_or_else(Time::now);
        let payload = publish::payload(
            None,
            &state.built,
            &state.withdrawn,
            state.sequence,
            now,
            &self.base,
        );
        state.index = signed_file(&payload, &self.key);
    }

    /// Publishes an extension made of `files` (paths and bytes; one is
    /// `glint-extension.json`) by Glint's own publisher, and signs the index
    /// again.
    pub fn publish(&self, files: &[(&str, &[u8])]) -> Result<(), super::publish::Error> {
        self.publish_sized(files, &[])
    }

    /// [`Self::publish`] with the sizes of its downloads for some systems
    /// (download, system, bytes), as the registry's CI measures them.
    pub fn publish_sized(
        &self,
        files: &[(&str, &[u8])],
        sizes: &[(&str, &str, u64)],
    ) -> Result<(), super::publish::Error> {
        let mut sorted: Vec<(String, Vec<u8>, bool)> = files
            .iter()
            .map(|(path, bytes)| (path.to_string(), bytes.to_vec(), false))
            .collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        let text = sorted
            .iter()
            .find(|(path, ..)| path == crate::glint::manifest::FILE)
            .map(|(_, bytes, _)| String::from_utf8_lossy(bytes).into_owned())
            .ok_or("no glint-extension.json")?;
        let manifest: Value = crate::json::parse(&text)?;
        let field = |key: &str| {
            manifest
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let (id, version, publisher) = (field("id"), field("version"), field("publisher"));
        let archive = publish::archive_of(&sorted)?;
        let mut downloads: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
        for (name, system, bytes) in sizes {
            downloads
                .entry(name.to_string())
                .or_default()
                .insert(system.to_string(), *bytes);
        }
        let file = publish::archive_name(&id, &version);
        let built = Built {
            id: id.clone(),
            by_glint: publisher == publish::GLINT,
            publisher: Publisher {
                github: if publisher == publish::GLINT {
                    publish::GLINT_GITHUB.to_string()
                } else {
                    publisher.clone()
                },
                name: publisher,
            },
            manifest,
            file: file.clone(),
            size: archive.len() as u64,
            sha256: publish::sha256_hex(&archive),
            source: Source {
                repository: "https://github.com/glinthq/extensions".into(),
                commit: "0000000".into(),
                path: format!("glint/{id}"),
            },
            published: lock(&self.state).clock.unwrap_or_else(Time::now),
            downloads,
        };
        {
            let mut state = lock(&self.state);
            state.built.retain(|b| b.file != file);
            state.built.push(built);
            state.archives.insert(file, archive);
        }
        self.sign();
        Ok(())
    }

    /// Withdraws `versions` (or `*`) of `id` for `reason`, and signs the
    /// index again.
    pub fn withdraw(&self, id: &str, versions: &[&str], reason: &str) {
        lock(&self.state).withdrawn.push(Withdrawn {
            id: id.into(),
            versions: versions.iter().map(|v| v.to_string()).collect(),
            reason: reason.into(),
            date: "2026-12-03".into(),
        });
        self.sign();
    }

    /// From now on the index is published at `now` (an expired one, say).
    pub fn set_clock(&self, now: Time) {
        lock(&self.state).clock = Some(now);
    }

    /// Serves `text` as the index file as it is (a forged or an older one),
    /// or the signed index again (`None`).
    pub fn serve_index_text(&self, text: Option<String>) {
        lock(&self.state).raw = text;
    }

    /// The index file it serves now.
    pub fn index_text(&self) -> String {
        let state = lock(&self.state);
        state.raw.clone().unwrap_or_else(|| state.index.clone())
    }

    /// The index it serves now, read.
    pub fn fresh_index(&self) -> Index {
        verify(&self.index_text(), &self.key.public_key())
            .unwrap_or_else(|refused| panic!("the stand-in's index: {refused}"))
    }

    /// Serves `bytes` for the archive of `id` at `version`, which the index
    /// does not vouch for.
    pub fn serve_other_archive(&self, id: &str, version: &str, bytes: Vec<u8>) {
        lock(&self.state)
            .archives
            .insert(publish::archive_name(id, version), bytes);
    }

    /// What was asked of it so far, in order: `GET /index.json`.
    pub fn requests(&self) -> Vec<String> {
        self.asked().into_iter().map(|asked| asked.line).collect()
    }

    /// The same with what each request carried.
    pub fn asked(&self) -> Vec<Asked> {
        lock(&self.state).requests.clone()
    }

    /// The installs `/stats.json` gives for `extension`.
    pub fn set_installs(&self, extension: &str, installs: u64) {
        lock(&self.state)
            .installs
            .insert(extension.into(), installs);
    }

    /// Adds `login`'s review of `extension` and gives its id.
    pub fn add_review(&self, extension: &str, login: &str, stars: u64, text: &str) -> String {
        lock(&self.state)
            .write(extension, login, stars, text)
            .id
            .to_string()
    }

    /// Hides the review `id`, as the store's team does.
    pub fn hide_review(&self, id: &str) {
        for review in &mut lock(&self.state).reviews {
            review.hidden |= review.id.to_string() == id;
        }
    }

    /// The person approves the sign-in under way as `login`, whose GitHub account is `days`
    /// days old.
    pub fn approve(&self, login: &str, days: u64) {
        let mut state = lock(&self.state);
        state.accounts.insert(login.into(), days);
        state.sign_in = SignInState::Approved(login.into());
    }

    /// The person refuses the sign-in under way.
    pub fn deny_sign_in(&self) {
        lock(&self.state).sign_in = SignInState::Denied;
    }

    /// The store takes none of the sessions it gave any more.
    pub fn end_sessions(&self) {
        lock(&self.state).accounts.clear();
    }

    /// From now on its worker has no database: it knows no counts and no reviews.
    pub fn serve_no_reviews(&self) {
        lock(&self.state).no_reviews = true;
    }

    /// How many times its index was asked for.
    pub fn index_requests(&self) -> usize {
        self.requests()
            .iter()
            .filter(|request| request.ends_with("/index.json"))
            .count()
    }

    /// Answers every request with `503 Service Unavailable` (`true`) or as
    /// before (`false`).
    pub fn set_offline(&self, offline: bool) {
        lock(&self.state).offline = offline;
    }
}

impl Drop for StoreStandIn {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        TcpStream::connect(("127.0.0.1", self.port)).ok();
    }
}

impl State {
    fn write(&mut self, extension: &str, login: &str, stars: u64, text: &str) -> &Written {
        let own = |r: &Written| r.extension == extension && r.login == login;
        let at = match self.reviews.iter().position(own) {
            Some(at) => {
                let review = &mut self.reviews[at];
                (review.stars, review.text, review.edited) = (stars, text.into(), true);
                at
            }
            None => {
                self.reviews.push(Written {
                    id: self.reviews.last().map_or(1, |last| last.id + 1),
                    extension: extension.into(),
                    login: login.into(),
                    stars,
                    text: text.into(),
                    edited: false,
                    hidden: false,
                });
                self.reviews.len() - 1
            }
        };
        &self.reviews[at]
    }

    fn rating(&self, extension: &str) -> Value {
        let stars: Vec<u64> = self
            .reviews
            .iter()
            .filter(|review| review.extension == extension && !review.hidden)
            .map(|review| review.stars)
            .collect();
        if stars.is_empty() {
            return Value::Null;
        }
        let average = stars.iter().sum::<u64>() as f64 / stars.len() as f64;
        json!({ "average": average, "count": stars.len() })
    }

    /// Why `login` may not rate `extension`, as the worker says it.
    fn refusal(&self, extension: &str, login: &str) -> Value {
        let publishes = self
            .built
            .iter()
            .any(|built| built.id == extension && built.publisher.github == login);
        match self.accounts.get(login) {
            _ if publishes => json!({ "error": "publisher" }),
            Some(days) if *days < 30 => json!({ "error": "young", "days": days }),
            _ => Value::Null,
        }
    }

    /// The reviews API and GitHub's sign-in; `None` for another path.
    fn reviews_api(&mut self, method: &str, path: &str, asked: &Asked) -> Option<Answer> {
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let sent: Value = serde_json::from_str(&asked.body).unwrap_or(Value::Null);
        let login = asked
            .authorization
            .as_deref()
            .and_then(|header| header.strip_prefix("Bearer session-"))
            .filter(|login| self.accounts.contains_key(*login))
            .map(str::to_string);
        let ok = |value: Value| Some(Answer::Json(200, value));
        let refuse = |status, code: &str| Some(Answer::Json(status, json!({ "error": code })));
        let mut parts = path.trim_start_matches('/').splitn(2, '/');
        match (method, parts.next()?, parts.next()) {
            ("GET", "stats.json", None) => {
                let ids: std::collections::BTreeSet<&String> = self
                    .installs
                    .keys()
                    .chain(self.reviews.iter().map(|review| &review.extension))
                    .collect();
                let extensions: serde_json::Map<String, Value> = ids
                    .into_iter()
                    .map(|id| {
                        let installs = self.installs.get(id).copied().unwrap_or(0);
                        let mut stats = json!({ "installs": installs });
                        if let rating @ Value::Object(_) = self.rating(id) {
                            stats["rating"] = rating;
                        }
                        (id.clone(), stats)
                    })
                    .collect();
                ok(json!({ "extensions": extensions }))
            }
            ("POST", "login", Some("device/code")) => {
                self.sign_in = SignInState::Waiting;
                ok(json!({
                    "device_code": "device", "user_code": "WDJB-MJHT",
                    "verification_uri": "https://github.com/login/device",
                    "expires_in": 900, "interval": 1,
                }))
            }
            ("POST", "login", Some("oauth/access_token")) => ok(match &self.sign_in {
                SignInState::Waiting => json!({ "error": "authorization_pending" }),
                SignInState::Approved(login) => json!({ "access_token": format!("gho_{login}") }),
                SignInState::Denied => json!({ "error": "access_denied" }),
            }),
            ("POST", "session", None) => {
                let login = sent["token"].as_str()?.strip_prefix("gho_")?;
                if !self.accounts.contains_key(login) {
                    return refuse(401, "token");
                }
                ok(json!({ "session": format!("session-{login}"), "login": login }))
            }
            ("GET", "reviews", Some(extension)) => {
                let before: u64 = query
                    .strip_prefix("before=")
                    .and_then(|id| id.parse().ok())
                    .unwrap_or(u64::MAX);
                let found: Vec<&Written> = self
                    .reviews
                    .iter()
                    .rev()
                    .filter(|r| r.extension == extension && !r.hidden && r.id < before)
                    .collect();
                let page = &found[..found.len().min(20)];
                let mut answer = json!({
                    "rating": self.rating(extension),
                    "reviews": page.iter().map(|review| review.json()).collect::<Vec<_>>(),
                    "next": (found.len() > 20)
                        .then(|| page.last().map(|last| last.id.to_string())),
                });
                if let Some(login) = login {
                    let own = self
                        .reviews
                        .iter()
                        .find(|r| r.extension == extension && r.login == login);
                    answer["you"] = json!({
                        "login": login,
                        "review": own.map(Written::own_json),
                        "refused": self.refusal(extension, &login),
                    });
                }
                ok(answer)
            }
            ("PUT" | "DELETE", "reviews", Some(_)) | ("POST", "reports", Some(_))
                if login.is_none() =>
            {
                refuse(401, "signed-out")
            }
            ("PUT", "reviews", Some(extension)) => {
                let login = login?;
                if let refusal @ Value::Object(_) = self.refusal(extension, &login) {
                    return Some(Answer::Json(403, refusal));
                }
                let (stars, text) = (sent["stars"].as_u64()?, sent["text"].as_str()?);
                let review = self.write(extension, &login, stars, text).own_json();
                ok(json!({ "review": review }))
            }
            ("DELETE", "reviews", Some(extension)) => {
                let login = login?;
                self.reviews
                    .retain(|r| r.extension != extension || r.login != login);
                ok(json!({}))
            }
            ("POST", "reports", Some(review)) => {
                let id: u64 = review.parse().ok()?;
                let report = (login?, id);
                if !self.reviews.iter().any(|r| r.id == id && !r.hidden) {
                    return refuse(404, "review");
                }
                if self.reports.contains(&report) {
                    return refuse(409, "reported");
                }
                self.reports.push(report);
                ok(json!({}))
            }
            _ => None,
        }
    }
}

enum Answer {
    Text(String),
    Json(u16, Value),
    Archive(Vec<u8>),
    NotFound,
    Unavailable,
}

fn answer(method: &str, path: &str, asked: Asked, state: &Mutex<State>) -> Answer {
    let mut state = lock(state);
    state.requests.push(asked.clone());
    if state.offline {
        return Answer::Unavailable;
    }
    if path == "/index.json" {
        return Answer::Text(state.raw.clone().unwrap_or_else(|| state.index.clone()));
    }
    if !state.no_reviews
        && let Some(answer) = state.reviews_api(method, path, &asked)
    {
        return answer;
    }
    if let Some(file) = path.strip_prefix("/a/") {
        let file = file.split('?').next().unwrap_or(file);
        return state
            .archives
            .get(file)
            .map_or(Answer::NotFound, |bytes| Answer::Archive(bytes.clone()));
    }
    Answer::NotFound
}

fn serve(stream: TcpStream, state: &Mutex<State>) {
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_half);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let (mut length, mut authorization) = (0u64, None);
    loop {
        let mut header = String::new();
        match reader.read_line(&mut header) {
            Ok(0) | Err(_) => break,
            Ok(_) if header == "\r\n" || header == "\n" => break,
            Ok(_) => {}
        }
        if let Some((name, value)) = header.split_once(':') {
            match name.to_ascii_lowercase().as_str() {
                "content-length" => length = value.trim().parse().unwrap_or(0),
                "authorization" => authorization = Some(value.trim().to_string()),
                _ => {}
            }
        }
    }
    let mut body = String::new();
    if reader.take(length).read_to_string(&mut body).is_err() {
        return;
    }
    let mut parts = line.split_whitespace();
    let (Some(method), Some(path)) = (parts.next(), parts.next()) else {
        return;
    };
    let asked = Asked {
        line: format!("{method} {path}"),
        authorization,
        body,
    };
    let (status, kind, body) = match answer(method, path, asked, state) {
        Answer::Json(status, value) => (
            match status {
                200 => "200 OK",
                401 => "401 Unauthorized",
                403 => "403 Forbidden",
                409 => "409 Conflict",
                _ => "404 Not Found",
            },
            "application/json",
            value.to_string().into_bytes(),
        ),
        Answer::Text(text) => ("200 OK", "application/json", text.into_bytes()),
        Answer::Archive(bytes) => ("200 OK", "application/gzip", bytes),
        Answer::NotFound => ("404 Not Found", "text/plain", b"Not Found".to_vec()),
        Answer::Unavailable => (
            "503 Service Unavailable",
            "text/plain",
            b"unavailable".to_vec(),
        ),
    };
    let mut stream = stream;
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    if stream.write_all(head.as_bytes()).is_err() || method == "HEAD" {
        return;
    }
    stream.write_all(&body).ok();
    stream.flush().ok();
}
