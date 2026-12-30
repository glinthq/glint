//! The browser's part of a sign-in: registering Glint, the authorization address with PKCE, the
//! one-shot listener on this machine that takes the answer, and the code's exchange. [`sign_in`]
//! runs it all, with the step-up of `403 insufficient_scope`.

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use glint_platform::error::AnyError;
use serde_json::json;

use super::discovery::{self, Answer, AuthServer, Discovered, SignInError, send};
use super::{CLIENT_ID_URL, Client, Store, Tokens, client_item, form, keep_tokens, read_client};

/// How long the listener waits for the browser.
pub const WAIT: Duration = Duration::from_secs(5 * 60);

/// How many times a `403 insufficient_scope` signs in again with more scopes.
pub const STEP_UPS: usize = 2;

/// Stops a running sign-in: the card's Cancel.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// Asks the sign-in to stop; it fails with [`SignInError::Cancelled`].
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Whether it was asked to stop.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// PKCE's verifier and its S256 challenge.
#[derive(Clone)]
pub struct Pkce {
    /// Sent with the code.
    pub verifier: String,
    /// Sent with the authorization request.
    pub challenge: String,
}

impl Pkce {
    /// A new verifier from 32 random bytes.
    pub fn new() -> Pkce {
        let verifier = random();
        let digest = ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes());
        Pkce {
            challenge: URL_SAFE_NO_PAD.encode(digest.as_ref()),
            verifier,
        }
    }
}

impl Default for Pkce {
    fn default() -> Self {
        Pkce::new()
    }
}

/// 32 random bytes, URL-safe base64.
pub fn random() -> String {
    use ring::rand::SecureRandom as _;
    let mut bytes = [0u8; 32];
    // The system's generator does not fail on the systems Glint runs on; were it to,
    // the time-based fallback still differs per call.
    if ring::rand::SystemRandom::new().fill(&mut bytes).is_err() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.as_nanos())
            .unwrap_or_default();
        bytes[..16].copy_from_slice(&nanos.to_le_bytes());
    }
    URL_SAFE_NO_PAD.encode(bytes)
}

/// The scope to ask for: the challenge's, else the resource's `scopes_supported`, else
/// the authorization server's; with `offline_access` when the authorization server
/// lists it, so a refresh token comes.
pub fn scope_for(
    challenge: Option<&str>,
    resource_scopes: &[String],
    server_scopes: &[String],
) -> String {
    let mut scopes: Vec<String> = match challenge.filter(|scope| !scope.trim().is_empty()) {
        Some(scope) => scope.split_whitespace().map(str::to_owned).collect(),
        None if !resource_scopes.is_empty() => resource_scopes.to_vec(),
        None => server_scopes
            .iter()
            .filter(|scope| *scope != "offline_access")
            .cloned()
            .collect(),
    };
    if server_scopes.iter().any(|scope| scope == "offline_access")
        && !scopes.iter().any(|scope| scope == "offline_access")
    {
        scopes.push("offline_access".to_owned());
    }
    scopes.join(" ")
}

/// The union of two space-separated scope lists, `current`'s order first.
pub fn union_scopes(current: &str, more: &str) -> String {
    let mut scopes: Vec<&str> = current.split_whitespace().collect();
    for scope in more.split_whitespace() {
        if !scopes.contains(&scope) {
            scopes.push(scope);
        }
    }
    scopes.join(" ")
}

/// How Glint got its client at an authorization server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Registration {
    /// The store entry's pre-registered credentials.
    Store,
    /// Glint's Client ID Metadata Document.
    Cimd,
    /// Dynamic Client Registration (new, or kept from before).
    Dcr,
}

