//! Glint's own OAuth sign-in to remote MCP servers.
//!
//! One sign-in per server address serves every agent and every profile. This module finds where a
//! server signs in ([`discovery`]), registers Glint there and runs the browser's part ([`flow`]),
//! and keeps the tokens fresh and gives them back ([`refresh`]). Everything is plain `ureq` on std
//! threads, no async runtime.
//!
//! The tokens live in a [`Store`] (the system keychain in the app, memory in tests) under
//! [`token_item`] of the server's [`canonical_url`]; a client Glint registered with
//! Dynamic Client Registration lives under [`client_item`] of its issuer. Nothing here
//! writes a token, a refresh token, a code or a client secret to a log.

pub mod discovery;
pub mod flow;
pub mod refresh;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use glint_platform::error::AnyError;
use serde_json::{Value, json};

pub use flow::{Cancel, SignInOptions, sign_in};
pub use refresh::{header_now, sign_out};

/// Where Glint's Client ID Metadata Document is served (`site/app/mcp/client.json/client.json`).
pub const CLIENT_ID_URL: &str = "https://tryglint.dev/mcp/client.json";

/// The server's address as the MCP authorization spec makes it canonical: scheme and
/// host lower-cased, the default port dropped, no query, no fragment, no trailing slash.
/// `None` for an address that is not `http://` or `https://` with a host.
pub fn canonical_url(url: &str) -> Option<String> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let rest = rest.split('#').next().unwrap_or_default();
    let rest = rest.split('?').next().unwrap_or_default();
    let (authority, path) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, ""),
    };
    // A user in the address is not part of the server's name.
    let authority = authority.rsplit('@').next().unwrap_or_default();
    let (host, port) = match authority.strip_prefix('[') {
        Some(v6) => {
            let (host, after) = v6.split_once(']')?;
            (
                format!("[{}]", host.to_ascii_lowercase()),
                after.strip_prefix(':'),
            )
        }
        None => match authority.split_once(':') {
            Some((host, port)) => (host.to_ascii_lowercase(), Some(port)),
            None => (authority.to_ascii_lowercase(), None),
        },
    };
    if host.is_empty() || host == "[]" {
        return None;
    }
    let default_port = if scheme == "https" { "443" } else { "80" };
    let port = match port {
        Some(port) if !port.is_empty() && port != default_port => format!(":{port}"),
        _ => String::new(),
    };
    let path = path.trim_end_matches('/');
    Some(format!("{scheme}://{host}{port}{path}"))
}

/// The keychain item of a server's sign-in: `glint-mcp-oauth://<canonical URL>`.
pub fn token_item(canonical: &str) -> String {
    format!("glint-mcp-oauth://{canonical}")
}

/// The keychain item of a client Glint registered with an authorization server:
/// `glint-mcp-client://<issuer>`.
pub fn client_item(issuer: &str) -> String {
    format!("glint-mcp-client://{issuer}")
}

/// Why a [`Store`] refused, as its system said it.
pub type StoreError = AnyError;

/// Where secrets are kept: the system keychain in the app, memory in tests. Every call
/// may block (a keychain asks the system); none is made on the UI thread.
pub trait Store: Send + Sync {
    /// The value kept under `item`, if any.
    fn read(&self, item: &str) -> Result<Option<Vec<u8>>, StoreError>;
    /// Keeps `value` under `item`, over what was there.
    fn write(&self, item: &str, value: &[u8]) -> Result<(), StoreError>;
    /// Forgets `item`; forgetting what is not there is not an error.
    fn delete(&self, item: &str) -> Result<(), StoreError>;
}

/// A [`Store`] in memory, for tests and for the app's tests.
#[derive(Clone, Default)]
pub struct MemoryStore(Arc<Mutex<BTreeMap<String, Vec<u8>>>>);

impl MemoryStore {
    /// The names of the items kept.
    pub fn items(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .cloned()
            .collect()
    }
}

impl Store for MemoryStore {
    fn read(&self, item: &str) -> Result<Option<Vec<u8>>, StoreError> {
        Ok(self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(item)
            .cloned())
    }

    fn write(&self, item: &str, value: &[u8]) -> Result<(), StoreError> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(item.to_owned(), value.to_vec());
        Ok(())
    }

    fn delete(&self, item: &str) -> Result<(), StoreError> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(item);
        Ok(())
    }
}

