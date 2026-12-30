//! Glint's MCP sign-in against a fake authorization and resource server on `127.0.0.1`: std
//! `TcpListener`, scripted answers, every request logged. The "browser" is the test: it follows the
//! authorization address to the redirect, as a person signing in would.

use glint_platform::timing::HANG_GUARD;
use std::collections::BTreeMap;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use glint_agent::mcp::oauth::discovery::{self, SignInError};
use glint_agent::mcp::oauth::flow::{self, Registration};
use glint_agent::mcp::oauth::refresh::{self, RefreshState, Refresher};
use glint_agent::mcp::oauth::{
    self, CLIENT_ID_URL, Cancel, Client, MemoryStore, SignInOptions, Status, Tokens,
};
use glint_platform::error::AnyError;
use glint_platform::seeds::{self, Rng};
use serde_json::{Value, json};

// ----- the fake server -----

#[derive(Clone, Debug)]
struct Request {
    method: String,
    path: String,
    query: String,
    headers: BTreeMap<String, String>,
    body: String,
}

impl Request {
    fn param(&self, name: &str) -> Option<String> {
        let source = if self.method == "GET" {
            &self.query
        } else {
            &self.body
        };
        pairs(source)
            .into_iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
    }
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'+' => out.push(b' '),
            b'%' if at + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[at + 1..at + 3]).unwrap_or("zz");
                out.push(u8::from_str_radix(hex, 16).unwrap_or(b'?'));
                at += 2;
            }
            byte => out.push(byte),
        }
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn pairs(text: &str) -> Vec<(String, String)> {
    text.split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(name), decode(value))
        })
        .collect()
}

/// Where the Protected Resource Metadata answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PrmAt {
    /// At `/prm`, named by the 401's `WWW-Authenticate`.
    Header,
    /// At the path-inserted well-known address only (no header).
    PathInserted,
    /// At the root well-known address only (no header).
    Root,
}

#[derive(Clone, Debug)]
struct Config {
    prm_at: PrmAt,
    /// The issuer's path ("" or "/tenant").
    issuer_path: String,
    /// Which of the issuer's metadata addresses answers (an index into
    /// `as_metadata_urls`).
    as_at: usize,
    /// An `issuer` the metadata names instead of the right one.
    wrong_issuer: bool,
    cimd: bool,
    dcr: bool,
    revocation: bool,
    iss_param: bool,
    challenge_scope: Option<String>,
    as_scopes: Vec<String>,
    expires_in: Option<u64>,
    rotate: bool,
    refuse_refresh: bool,
    refresh_down: bool,
    /// Scopes the resource wants before it answers; each missing one is asked for with a
    /// `403 insufficient_scope`, one at a time.
    required: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            prm_at: PrmAt::Header,
            issuer_path: String::new(),
            as_at: 0,
            wrong_issuer: false,
            cimd: false,
            dcr: true,
            revocation: true,
            iss_param: true,
            challenge_scope: Some("read".to_owned()),
            as_scopes: vec!["read".to_owned(), "offline_access".to_owned()],
            expires_in: Some(3600),
            rotate: true,
            refuse_refresh: false,
            refresh_down: false,
            required: Vec::new(),
        }
    }
}

#[derive(Default)]
struct State {
    config: Config,
    log: Vec<Request>,
    /// code → (code_challenge, scope)
    codes: BTreeMap<String, (String, String)>,
    /// access token → scope
    access: BTreeMap<String, String>,
    /// refresh token → scope
    refresh: BTreeMap<String, String>,
    counter: u64,
}

#[derive(Clone)]
struct Fake {
    port: u16,
    state: Arc<Mutex<State>>,
}