/// Step 3: the store entry's credentials, else CIMD where the server takes it, else a
/// client kept from an earlier DCR with this `redirect`, else a new DCR (kept in the
/// keychain for the issuer). Neither: [`SignInError::NoRegistration`].
pub fn register(
    auth: &AuthServer,
    store_client: Option<Client>,
    store: &dyn Store,
    redirect: &str,
) -> Result<(Client, Registration), SignInError> {
    if let Some(client) = store_client {
        return Ok((client, Registration::Store));
    }
    if auth.cimd {
        return Ok((
            Client {
                client_id: CLIENT_ID_URL.to_owned(),
                client_secret: None,
                redirect_uri: None,
            },
            Registration::Cimd,
        ));
    }
    let Some(endpoint) = &auth.registration_endpoint else {
        return Err(SignInError::NoRegistration);
    };
    if let Some(kept) = read_client(store, &auth.issuer)
        && kept.redirect_uri.as_deref() == Some(redirect)
    {
        return Ok((kept, Registration::Dcr));
    }
    let body = json!({
        "client_name": "Glint",
        "redirect_uris": [redirect],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
        "application_type": "native",
    });
    let answer = send(
        "POST",
        endpoint,
        &[("Accept", "application/json")],
        Some(("application/json", body.to_string())),
    )?;
    if answer.status != 200 && answer.status != 201 {
        return Err(answered(&answer));
    }
    let value = answer.json().unwrap_or_default();
    let text = |key: &str| {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    let client = Client {
        client_id: text("client_id").ok_or(SignInError::Answered {
            status: answer.status,
            error: Some("no client_id".to_owned()),
        })?,
        client_secret: text("client_secret"),
        redirect_uri: Some(redirect.to_owned()),
    };
    store
        .write(&client_item(&auth.issuer), &client.to_json())
        .map_err(SignInError::Keychain)?;
    log::info!("MCP sign-in: registered Glint at {}", auth.issuer);
    Ok((client, Registration::Dcr))
}

/// The error of an answer that was not a success.
pub(crate) fn answered(answer: &Answer) -> SignInError {
    SignInError::Answered {
        status: answer.status,
        error: answer.error(),
    }
}

/// Step 4's address: PKCE S256, `state`, `resource` and `scope`.
pub fn authorization_url(
    auth: &AuthServer,
    client: &Client,
    pkce: &Pkce,
    state: &str,
    resource: &str,
    scope: &str,
    redirect: &str,
) -> String {
    let mut pairs = vec![
        ("response_type", "code"),
        ("client_id", client.client_id.as_str()),
        ("redirect_uri", redirect),
        ("code_challenge", pkce.challenge.as_str()),
        ("code_challenge_method", "S256"),
        ("state", state),
        ("resource", resource),
    ];
    if !scope.is_empty() {
        pairs.push(("scope", scope));
    }
    let separator = if auth.authorization_endpoint.contains('?') {
        '&'
    } else {
        '?'
    };
    format!("{}{separator}{}", auth.authorization_endpoint, form(&pairs))
}

/// What came back at the redirect.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CallbackAnswer {
    /// `code`.
    pub code: Option<String>,
    /// `state`.
    pub state: Option<String>,
    /// `iss` (RFC 9207).
    pub iss: Option<String>,
    /// `error`.
    pub error: Option<String>,
}

impl CallbackAnswer {
    /// Reads a query (`code=…&state=…`).
    pub fn from_query(query: &str) -> CallbackAnswer {
        let mut answer = CallbackAnswer::default();
        for (name, value) in super::query_pairs(query) {
            match name.as_str() {
                "code" => answer.code = Some(value),
                "state" => answer.state = Some(value),
                "iss" => answer.iss = Some(value),
                "error" => answer.error = Some(value),
                _ => {}
            }
        }
        answer
    }
}

/// Step 5's checks: the `state` sent, the `iss` of the server asked (required when it
/// says it sends one). The code, when they hold.
pub fn check_answer(
    answer: &CallbackAnswer,
    state: &str,
    auth: &AuthServer,
) -> Result<String, SignInError> {
    if answer.state.as_deref() != Some(state) {
        return Err(SignInError::WrongAnswer);
    }
    match &answer.iss {
        Some(iss) if iss.trim_end_matches('/') != auth.issuer.trim_end_matches('/') => {
            return Err(SignInError::WrongAnswer);
        }
        None if auth.iss_in_response => return Err(SignInError::WrongAnswer),
        _ => {}
    }
    if let Some(error) = &answer.error {
        return Err(SignInError::Refused(error.clone()));
    }
    answer.code.clone().ok_or(SignInError::WrongAnswer)
}

/// The one-shot listener on `127.0.0.1` the browser is sent back to.
pub struct Callback {
    listener: TcpListener,
    port: u16,
}

/// The page the browser shows once Glint has the answer.
const DONE_PAGE: &str = "<!doctype html><meta charset=utf-8><title>Glint</title>\
<p style=\"font:14px system-ui;margin:3em\">You can close this page and go back to Glint.</p>";