/// A sign-in as the keychain keeps it (`glint-mcp-oauth://…`): the spec's `access_token`,
/// `refresh_token`, `expires_at`, `scope`, `issuer` and `client_id`, and what a refresh
/// and a sign-out need without asking the server again.
#[derive(Clone, PartialEq, Eq)]
pub struct Tokens {
    /// The bearer token the agents send.
    pub access_token: String,
    /// The token that gets a new one, when the server gave one.
    pub refresh_token: Option<String>,
    /// When the access token expires, in seconds since 1970; `None`: used until a 401.
    pub expires_at: Option<u64>,
    /// When the access token was given, in seconds since 1970: a short-lived token is
    /// refreshed halfway through its life rather than [`refresh::EARLY`] before expiry.
    pub obtained_at: Option<u64>,
    /// The scopes granted, space-separated.
    pub scope: String,
    /// The authorization server's issuer.
    pub issuer: String,
    /// The client the tokens were given to.
    pub client_id: String,
    /// Where a refresh goes.
    pub token_endpoint: String,
    /// Where a sign-out revokes the tokens, when the server offers it (RFC 7009).
    pub revocation_endpoint: Option<String>,
    /// The `resource` the tokens are for (RFC 8707).
    pub resource: String,
}

// Written by hand so a token never reaches a log through `{:?}`.
impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens")
            .field("expires_at", &self.expires_at)
            .field("scope", &self.scope)
            .field("issuer", &self.issuer)
            .field("resource", &self.resource)
            .finish_non_exhaustive()
    }
}

impl Tokens {
    /// The JSON the keychain keeps.
    pub fn to_json(&self) -> Vec<u8> {
        let mut value = json!({
            "access_token": self.access_token,
            "scope": self.scope,
            "issuer": self.issuer,
            "client_id": self.client_id,
            "token_endpoint": self.token_endpoint,
            "resource": self.resource,
        });
        if let Some(refresh) = &self.refresh_token {
            value["refresh_token"] = json!(refresh);
        }
        if let Some(at) = self.expires_at {
            value["expires_at"] = json!(at);
        }
        if let Some(at) = self.obtained_at {
            value["obtained_at"] = json!(at);
        }
        if let Some(revoke) = &self.revocation_endpoint {
            value["revocation_endpoint"] = json!(revoke);
        }
        value.to_string().into_bytes()
    }

    /// Reads what [`Tokens::to_json`] wrote; `None` for anything else.
    pub fn from_json(bytes: &[u8]) -> Option<Tokens> {
        let value: Value = serde_json::from_slice(bytes).ok()?;
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
        Some(Tokens {
            access_token: text("access_token").filter(|token| !token.is_empty())?,
            refresh_token: text("refresh_token"),
            expires_at: value.get("expires_at").and_then(Value::as_u64),
            obtained_at: value.get("obtained_at").and_then(Value::as_u64),
            scope: text("scope").unwrap_or_default(),
            issuer: text("issuer").unwrap_or_default(),
            client_id: text("client_id").unwrap_or_default(),
            token_endpoint: text("token_endpoint")?,
            revocation_endpoint: text("revocation_endpoint"),
            resource: text("resource").unwrap_or_default(),
        })
    }

    /// The `Authorization` header's value: `Bearer <token>`.
    pub fn header(&self) -> String {
        format!("Bearer {}", self.access_token)
    }
}

/// A client registered with an authorization server: given by a store entry, Glint's
/// CIMD address, or one Dynamic Client Registration gave.
#[derive(Clone, PartialEq, Eq)]
pub struct Client {
    /// Its `client_id`.
    pub client_id: String,
    /// Its secret, when the server gave one.
    pub client_secret: Option<String>,
    /// The redirect address it was registered with (DCR), when it names a port.
    pub redirect_uri: Option<String>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("client_id", &self.client_id)
            .field("redirect_uri", &self.redirect_uri)
            .finish_non_exhaustive()
    }
}

impl Client {
    /// The JSON the keychain keeps for a registered client.
    pub fn to_json(&self) -> Vec<u8> {
        let mut value = json!({ "client_id": self.client_id });
        if let Some(secret) = &self.client_secret {
            value["client_secret"] = json!(secret);
        }
        if let Some(redirect) = &self.redirect_uri {
            value["redirect_uri"] = json!(redirect);
        }
        value.to_string().into_bytes()
    }

    /// Reads what [`Client::to_json`] wrote.
    pub fn from_json(bytes: &[u8]) -> Option<Client> {
        let value: Value = serde_json::from_slice(bytes).ok()?;
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
        Some(Client {
            client_id: text("client_id")?,
            client_secret: text("client_secret"),
            redirect_uri: text("redirect_uri"),
        })
    }
}

/// The sign-in kept for `canonical`, if any.
pub fn read_tokens(store: &dyn Store, canonical: &str) -> Option<Tokens> {
    store
        .read(&token_item(canonical))
        .ok()
        .flatten()
        .and_then(|bytes| Tokens::from_json(&bytes))
}