impl Fake {
    fn start(config: Config) -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("address").port();
        let state = Arc::new(Mutex::new(State {
            config,
            ..State::default()
        }));
        let fake = Fake { port, state };
        let serving = fake.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let fake = serving.clone();
                std::thread::spawn(move || fake.serve(stream));
            }
        });
        fake
    }

    fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn url(&self) -> String {
        format!("{}/mcp", self.base())
    }

    fn issuer(&self) -> String {
        let path = self.with(|s| s.config.issuer_path.clone());
        format!("{}/as{path}", self.base())
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.state.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn log(&self) -> Vec<Request> {
        self.with(|s| s.log.clone())
    }

    fn paths(&self) -> Vec<String> {
        self.log().into_iter().map(|r| r.path).collect()
    }

    fn count(&self, path: &str) -> usize {
        self.log().iter().filter(|r| r.path == path).count()
    }

    fn token_requests(&self, grant: &str) -> Vec<Request> {
        self.log()
            .into_iter()
            .filter(|r| r.path == "/token" && r.param("grant_type").as_deref() == Some(grant))
            .collect()
    }

    fn serve(&self, stream: TcpStream) {
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() || line.is_empty() {
            return;
        }
        let mut parts = line.split_whitespace();
        let method = parts.next().unwrap_or_default().to_owned();
        let target = parts.next().unwrap_or_default().to_owned();
        let mut headers = BTreeMap::new();
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header).is_err() || header.trim().is_empty() {
                break;
            }
            if let Some((name, value)) = header.split_once(':') {
                headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
            }
        }
        let length: usize = headers
            .get("content-length")
            .and_then(|l| l.parse().ok())
            .unwrap_or(0);
        let mut body = vec![0; length];
        if reader.read_exact(&mut body).is_err() {
            return;
        }
        let (path, query) = target.split_once('?').unwrap_or((&target, ""));
        let request = Request {
            method,
            path: path.to_owned(),
            query: query.to_owned(),
            headers,
            body: String::from_utf8_lossy(&body).into_owned(),
        };
        let reply = self.answer(&request);
        self.with(|s| s.log.push(request));
        let mut stream = stream;
        let _sent = stream.write_all(reply.as_bytes());
    }

    fn answer(&self, request: &Request) -> String {
        let base = self.base();
        let issuer = self.issuer();
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let config = state.config.clone();
        let path = request.path.as_str();
        let prm = json!({
            "resource": format!("{base}/mcp"),
            "authorization_servers": [issuer],
        });
        let as_urls: Vec<String> = discovery::as_metadata_urls(&issuer)
            .into_iter()
            .map(|url| url[base.len()..].to_owned())
            .collect();
        if path == "/mcp" || path.starts_with("/mcp/") {
            let token = request
                .headers
                .get("authorization")
                .and_then(|value| value.strip_prefix("Bearer "))
                .map(str::to_owned);
            let Some(scope) = token.and_then(|token| state.access.get(&token).cloned()) else {
                let mut challenge = String::from("Bearer");
                if config.prm_at == PrmAt::Header {
                    challenge.push_str(&format!(" resource_metadata=\"{base}/prm\""));
                }
                if let Some(scope) = &config.challenge_scope {
                    challenge.push_str(&format!(", scope=\"{scope}\""));
                }
                return reply(401, &[("WWW-Authenticate", &challenge)], "");
            };
            let granted: Vec<&str> = scope.split_whitespace().collect();
            if let Some(missing) = config
                .required
                .iter()
                .find(|need| !granted.contains(&need.as_str()))
            {
                let challenge = format!("Bearer error=\"insufficient_scope\", scope=\"{missing}\"");
                return reply(403, &[("WWW-Authenticate", &challenge)], "");
            }
            return reply(200, &[], r#"{"jsonrpc":"2.0","id":1,"result":{}}"#);
        }
        if path == "/prm" && config.prm_at == PrmAt::Header {
            return json_reply(200, &prm);
        }
        if path == "/.well-known/oauth-protected-resource/mcp"
            && config.prm_at == PrmAt::PathInserted
        {
            return json_reply(200, &prm);
        }
        if path == "/.well-known/oauth-protected-resource" && config.prm_at == PrmAt::Root {
            return json_reply(200, &prm);
        }
        if let Some(at) = as_urls.iter().position(|url| url == path) {
            if at != config.as_at {
                return reply(404, &[], "");
            }
            let mut metadata = json!({
                "issuer": if config.wrong_issuer { format!("{base}/other") } else { issuer },
                "authorization_endpoint": format!("{base}/authorize"),
                "token_endpoint": format!("{base}/token"),
                "scopes_supported": config.as_scopes,
                "code_challenge_methods_supported": ["S256"],
                "authorization_response_iss_parameter_supported": config.iss_param,
                "client_id_metadata_document_supported": config.cimd,
            });
            if config.dcr {
                metadata["registration_endpoint"] = json!(format!("{base}/register"));
            }
            if config.revocation {
                metadata["revocation_endpoint"] = json!(format!("{base}/revoke"));
            }
            return json_reply(200, &metadata);
        }
        match path {
            "/register" => {
                state.counter += 1;
                let n = state.counter;
                json_reply(
                    201,
                    &json!({ "client_id": format!("dcr-{n}"), "client_secret": format!("dcr-secret-{n}") }),
                )
            }
            "/authorize" => {
                state.counter += 1;
                let code = format!("code-{}", state.counter);
                let challenge = request.param("code_challenge").unwrap_or_default();
                let scope = request.param("scope").unwrap_or_default();
                state.codes.insert(code.clone(), (challenge, scope));
                let redirect = request.param("redirect_uri").unwrap_or_default();
                let mut location = format!(
                    "{redirect}?code={code}&state={}",
                    request.param("state").unwrap_or_default()
                );
                if config.iss_param {
                    location.push_str(&format!("&iss={issuer}"));
                }
                reply(302, &[("Location", &location)], "")
            }
            "/token" => match request.param("grant_type").as_deref() {
                Some("authorization_code") => {
                    let code = request.param("code").unwrap_or_default();
                    let verifier = request.param("code_verifier").unwrap_or_default();
                    let Some((challenge, scope)) = state.codes.remove(&code) else {
                        return json_reply(400, &json!({"error": "invalid_grant"}));
                    };
                    let digest = ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes());
                    if URL_SAFE_NO_PAD.encode(digest.as_ref()) != challenge {
                        return json_reply(400, &json!({"error": "invalid_grant"}));
                    }
                    issue(&mut state, &config, &scope, true)
                }
                Some("refresh_token") => {
                    if config.refresh_down {
                        return reply(500, &[], "");
                    }
                    let token = request.param("refresh_token").unwrap_or_default();
                    if config.refuse_refresh {
                        return json_reply(400, &json!({"error": "invalid_grant"}));
                    }
                    let Some(scope) = state.refresh.get(&token).cloned() else {
                        return json_reply(400, &json!({"error": "invalid_grant"}));
                    };
                    if config.rotate {
                        state.refresh.remove(&token);
                    }
                    issue(&mut state, &config, &scope, config.rotate)
                }
                _ => json_reply(400, &json!({"error": "unsupported_grant_type"})),
            },
            "/revoke" => {
                let token = request.param("token").unwrap_or_default();
                state.access.remove(&token);
                state.refresh.remove(&token);
                reply(200, &[], "")
            }
            _ => reply(404, &[], ""),
        }
    }
}