impl Callback {
    /// Listens on `port` when it is free (a DCR client was registered with it), else on
    /// any free port.
    pub fn bind(port: Option<u16>) -> Result<Callback, SignInError> {
        let listener = port
            .and_then(|port| TcpListener::bind(("127.0.0.1", port)).ok())
            .map_or_else(|| TcpListener::bind(("127.0.0.1", 0)), Ok)
            .map_err(|error| SignInError::Network(AnyError::new(error)))?;
        let port = listener
            .local_addr()
            .map_err(|error| SignInError::Network(AnyError::new(error)))?
            .port();
        listener
            .set_nonblocking(true)
            .map_err(|error| SignInError::Network(AnyError::new(error)))?;
        Ok(Callback { listener, port })
    }

    /// `http://127.0.0.1:<port>/callback`.
    pub fn redirect_uri(&self) -> String {
        format!("http://127.0.0.1:{}/callback", self.port)
    }

    /// Waits for the browser's answer at `/callback` until `deadline` or a cancel.
    /// Anything else asked of the listener gets a 404 and is ignored.
    pub fn wait(self, cancel: &Cancel, timeout: Duration) -> Result<CallbackAnswer, SignInError> {
        let deadline = Instant::now() + timeout;
        loop {
            if cancel.is_cancelled() {
                return Err(SignInError::Cancelled);
            }
            if Instant::now() >= deadline {
                return Err(SignInError::TimedOut);
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Some(answer) = answer_of(stream) {
                        return Ok(answer);
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    // The listener is polled so a cancel is seen without a connection.
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(error) => return Err(SignInError::Network(AnyError::new(error))),
            }
        }
    }
}

/// Reads one request; the answer when it is `GET /callback?…`.
fn answer_of(mut stream: TcpStream) -> Option<CallbackAnswer> {
    let _blocking = stream.set_nonblocking(false);
    let _timeout = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).ok()?;
    let target = line.split_whitespace().nth(1).unwrap_or_default();
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != "/callback" {
        let _answered = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return None;
    }
    let _answered = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{DONE_PAGE}",
        DONE_PAGE.len()
    );
    Some(CallbackAnswer::from_query(query))
}

/// The tokens of a token endpoint's answer. `before` is the refresh token kept when the
/// answer gives none (no rotation).
pub(crate) fn tokens_from(
    answer: &Answer,
    auth: &AuthServer,
    client: &Client,
    resource: &str,
    asked_scope: &str,
    before: Option<String>,
) -> Result<Tokens, SignInError> {
    if answer.status != 200 {
        return Err(answered(answer));
    }
    let value = answer.json().unwrap_or_default();
    let text = |key: &str| {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    let access_token = text("access_token")
        .filter(|token| !token.is_empty())
        .ok_or(SignInError::Answered {
            status: answer.status,
            error: Some("no access_token".to_owned()),
        })?;
    let now = super::now();
    Ok(Tokens {
        access_token,
        refresh_token: text("refresh_token").or(before),
        expires_at: value
            .get("expires_in")
            .and_then(serde_json::Value::as_u64)
            .map(|seconds| now + seconds),
        obtained_at: Some(now),
        scope: text("scope").unwrap_or_else(|| asked_scope.to_owned()),
        issuer: auth.issuer.clone(),
        client_id: client.client_id.clone(),
        token_endpoint: auth.token_endpoint.clone(),
        revocation_endpoint: auth.revocation_endpoint.clone(),
        resource: resource.to_owned(),
    })
}

/// Exchanges `code` for tokens, with the PKCE verifier and `resource`.
pub fn exchange(
    auth: &AuthServer,
    client: &Client,
    code: &str,
    verifier: &str,
    redirect: &str,
    resource: &str,
    scope: &str,
) -> Result<Tokens, SignInError> {
    let mut pairs = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect),
        ("client_id", client.client_id.as_str()),
        ("code_verifier", verifier),
        ("resource", resource),
    ];
    if let Some(secret) = &client.client_secret {
        pairs.push(("client_secret", secret.as_str()));
    }
    let answer = send(
        "POST",
        &auth.token_endpoint,
        &[("Accept", "application/json")],
        Some(("application/x-www-form-urlencoded", form(&pairs))),
    )?;
    tokens_from(&answer, auth, client, resource, scope, None)
}