/// Keeps `tokens` as the sign-in of `canonical`.
pub fn keep_tokens(store: &dyn Store, canonical: &str, tokens: &Tokens) -> Result<(), StoreError> {
    store.write(&token_item(canonical), &tokens.to_json())
}

/// The client kept for `issuer`, if Glint registered one there.
pub fn read_client(store: &dyn Store, issuer: &str) -> Option<Client> {
    store
        .read(&client_item(issuer))
        .ok()
        .flatten()
        .and_then(|bytes| Client::from_json(&bytes))
}

/// Where a server's Glint sign-in stands, as the window and the cards say it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Status {
    /// Signed in: every agent uses it.
    SignedIn,
    /// No sign-in, or it could not be kept fresh.
    NeedsSignIn,
    /// A sign-in is running (the browser is open).
    SigningIn,
}

impl Status {
    /// "Signed in", "Needs sign-in", "Signing in…".
    pub fn label(self) -> &'static str {
        match self {
            Status::SignedIn => "Signed in",
            Status::NeedsSignIn => "Needs sign-in",
            Status::SigningIn => "Signing in…",
        }
    }
}

/// Seconds since 1970, by the wall clock (it keeps counting while the computer sleeps).
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default()
}

/// `text` with every byte outside RFC 3986's unreserved set percent-encoded, for a query
/// or a form.
pub(crate) fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(char::from(byte));
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// A query's or a form's value with `+` and `%XX` decoded.
pub(crate) fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'+' => out.push(b' '),
            b'%' if at + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[at + 1..at + 3]).unwrap_or_default();
                match u8::from_str_radix(hex, 16) {
                    Ok(byte) => {
                        out.push(byte);
                        at += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            byte => out.push(byte),
        }
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `name=value&…` with each value encoded.
pub(crate) fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(name, value)| format!("{name}={}", encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// The pairs of a query (`a=1&b=2`), decoded.
pub(crate) fn query_pairs(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| match pair.split_once('=') {
            Some((name, value)) => (decode(name), decode(value)),
            None => (decode(pair), String::new()),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Canonical URLs, and two entries of one server share one key.
    #[test]
    fn canonical_url() {
        let canonical = super::canonical_url;
        assert_eq!(
            canonical("HTTPS://MCP.Linear.App/mcp").as_deref(),
            Some("https://mcp.linear.app/mcp")
        );
        assert_eq!(
            canonical("https://mcp.linear.app:443/mcp/").as_deref(),
            Some("https://mcp.linear.app/mcp")
        );
        assert_eq!(
            canonical("http://localhost:80/").as_deref(),
            Some("http://localhost")
        );
        assert_eq!(
            canonical("http://127.0.0.1:8931/mcp?x=1#top").as_deref(),
            Some("http://127.0.0.1:8931/mcp")
        );
        assert_eq!(
            canonical("https://example.com:8443").as_deref(),
            Some("https://example.com:8443")
        );
        // The path keeps its case: only scheme and host are names.
        assert_eq!(
            canonical("https://Example.com/Tenant/MCP").as_deref(),
            Some("https://example.com/Tenant/MCP")
        );
        assert_eq!(canonical("ftp://example.com"), None);
        assert_eq!(canonical("https://"), None);
        assert_eq!(canonical("not a url"), None);

        // The person's `linear` and the project's `linear` written another way share
        // one keychain item.
        let yours = canonical("https://mcp.linear.app/mcp").unwrap_or_default();
        let project = canonical("https://MCP.LINEAR.APP:443/mcp/").unwrap_or_default();
        assert_eq!(token_item(&yours), token_item(&project));
        assert_eq!(
            token_item(&yours),
            "glint-mcp-oauth://https://mcp.linear.app/mcp"
        );
    }

    #[test]
    fn tokens_round_trip_and_debug_hides_secrets() {
        let tokens = Tokens {
            access_token: "at-secret".into(),
            refresh_token: Some("rt-secret".into()),
            expires_at: Some(42),
            obtained_at: None,
            scope: "read write".into(),
            issuer: "https://auth.example".into(),
            client_id: "client".into(),
            token_endpoint: "https://auth.example/token".into(),
            revocation_endpoint: None,
            resource: "https://mcp.example/mcp".into(),
        };
        assert_eq!(Tokens::from_json(&tokens.to_json()), Some(tokens.clone()));
        let shown = format!("{tokens:?}");
        assert!(!shown.contains("at-secret") && !shown.contains("rt-secret"));
    }

    #[test]
    fn encoding() {
        assert_eq!(encode("a b/c?"), "a%20b%2Fc%3F");
        assert_eq!(decode("a%20b+c%2F"), "a b c/");
        assert_eq!(
            query_pairs("code=x%2By&state=s"),
            [("code".into(), "x+y".into()), ("state".into(), "s".into())]
        );
    }
}