fn issue(state: &mut State, config: &Config, scope: &str, with_refresh: bool) -> String {
    state.counter += 1;
    let n = state.counter;
    let access = format!("access-{n}");
    state.access.insert(access.clone(), scope.to_owned());
    let mut body = json!({ "access_token": access, "token_type": "Bearer", "scope": scope });
    if with_refresh {
        let refresh = format!("refresh-{n}");
        state.refresh.insert(refresh.clone(), scope.to_owned());
        body["refresh_token"] = json!(refresh);
    }
    if let Some(expires) = config.expires_in {
        body["expires_in"] = json!(expires);
    }
    json_reply(200, &body)
}

fn reply(status: u16, headers: &[(&str, &str)], body: &str) -> String {
    let mut out = format!(
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (name, value) in headers {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str("\r\n");
    out.push_str(body);
    out
}

fn json_reply(status: u16, body: &Value) -> String {
    reply(
        status,
        &[("Content-Type", "application/json")],
        &body.to_string(),
    )
}

// ----- the "browser" -----

/// Asks for `url` on this machine: the connection its answer comes on.
fn ask(url: &str) -> TcpStream {
    let rest = url.strip_prefix("http://").expect("http");
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let mut stream = TcpStream::connect(authority).expect("connect");
    let _asked = write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n"
    );
    stream
}

/// A GET on this machine; the status and the `Location`.
fn get(url: &str) -> (u16, Option<String>) {
    let mut text = String::new();
    let _read = ask(url).read_to_string(&mut text);
    let status = text
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let location = text
        .lines()
        .find_map(|line| line.strip_prefix("Location: "))
        .map(str::to_owned);
    (status, location)
}

/// A person who approves on the page: follows the authorization address, then the
/// redirect, after `tamper` changes it.
fn browser(
    tamper: impl Fn(String) -> String + Send + Sync,
) -> impl Fn(&str) -> Result<(), AnyError> {
    move |url: &str| {
        let (status, location) = get(url);
        assert_eq!(status, 302, "the fake approves");
        let location = tamper(location.expect("a redirect"));
        // Asked before Glint first looks, which it does every 50 ms; the page it answers with
        // is read on another thread, as the browser's would be.
        let mut page = ask(&location);
        std::thread::spawn(move || page.read_to_string(&mut String::new()));
        Ok(())
    }
}

fn approve() -> impl Fn(&str) -> Result<(), AnyError> {
    browser(|location| location)
}

fn options(fake: &Fake) -> SignInOptions {
    SignInOptions {
        wait: Duration::from_secs(60),
        ..SignInOptions::new(&fake.url())
    }
}

fn signed_in(fake: &Fake, store: &MemoryStore) -> Tokens {
    oauth::sign_in(&options(fake), store, &approve(), &Cancel::default()).expect("signed in")
}

fn lock_file(name: &str) -> PathBuf {
    refresh::lock_path(&glint_platform::temp::run_dir(name))
}

// ----- the criteria -----

#[test]
fn prm_from_header_then_well_known() {
    for at in [PrmAt::Header, PrmAt::PathInserted, PrmAt::Root] {
        let fake = Fake::start(Config {
            prm_at: at,
            ..Config::default()
        });
        let found = discovery::discover(&fake.url()).expect("discovered");
        assert_eq!(found.auth.issuer, fake.issuer());
        let asked: Vec<String> = fake
            .paths()
            .into_iter()
            .filter(|p| p.contains("protected-resource") || p == "/prm")
            .collect();
        let expected: &[&str] = match at {
            PrmAt::Header => &["/prm"],
            PrmAt::PathInserted => &["/.well-known/oauth-protected-resource/mcp"],
            PrmAt::Root => &[
                "/.well-known/oauth-protected-resource/mcp",
                "/.well-known/oauth-protected-resource",
            ],
        };
        assert_eq!(asked, expected, "{at:?}");
    }
}

#[test]
fn as_metadata_order_and_issuer_check() {
    for (issuer_path, count) in [("/tenant", 3), ("", 2)] {
        for at in 0..count {
            let fake = Fake::start(Config {
                issuer_path: issuer_path.to_owned(),
                as_at: at,
                ..Config::default()
            });
            discovery::discover(&fake.url()).expect("discovered");
            let wanted: Vec<String> = discovery::as_metadata_urls(&fake.issuer())
                .into_iter()
                .take(at + 1)
                .map(|url| url[fake.base().len()..].to_owned())
                .collect();
            let asked: Vec<String> = fake
                .paths()
                .into_iter()
                .filter(|p| p.contains("authorization-server") || p.contains("openid"))
                .collect();
            assert_eq!(asked, wanted, "issuer path {issuer_path:?}, answer at {at}");
        }
    }
    let fake = Fake::start(Config {
        wrong_issuer: true,
        ..Config::default()
    });
    assert_eq!(
        discovery::discover(&fake.url()),
        Err(SignInError::IssuerMismatch)
    );
    let store = MemoryStore::default();
    let failed = oauth::sign_in(&options(&fake), &store, &approve(), &Cancel::default());
    assert_eq!(failed.err(), Some(SignInError::IssuerMismatch));
    assert_eq!(fake.count("/authorize"), 0);
}

#[test]
fn registration_order() {
    let redirect = "http://127.0.0.1:5000/callback";
    let given = Client {
        client_id: "store-client".into(),
        client_secret: None,
        redirect_uri: None,
    };
    // Store credentials first, even where CIMD and DCR are offered.
    let fake = Fake::start(Config {
        cimd: true,
        ..Config::default()
    });
    let auth = discovery::discover(&fake.url()).expect("discovered").auth;
    let store = MemoryStore::default();
    let (client, how) =
        flow::register(&auth, Some(given.clone()), &store, redirect).expect("store");
    assert_eq!((client, how), (given, Registration::Store));
    // Then CIMD.
    let (client, how) = flow::register(&auth, None, &store, redirect).expect("cimd");
    assert_eq!(
        (client.client_id.as_str(), how),
        (CLIENT_ID_URL, Registration::Cimd)
    );
    assert_eq!(fake.count("/register"), 0);
    // Then DCR, as a native application, kept for the issuer.
    let fake = Fake::start(Config::default());
    let auth = discovery::discover(&fake.url()).expect("discovered").auth;
    let (client, how) = flow::register(&auth, None, &store, redirect).expect("dcr");
    assert_eq!(how, Registration::Dcr);
    let body: Value = serde_json::from_str(&fake.log()[fake.log().len() - 1].body).expect("json");
    assert_eq!(body["application_type"], "native");
    assert_eq!(body["redirect_uris"], json!([redirect]));
    assert_eq!(
        oauth::read_client(&store, &auth.issuer),
        Some(client.clone())
    );
    // Kept, it is used again for the same redirect.
    let (again, _) = flow::register(&auth, None, &store, redirect).expect("kept");
    assert_eq!(again, client);
    assert_eq!(fake.count("/register"), 1);
    // Neither: the card's words.
    let fake = Fake::start(Config {
        dcr: false,
        ..Config::default()
    });
    let auth = discovery::discover(&fake.url()).expect("discovered").auth;
    let none = flow::register(&auth, None, &MemoryStore::default(), redirect);
    assert_eq!(none.err(), Some(SignInError::NoRegistration));
    assert_eq!(
        SignInError::NoRegistration.why("Linear"),
        "Linear does not let apps register; use a token instead."
    );
}

#[test]
fn authorization_url_parameters() {
    let fake = Fake::start(Config::default());
    let store = MemoryStore::default();
    signed_in(&fake, &store);
    let authorize = fake
        .log()
        .into_iter()
        .find(|r| r.path == "/authorize")
        .expect("the page was asked");
    assert_eq!(authorize.param("response_type").as_deref(), Some("code"));
    assert_eq!(
        authorize.param("code_challenge_method").as_deref(),
        Some("S256")
    );
    assert!(
        authorize
            .param("code_challenge")
            .is_some_and(|c| c.len() == 43)
    );
    assert!(authorize.param("state").is_some_and(|s| s.len() >= 32));
    assert_eq!(authorize.param("resource"), Some(fake.url()));
    assert_eq!(
        authorize.param("scope").as_deref(),
        Some("read offline_access")
    );
    assert!(
        authorize
            .param("redirect_uri")
            .is_some_and(|r| r.starts_with("http://127.0.0.1:") && r.ends_with("/callback"))
    );
    // Without offline_access listed, it is not asked.
    let fake = Fake::start(Config {
        as_scopes: vec!["read".into()],
        ..Config::default()
    });
    signed_in(&fake, &MemoryStore::default());
    let authorize = fake
        .log()
        .into_iter()
        .find(|r| r.path == "/authorize")
        .expect("asked");
    assert_eq!(authorize.param("scope").as_deref(), Some("read"));
}

#[test]
fn callback_checks_state_and_iss() {
    let fake = Fake::start(Config::default());
    let store = MemoryStore::default();
    let wrong_state = browser(|location| location.replace("state=", "state=x"));
    let failed = oauth::sign_in(&options(&fake), &store, &wrong_state, &Cancel::default());
    assert_eq!(failed.err(), Some(SignInError::WrongAnswer));
    let wrong_iss = browser(|location| location.replace("iss=", "iss=http://evil"));
    let failed = oauth::sign_in(&options(&fake), &store, &wrong_iss, &Cancel::default());
    assert_eq!(failed.err(), Some(SignInError::WrongAnswer));
    let no_iss = browser(|location| {
        location
            .split("&iss=")
            .next()
            .unwrap_or_default()
            .to_owned()
    });
    let failed = oauth::sign_in(&options(&fake), &store, &no_iss, &Cancel::default());
    assert_eq!(
        failed.err(),
        Some(SignInError::WrongAnswer),
        "the server says it sends iss"
    );
    assert!(fake.token_requests("authorization_code").is_empty());
    assert!(oauth::read_tokens(&store, &fake.url()).is_none());

    let tokens = signed_in(&fake, &store);
    let exchange = fake.token_requests("authorization_code");
    assert_eq!(exchange.len(), 1);
    assert!(
        exchange[0]
            .param("code_verifier")
            .is_some_and(|v| v.len() >= 43)
    );
    assert_eq!(exchange[0].param("resource"), Some(fake.url()));
    assert_eq!(oauth::read_tokens(&store, &fake.url()), Some(tokens));
}

#[test]
fn step_up_on_insufficient_scope() {
    let fake = Fake::start(Config {
        required: vec!["admin".into()],
        ..Config::default()
    });
    let store = MemoryStore::default();
    let tokens = signed_in(&fake, &store);
    let scopes: Vec<String> = fake
        .log()
        .into_iter()
        .filter(|r| r.path == "/authorize")
        .filter_map(|r| r.param("scope"))
        .collect();
    assert_eq!(scopes, ["read offline_access", "read offline_access admin"]);
    assert_eq!(tokens.scope, "read offline_access admin");
    // A server that keeps asking for more is asked at most twice more.
    let fake = Fake::start(Config {
        required: vec!["a".into(), "b".into(), "c".into()],
        ..Config::default()
    });
    signed_in(&fake, &MemoryStore::default());
    assert_eq!(fake.count("/authorize"), 3);
}

/// First half.
#[test]
fn refresh_before_expiry_and_rotation() {
    let fake = Fake::start(Config::default());
    let store = MemoryStore::default();
    let tokens = signed_in(&fake, &store);
    let canonical = fake.url();
    let lock = lock_file("mcp-oauth-refresh-expiry");
    let expires = tokens.expires_at.expect("expires");
    let mut state = RefreshState::default();
    let servers = [canonical.clone()];
    // More than 5 minutes before: nothing.
    let early = expires - refresh::EARLY - 1;
    assert!(refresh::tick(&mut state, &store, &lock, &servers, early).is_empty());
    assert!(fake.token_requests("refresh_token").is_empty());
    // 5 minutes before: refreshed, the rotated refresh token kept.
    let at = expires - refresh::EARLY;
    let changed = refresh::tick(&mut state, &store, &lock, &servers, at);
    assert_eq!(changed, [(canonical.clone(), Status::SignedIn)]);
    let asked = fake.token_requests("refresh_token");
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].param("refresh_token"), tokens.refresh_token);
    assert_eq!(asked[0].param("resource"), Some(canonical.clone()));
    let fresh = oauth::read_tokens(&store, &canonical).expect("kept");
    assert_ne!(fresh.access_token, tokens.access_token);
    assert_ne!(fresh.refresh_token, tokens.refresh_token);
    // The next refresh uses the rotated one.
    let next = fresh.expires_at.expect("expires") - refresh::EARLY;
    refresh::tick(&mut state, &store, &lock, &servers, next);
    let asked = fake.token_requests("refresh_token");
    assert_eq!(asked[1].param("refresh_token"), fresh.refresh_token);
    // Without rotation the old refresh token is kept.
    fake.with(|s| s.config.rotate = false);
    let kept = oauth::read_tokens(&store, &canonical).expect("kept");
    refresh::refresh(&store, &canonical, &kept).expect("refreshed");
    assert_eq!(
        oauth::read_tokens(&store, &canonical).and_then(|t| t.refresh_token),
        kept.refresh_token
    );
}