/// What a sign-in is given.
#[derive(Clone, Debug)]
pub struct SignInOptions {
    /// The server's address, as its entry has it.
    pub url: String,
    /// The store entry's pre-registered client, if it has one.
    pub store_client: Option<Client>,
    /// How long the browser is waited for ([`WAIT`]).
    pub wait: Duration,
}

impl SignInOptions {
    /// A sign-in to `url` with no store client, waiting [`WAIT`].
    pub fn new(url: &str) -> SignInOptions {
        SignInOptions {
            url: url.to_owned(),
            store_client: None,
            wait: WAIT,
        }
    }
}

/// Runs a whole sign-in on the calling thread (a background one): discovery,
/// registration, the browser (`open` opens an address), the answer, the exchange; then a
/// check with the new token that signs in again with the union of scopes on `403
/// insufficient_scope`, at most [`STEP_UPS`] times. The tokens are kept in `store` under
/// the server's canonical address.
pub fn sign_in(
    options: &SignInOptions,
    store: &dyn Store,
    open: &dyn Fn(&str) -> Result<(), AnyError>,
    cancel: &Cancel,
) -> Result<Tokens, SignInError> {
    let found = discovery::discover(&options.url)?;
    let mut scope = scope_for(
        found.challenge_scope.as_deref(),
        &found.metadata.scopes_supported,
        &found.auth.scopes_supported,
    );
    let mut step_ups = 0;
    loop {
        let tokens = authorize(&found, &scope, options, store, open, cancel)?;
        // The check: a server that wants more scope says so to the new token. A server
        // that cannot be reached now keeps the sign-in: the agents will try.
        let probe = discovery::probe(&options.url, Some(&tokens.header())).ok();
        let more = probe
            .filter(|probe| probe.status == 403)
            .and_then(|probe| probe.challenge)
            .filter(|challenge| challenge.error.as_deref() == Some("insufficient_scope"))
            .and_then(|challenge| challenge.scope);
        if let Some(more) = more {
            let wider = union_scopes(&scope, &more);
            if step_ups < STEP_UPS && wider != scope {
                step_ups += 1;
                log::info!("MCP sign-in: {} asks for more scope", found.resource);
                scope = wider;
                continue;
            }
        }
        keep_tokens(store, &found.resource, &tokens).map_err(SignInError::Keychain)?;
        log::info!("MCP sign-in: signed in to {}", found.resource);
        return Ok(tokens);
    }
}

/// One round of steps 3 to 5 for `scope`.
fn authorize(
    found: &Discovered,
    scope: &str,
    options: &SignInOptions,
    store: &dyn Store,
    open: &dyn Fn(&str) -> Result<(), AnyError>,
    cancel: &Cancel,
) -> Result<Tokens, SignInError> {
    let kept_port = read_client(store, &found.auth.issuer)
        .and_then(|client| client.redirect_uri)
        .and_then(|redirect| port_of(&redirect));
    let callback = Callback::bind(kept_port)?;
    let redirect = callback.redirect_uri();
    let (client, _how) = register(&found.auth, options.store_client.clone(), store, &redirect)?;
    let pkce = Pkce::new();
    let state = random();
    let url = authorization_url(
        &found.auth,
        &client,
        &pkce,
        &state,
        &found.resource,
        scope,
        &redirect,
    );
    open(&url).map_err(SignInError::Network)?;
    let answer = callback.wait(cancel, options.wait)?;
    let code = check_answer(&answer, &state, &found.auth)?;
    exchange(
        &found.auth,
        &client,
        &code,
        &pkce.verifier,
        &redirect,
        &found.resource,
        scope,
    )
}

/// The port of `http://127.0.0.1:<port>/…`.
fn port_of(url: &str) -> Option<u16> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split('/').next()?;
    authority.rsplit_once(':')?.1.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes() {
        let listed = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            scope_for(Some("read"), &[], &listed(&["read", "offline_access"])),
            "read offline_access"
        );
        assert_eq!(scope_for(None, &listed(&["a", "b"]), &[]), "a b");
        assert_eq!(
            scope_for(None, &[], &listed(&["x", "offline_access"])),
            "x offline_access"
        );
        assert_eq!(union_scopes("a b", "b c"), "a b c");
        assert_eq!(port_of("http://127.0.0.1:5123/callback"), Some(5123));
    }
}