/// Second half.
#[test]
fn failed_refresh_needs_sign_in() {
    let fake = Fake::start(Config::default());
    let store = MemoryStore::default();
    let tokens = signed_in(&fake, &store);
    let canonical = fake.url();
    fake.with(|s| s.config.refuse_refresh = true);
    let lock = lock_file("mcp-oauth-refresh-refused");
    let at = tokens.expires_at.expect("expires") - refresh::EARLY;
    let changed = refresh::tick(
        &mut RefreshState::default(),
        &store,
        &lock,
        std::slice::from_ref(&canonical),
        at,
    );
    assert_eq!(changed, [(canonical.clone(), Status::NeedsSignIn)]);
    assert!(oauth::read_tokens(&store, &canonical).is_none());
    // The client stays for the next sign-in.
    assert!(oauth::read_client(&store, &fake.issuer()).is_some());
    assert_eq!(refresh::header_now(&store, &canonical, &lock, at), None);

    // No refresh token at all: the same.
    let fake = Fake::start(Config::default());
    let store = MemoryStore::default();
    let mut tokens = signed_in(&fake, &store);
    tokens.refresh_token = None;
    oauth::keep_tokens(&store, &fake.url(), &tokens).expect("kept");
    let at = tokens.expires_at.expect("expires");
    let changed = refresh::tick(
        &mut RefreshState::default(),
        &store,
        &lock,
        &[fake.url()],
        at,
    );
    assert_eq!(changed, [(fake.url(), Status::NeedsSignIn)]);
}

#[test]
fn refresh_backoff_keeps_status() {
    let fake = Fake::start(Config::default());
    let store = MemoryStore::default();
    let tokens = signed_in(&fake, &store);
    let canonical = fake.url();
    fake.with(|s| s.config.refresh_down = true);
    let lock = lock_file("mcp-oauth-refresh-backoff");
    let mut state = RefreshState::default();
    let servers = [canonical.clone()];
    let mut at = tokens.expires_at.expect("expires") - refresh::EARLY;
    let mut waits = Vec::new();
    for _ in 0..7 {
        let changed = refresh::tick(&mut state, &store, &lock, &servers, at);
        assert!(changed.is_empty(), "a network failure changes no status");
        assert!(
            oauth::read_tokens(&store, &canonical).is_some(),
            "and keeps the sign-in"
        );
        let asked = fake.token_requests("refresh_token").len();
        // Not again before the wait is over.
        refresh::tick(&mut state, &store, &lock, &servers, at + 59);
        assert_eq!(fake.token_requests("refresh_token").len(), asked);
        let next = refresh::next_look(&state, &store, &servers).expect("a next look");
        waits.push((next - at) / 60);
        at = next;
    }
    assert_eq!(waits, [1, 2, 4, 8, 16, 30, 30]);
    // Back up: refreshed, the backoff starts over.
    fake.with(|s| s.config.refresh_down = false);
    let changed = refresh::tick(&mut state, &store, &lock, &servers, at);
    assert_eq!(changed, [(canonical, Status::SignedIn)]);
}

#[test]
fn one_refresh_under_the_lock() {
    // The first token is already within 5 minutes of its end; the next lasts an hour.
    let fake = Fake::start(Config {
        expires_in: Some(60),
        ..Config::default()
    });
    let store = MemoryStore::default();
    signed_in(&fake, &store);
    fake.with(|s| s.config.expires_in = Some(3600));
    let canonical = fake.url();
    let lock = lock_file("mcp-oauth-one-refresh");
    // Past the soonest a token may be refreshed after it was given.
    let at = oauth::now() + 2 * refresh::SOONEST;
    let app = {
        let (store, canonical, lock) = (store.clone(), canonical.clone(), lock.clone());
        std::thread::spawn(move || {
            refresh::tick(
                &mut RefreshState::default(),
                &store,
                &lock,
                &[canonical],
                at,
            )
        })
    };
    let helper = {
        let (store, canonical, lock) = (store.clone(), canonical.clone(), lock);
        std::thread::spawn(move || refresh::header_now(&store, &canonical, &lock, at))
    };
    app.join().expect("app");
    let header = helper.join().expect("helper").expect("a header");
    assert_eq!(fake.token_requests("refresh_token").len(), 1);
    let fresh = oauth::read_tokens(&store, &canonical).expect("kept");
    assert_eq!(header, fresh.header());
}

/// A lock file of the test's own.
fn test_lock() -> std::path::PathBuf {
    let dir = glint_platform::temp::run_dir("mcp-oauth-lock");
    std::fs::create_dir_all(&dir).expect("dir");
    refresh::lock_path(&dir)
}

#[test]
fn sign_out_revokes_and_deletes() {
    let fake = Fake::start(Config::default());
    let store = MemoryStore::default();
    let tokens = signed_in(&fake, &store);
    oauth::sign_out(&store, &fake.url(), &test_lock()).expect("signed out");
    let revoked: Vec<(Option<String>, Option<String>)> = fake
        .log()
        .into_iter()
        .filter(|r| r.path == "/revoke")
        .map(|r| (r.param("token"), r.param("token_type_hint")))
        .collect();
    assert_eq!(
        revoked,
        [
            (tokens.refresh_token.clone(), Some("refresh_token".into())),
            (Some(tokens.access_token), Some("access_token".into())),
        ]
    );
    assert!(oauth::read_tokens(&store, &fake.url()).is_none());
    // Without a revocation endpoint: deleted all the same.
    let fake = Fake::start(Config {
        revocation: false,
        ..Config::default()
    });
    let store = MemoryStore::default();
    signed_in(&fake, &store);
    oauth::sign_out(&store, &fake.url(), &test_lock()).expect("signed out");
    assert_eq!(fake.count("/revoke"), 0);
    assert!(oauth::read_tokens(&store, &fake.url()).is_none());
}

#[test]
fn refresh_setting_off() {
    let fake = Fake::start(Config {
        // Already within 5 minutes of expiry.
        expires_in: Some(60),
        ..Config::default()
    });
    let store = MemoryStore::default();
    signed_in(&fake, &store);
    fake.with(|s| s.config.expires_in = Some(3600));
    let lock = lock_file("mcp-oauth-setting-off");
    let changes = Arc::new(Mutex::new(Vec::new()));
    let told = changes.clone();
    let refresher = Refresher::start(
        Arc::new(store.clone()),
        lock.clone(),
        false,
        Box::new(move |server, status| {
            told.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((server.to_owned(), status))
        }),
    );
    refresher.watch(vec![fake.url()]);
    assert!(refresher.look_and_wait(HANG_GUARD));
    assert!(fake.token_requests("refresh_token").is_empty());
    // The helper still refreshes (past the soonest a token may be refreshed).
    let header = refresh::header_now(
        &store,
        &fake.url(),
        &lock,
        oauth::now() + 2 * refresh::SOONEST,
    );
    assert!(header.is_some());
    assert_eq!(fake.token_requests("refresh_token").len(), 1);
    // On, the refresher does.
    oauth::keep_tokens(
        &store,
        &fake.url(),
        &Tokens {
            expires_at: Some(oauth::now()),
            obtained_at: None,
            ..oauth::read_tokens(&store, &fake.url()).expect("kept")
        },
    )
    .expect("kept");
    refresher.set_enabled(true);
    assert!(refresher.look_and_wait(HANG_GUARD));
    assert_eq!(fake.token_requests("refresh_token").len(), 2);
    // Its own refresh is told, and the helper's may be too (seen as a changed token, and
    // told while the setting was off or in the same look): every change says SignedIn.
    let told = changes
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    assert!(!told.is_empty() && told.len() <= 2, "{told:?}");
    assert!(
        told.iter()
            .all(|change| *change == (fake.url(), Status::SignedIn)),
        "{told:?}"
    );
}

/// Nothing secret reaches the log.
#[test]
fn secrets_never_logged() {
    let records = capture_log();
    let fake = Fake::start(Config::default());
    let store = MemoryStore::default();
    let tokens = signed_in(&fake, &store);
    let lock = lock_file("mcp-oauth-no-secrets");
    let at = tokens.expires_at.expect("expires");
    refresh::tick(
        &mut RefreshState::default(),
        &store,
        &lock,
        &[fake.url()],
        at,
    );
    let fresh = oauth::read_tokens(&store, &fake.url()).expect("kept");
    refresh::header_now(&store, &fake.url(), &lock, oauth::now());
    oauth::sign_out(&store, &fake.url(), &test_lock()).expect("signed out");
    let client = oauth::read_client(&store, &fake.issuer()).expect("client");
    let codes: Vec<String> = fake
        .log()
        .into_iter()
        .filter_map(|r| r.param("code"))
        .collect();
    let mut secrets = vec![tokens.access_token, fresh.access_token];
    secrets.extend(tokens.refresh_token);
    secrets.extend(fresh.refresh_token);
    secrets.extend(client.client_secret);
    secrets.extend(codes);
    let log = records
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .join("\n");
    assert!(log.contains("signed in to"), "the log was captured: {log}");
    for secret in secrets {
        assert!(
            !log.contains(&secret),
            "{secret} reached the log: {}",
            log.lines()
                .filter(|l| l.contains(&secret))
                .collect::<Vec<_>>()
                .join(" | ")
        );
    }
}

fn capture_log() -> Arc<Mutex<Vec<String>>> {
    struct Capture(Arc<Mutex<Vec<String>>>);
    impl log::Log for Capture {
        fn enabled(&self, _: &log::Metadata) -> bool {
            true
        }
        fn log(&self, record: &log::Record) {
            // The app caps ureq's own logs at info (glint-app main.rs): below that it
            // dumps whole bodies.
            if record.target().starts_with("ureq") && record.level() > log::Level::Info {
                return;
            }
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(record.args().to_string());
        }
        fn flush(&self) {}
    }
    static RECORDS: OnceLock<Arc<Mutex<Vec<String>>>> = OnceLock::new();
    RECORDS
        .get_or_init(|| {
            let records = Arc::new(Mutex::new(Vec::new()));
            let _set = log::set_logger(Box::leak(Box::new(Capture(records.clone()))));
            log::set_max_level(log::LevelFilter::Trace);
            records
        })
        .clone()
}

/// A cancel ends a waiting sign-in.
#[test]
fn cancel_ends_the_wait() {
    let fake = Fake::start(Config::default());
    let cancel = Cancel::default();
    let cancelling = cancel.clone();
    // The person opens the page and cancels in Glint instead of approving.
    let open = move |_: &str| {
        cancelling.cancel();
        Ok(())
    };
    let failed = oauth::sign_in(&options(&fake), &MemoryStore::default(), &open, &cancel);
    assert_eq!(failed.err(), Some(SignInError::Cancelled));
}

#[derive(Default, Debug)]
struct Model {
    /// Per server: signed in.
    signed_in: [bool; 2],
}

/// Sign-ins, refreshes, expiries and sign-outs at random against a plain model of who holds a
/// token.
#[test]
fn random_lifecycle_against_model() {
    seeds::run(
        "glint-agent",
        "random_mcp_sign_ins",
        seeds::DEFAULT_ITERATIONS,
        |rng: &mut Rng| {
            let fake = Fake::start(Config::default());
            let servers = [
                fake.url(),
                format!(
                    "{}/",
                    fake.url().replace("http://127.0.0.1", "HTTP://127.0.0.1")
                ),
            ];
            // Two entries of one server address share one sign-in; a second address is its own.
            let other = format!("{}/mcp", fake.base()).replace("/mcp", "/mcp/b");
            let canonicals = [
                oauth::canonical_url(&servers[0]).unwrap_or_default(),
                other.clone(),
            ];
            let store = MemoryStore::default();
            let lock = lock_file("mcp-oauth-random");
            let mut model = Model::default();
            let mut state = RefreshState::default();
            let mut log = Vec::new();
            for _ in 0..25 {
                let which = rng.below(2);
                let canonical = canonicals[which].clone();
                match rng.weighted(&[3, 2, 3, 3, 2]) {
                    0 => {
                        // The fake's resource is at /mcp only; the second address signs in
                        // through the same discovery with its own resource.
                        let url = if which == 0 {
                            servers[rng.below(2)].clone()
                        } else {
                            other.clone()
                        };
                        let options = SignInOptions {
                            wait: Duration::from_secs(60),
                            ..SignInOptions::new(&url)
                        };
                        let result =
                            oauth::sign_in(&options, &store, &approve(), &Cancel::default());
                        log.push(format!(
                            "sign in {which}: {:?}",
                            result.as_ref().map(|_| ())
                        ));
                        if result.is_ok() {
                            model.signed_in[which] = true;
                        }
                    }
                    1 => {
                        // The token nears its end.
                        if let Some(tokens) = oauth::read_tokens(&store, &canonical) {
                            oauth::keep_tokens(
                                &store,
                                &canonical,
                                &Tokens {
                                    expires_at: Some(oauth::now()),
                                    obtained_at: None,
                                    ..tokens
                                },
                            )
                            .expect("kept");
                        }
                        log.push(format!("expire {which}"));
                    }
                    2 => {
                        let refuse = rng.chance(30);
                        fake.with(|s| s.config.refuse_refresh = refuse);
                        let changed =
                            refresh::tick(&mut state, &store, &lock, &canonicals, oauth::now());
                        for (server, status) in &changed {
                            let index = canonicals.iter().position(|c| c == server).expect("known");
                            model.signed_in[index] = *status == Status::SignedIn;
                        }
                        fake.with(|s| s.config.refuse_refresh = false);
                        log.push(format!("tick refuse={refuse}: {changed:?}"));
                    }
                    3 => {
                        let header = refresh::header_now(&store, &canonical, &lock, oauth::now());
                        log.push(format!("header {which}: {}", header.is_some()));
                        assert_eq!(header.is_some(), model.signed_in[which], "{log:#?}");
                        if let Some(header) = header {
                            let token = header.trim_start_matches("Bearer ").to_owned();
                            assert!(
                                fake.with(|s| s.access.contains_key(&token)),
                                "a live token: {log:#?}"
                            );
                        }
                    }
                    _ => {
                        oauth::sign_out(&store, &canonical, &lock).expect("signed out");
                        model.signed_in[which] = false;
                        log.push(format!("sign out {which}"));
                    }
                }
                for (index, canonical) in canonicals.iter().enumerate() {
                    assert_eq!(
                        oauth::read_tokens(&store, canonical).is_some(),
                        model.signed_in[index],
                        "server {index}: {log:#?}"
                    );
                }
            }
        },
    );
}

/// A server that gives tokens for a few seconds is not asked again in a loop: a token is
/// refreshed halfway through a short life, never sooner than `SOONEST` after it was given.
#[test]
fn short_lived_tokens_do_not_loop() {
    let fake = Fake::start(Config {
        expires_in: Some(0),
        ..Config::default()
    });
    let store = MemoryStore::default();
    let tokens = signed_in(&fake, &store);
    let given = tokens.obtained_at.expect("obtained_at");
    assert!(!refresh::due(&tokens, given));
    assert!(!refresh::due(&tokens, given + refresh::SOONEST - 1));
    assert!(refresh::due(&tokens, given + refresh::SOONEST));
    let lock = lock_file("mcp-oauth-short-lived");
    let servers = [fake.url()];
    let mut state = RefreshState::default();
    refresh::tick(&mut state, &store, &lock, &servers, given);
    refresh::tick(&mut state, &store, &lock, &servers, given + 1);
    assert!(fake.token_requests("refresh_token").is_empty());
    // A 10-minute token falls due at 5 minutes, a 1-hour one 5 minutes before its end.
    let at = |life: u64| {
        refresh::due_at(&Tokens {
            expires_at: Some(1000 + life),
            obtained_at: Some(1000),
            ..tokens.clone()
        })
    };
    assert_eq!(at(600), Some(1300));
    assert_eq!(at(3600), Some(1000 + 3600 - refresh::EARLY));
}
