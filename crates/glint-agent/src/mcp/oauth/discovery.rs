//! Where a remote MCP server signs in: its Protected Resource Metadata (RFC 9728) and its
//! authorization server's metadata (RFC 8414 and OpenID Connect Discovery).

use std::io::Read as _;
use std::time::Duration;

use glint_platform::error::AnyError;
use serde_json::{Value, json};

use super::StoreError;

/// Why a sign-in failed, in words the card puts after "Could not sign in to Linear: ".
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignInError {
    /// The server could not be reached.
    Network(AnyError),
    /// A server answered with an error: its status and OAuth `error`, when it gave one.
    Answered {
        /// The HTTP status.
        status: u16,
        /// The OAuth error (`invalid_scope`), when the body had one.
        error: Option<String>,
    },
    /// The page sent back an OAuth error (`access_denied`).
    Refused(String),
    /// Neither the server nor its well-known addresses say where to sign in.
    NoMetadata,
    /// The authorization server's document names another issuer than the one asked.
    IssuerMismatch,
    /// The authorization server takes neither CIMD nor Dynamic Client Registration.
    NoRegistration,
    /// The answer at the redirect does not belong to this sign-in (`state`, `iss`).
    WrongAnswer,
    /// No answer came in time from the browser.
    TimedOut,
    /// The person cancelled.
    Cancelled,
    /// The keychain refused.
    Keychain(StoreError),
}

impl SignInError {
    /// The card's line after "Could not sign in to <server>: ", or the whole of it for
    /// [`SignInError::NoRegistration`]: "Linear does not let apps register; use a token
    /// instead.".
    pub fn why(&self, server: &str) -> String {
        match self {
            SignInError::Network(why) => format!("the server could not be reached ({why})."),
            SignInError::Answered {
                status,
                error: Some(error),
            } => format!("the server answered {status} {error}."),
            SignInError::Answered {
                status,
                error: None,
            } => {
                format!("the server answered {status}.")
            }
            SignInError::Refused(error) => format!("the page answered {error}."),
            SignInError::NoMetadata => "the server does not say where to sign in.".to_owned(),
            SignInError::IssuerMismatch => {
                "the sign-in server named itself differently than it was asked.".to_owned()
            }
            SignInError::NoRegistration => {
                format!("{server} does not let apps register; use a token instead.")
            }
            SignInError::WrongAnswer => "the answer did not come from this sign-in.".to_owned(),
            SignInError::TimedOut => "the page was closed.".to_owned(),
            SignInError::Cancelled => "it was cancelled.".to_owned(),
            SignInError::Keychain(why) => format!("the keychain refused ({why})."),
        }
    }
}

/// The card's words, for a server not named.
impl std::fmt::Display for SignInError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.why("the server"))
    }
}

impl std::error::Error for SignInError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            SignInError::Network(why) | SignInError::Keychain(why) => Some(why),
            _ => None,
        }
    }
}

/// One answer, read whole.
#[derive(Clone, Debug)]
pub(crate) struct Answer {
    pub status: u16,
    pub www_authenticate: Option<String>,
    pub body: String,
}

impl Answer {
    pub fn json(&self) -> Option<Value> {
        serde_json::from_str(&self.body).ok()
    }

    /// The OAuth `error` of a JSON body.
    pub fn error(&self) -> Option<String> {
        self.json()?
            .get("error")
            .and_then(Value::as_str)
            .map(str::to_owned)
    }
}

/// Sends one request. Only `https://` and `http://` on this machine are asked; redirects
/// are not followed (an OAuth endpoint has no business redirecting a client).
pub(crate) fn send(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<(&str, String)>,
) -> Result<Answer, SignInError> {
    if !crate::http::allowed(url) {
        return Err(SignInError::Network(AnyError::new(format!(
            "{url} is not an https:// address"
        ))));
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .user_agent(format!("Glint/{}", env!("CARGO_PKG_VERSION")))
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .new_agent();
    let mut request = ureq::http::Request::builder().method(method).uri(url);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let result = match body {
        Some((content_type, body)) => {
            let request = request
                .header("Content-Type", content_type)
                .body(body.into_bytes())
                .map_err(|error| SignInError::Network(AnyError::new(error)))?;
            agent.run(request)
        }
        None => {
            let request = request
                .body(())
                .map_err(|error| SignInError::Network(AnyError::new(error)))?;
            agent.run(request)
        }
    };
    let mut response = result.map_err(|error| SignInError::Network(AnyError::new(error)))?;
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    };
    let www_authenticate = header("www-authenticate");
    let status = response.status().as_u16();
    let mut body = String::new();
    // A body that cannot be read is an empty one: the status says enough.
    if response
        .body_mut()
        .as_reader()
        .take(4 << 20)
        .read_to_string(&mut body)
        .is_err()
    {
        body.clear();
    }
    Ok(Answer {
        status,
        www_authenticate,
        body,
    })
}

/// A GET of a JSON document; `None` for anything but a 200 with JSON.
fn get_json(url: &str) -> Result<Option<Value>, SignInError> {
    let answer = send("GET", url, &[("Accept", "application/json")], None)?;
    Ok((answer.status == 200).then(|| answer.json()).flatten())
}

/// A `WWW-Authenticate: Bearer …` challenge's parameters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Challenge {
    /// `resource_metadata`: where the Protected Resource Metadata is.
    pub resource_metadata: Option<String>,
    /// `scope`: what the server asks for.
    pub scope: Option<String>,
    /// `error`: `invalid_token`, `insufficient_scope`.
    pub error: Option<String>,
}

/// The parameters of a `Bearer` challenge, if `value` holds one.
pub fn parse_challenge(value: &str) -> Option<Challenge> {
    let at = value.to_ascii_lowercase().find("bearer")?;
    let mut rest = value[at + "bearer".len()..].trim_start();
    let mut challenge = Challenge::default();
    while !rest.is_empty() {
        let Some((name, after)) = rest.split_once('=') else {
            break;
        };
        let name = name
            .trim()
            .trim_start_matches(',')
            .trim()
            .to_ascii_lowercase();
        let after = after.trim_start();
        let (value, next) = if let Some(quoted) = after.strip_prefix('"') {
            let end = quoted.find('"').unwrap_or(quoted.len());
            (&quoted[..end], quoted.get(end + 1..).unwrap_or_default())
        } else {
            let end = after.find(',').unwrap_or(after.len());
            (after[..end].trim(), &after[end..])
        };
        match name.as_str() {
            "resource_metadata" => challenge.resource_metadata = Some(value.to_owned()),
            "scope" => challenge.scope = Some(value.to_owned()),
            "error" => challenge.error = Some(value.to_owned()),
            _ => {}
        }
        rest = next.trim_start().trim_start_matches(',').trim_start();
    }
    Some(challenge)
}

/// `scheme://host[:port]` of `url`, and its path without a trailing slash ("" for none).
fn origin_and_path(url: &str) -> (String, String) {
    let scheme_end = url.find("://").map_or(0, |at| at + 3);
    let rest = &url[scheme_end..];
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    match rest.find('/') {
        Some(at) => (
            url[..scheme_end + at].to_owned(),
            rest[at..].trim_end_matches('/').to_owned(),
        ),
        None => (url[..scheme_end + rest.len()].to_owned(), String::new()),
    }
}

/// Where Protected Resource Metadata is looked for when the server's challenge names no
/// address: path insertion first, then the root (RFC 9728, MCP authorization).
pub fn prm_urls(server_url: &str) -> Vec<String> {
    let (origin, path) = origin_and_path(server_url);
    let mut urls = Vec::new();
    if !path.is_empty() {
        urls.push(format!(
            "{origin}/.well-known/oauth-protected-resource{path}"
        ));
    }
    urls.push(format!("{origin}/.well-known/oauth-protected-resource"));
    urls
}

/// Where an issuer's metadata is looked for, in order: with a path, RFC 8414's path
/// insertion, OIDC's path insertion, OIDC's path append; without one, RFC 8414's, then
/// OIDC's.
pub fn as_metadata_urls(issuer: &str) -> Vec<String> {
    let (origin, path) = origin_and_path(issuer);
    if path.is_empty() {
        vec![
            format!("{origin}/.well-known/oauth-authorization-server"),
            format!("{origin}/.well-known/openid-configuration"),
        ]
    } else {
        vec![
            format!("{origin}/.well-known/oauth-authorization-server{path}"),
            format!("{origin}/.well-known/openid-configuration{path}"),
            format!("{origin}{path}/.well-known/openid-configuration"),
        ]
    }
}

/// What the server answered to an unauthenticated request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Probe {
    /// The status (401 when it wants a sign-in).
    pub status: u16,
    /// Its `Bearer` challenge, when it gave one.
    pub challenge: Option<Challenge>,
}

/// The MCP `initialize` a probe and a check send.
pub(crate) fn initialize_body() -> String {
    json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "glint", "version": env!("CARGO_PKG_VERSION") },
        },
    })
    .to_string()
}

/// POSTs `initialize` to the server, with `authorization` when given, and reads its
/// challenge.
pub fn probe(server_url: &str, authorization: Option<&str>) -> Result<Probe, SignInError> {
    let mut headers = vec![("Accept", "application/json, text/event-stream")];
    if let Some(value) = authorization {
        headers.push(("Authorization", value));
    }
    let answer = send(
        "POST",
        server_url,
        &headers,
        Some(("application/json", initialize_body())),
    )?;
    Ok(Probe {
        status: answer.status,
        challenge: answer.www_authenticate.as_deref().and_then(parse_challenge),
    })
}

/// A server's Protected Resource Metadata, the parts Glint uses.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResourceMetadata {
    /// `resource`: the server's own name for itself.
    pub resource: Option<String>,
    /// `authorization_servers`: the issuers it trusts.
    pub authorization_servers: Vec<String>,
    /// `scopes_supported`.
    pub scopes_supported: Vec<String>,
}

fn strings(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// Finds the Protected Resource Metadata: the challenge's `resource_metadata`, else the
/// well-known addresses in order.
pub fn resource_metadata(
    server_url: &str,
    challenge: Option<&Challenge>,
) -> Result<ResourceMetadata, SignInError> {
    let named = challenge.and_then(|challenge| challenge.resource_metadata.clone());
    let urls = match named {
        Some(url) => vec![url],
        None => prm_urls(server_url),
    };
    for url in urls {
        if let Some(value) = get_json(&url)? {
            let metadata = ResourceMetadata {
                resource: value
                    .get("resource")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                authorization_servers: strings(&value, "authorization_servers"),
                scopes_supported: strings(&value, "scopes_supported"),
            };
            if !metadata.authorization_servers.is_empty() {
                return Ok(metadata);
            }
        }
    }
    Err(SignInError::NoMetadata)
}

/// An authorization server's metadata, the parts Glint uses.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuthServer {
    /// `issuer`, as asked and as the document confirms.
    pub issuer: String,
    /// `authorization_endpoint`.
    pub authorization_endpoint: String,
    /// `token_endpoint`.
    pub token_endpoint: String,
    /// `registration_endpoint` (DCR).
    pub registration_endpoint: Option<String>,
    /// `revocation_endpoint` (RFC 7009).
    pub revocation_endpoint: Option<String>,
    /// `scopes_supported`.
    pub scopes_supported: Vec<String>,
    /// `client_id_metadata_document_supported` (CIMD).
    pub cimd: bool,
    /// `authorization_response_iss_parameter_supported` (RFC 9207).
    pub iss_in_response: bool,
}

/// Fetches `issuer`'s metadata from the addresses of [`as_metadata_urls`], in order. A
/// document whose `issuer` is not the one asked fails the sign-in.
pub fn auth_server(issuer: &str) -> Result<AuthServer, SignInError> {
    for url in as_metadata_urls(issuer) {
        let Some(value) = get_json(&url)? else {
            continue;
        };
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
        let named = text("issuer").unwrap_or_default();
        if named.trim_end_matches('/') != issuer.trim_end_matches('/') {
            return Err(SignInError::IssuerMismatch);
        }
        let (Some(authorization_endpoint), Some(token_endpoint)) =
            (text("authorization_endpoint"), text("token_endpoint"))
        else {
            continue;
        };
        return Ok(AuthServer {
            issuer: named,
            authorization_endpoint,
            token_endpoint,
            registration_endpoint: text("registration_endpoint"),
            revocation_endpoint: text("revocation_endpoint"),
            scopes_supported: strings(&value, "scopes_supported"),
            cimd: value
                .get("client_id_metadata_document_supported")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            iss_in_response: value
                .get("authorization_response_iss_parameter_supported")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        });
    }
    Err(SignInError::NoMetadata)
}

/// All a sign-in needs to know about a server before the browser opens.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Discovered {
    /// The server's canonical address, the `resource` of every request.
    pub resource: String,
    /// The scope its challenge asked for.
    pub challenge_scope: Option<String>,
    /// Its Protected Resource Metadata.
    pub metadata: ResourceMetadata,
    /// Its first authorization server.
    pub auth: AuthServer,
}

/// The first two steps of a sign-in: probe, Protected Resource Metadata, the first
/// authorization server's metadata.
pub fn discover(server_url: &str) -> Result<Discovered, SignInError> {
    let probe = probe(server_url, None)?;
    let metadata = resource_metadata(server_url, probe.challenge.as_ref())?;
    let issuer = metadata
        .authorization_servers
        .first()
        .cloned()
        .ok_or(SignInError::NoMetadata)?;
    let auth = auth_server(&issuer)?;
    let resource = super::canonical_url(server_url).unwrap_or_else(|| server_url.to_owned());
    Ok(Discovered {
        resource,
        challenge_scope: probe.challenge.and_then(|challenge| challenge.scope),
        metadata,
        auth,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenges() {
        let challenge = parse_challenge(
            r#"Bearer realm="x", resource_metadata="https://a/.well-known/oauth-protected-resource", scope="read write""#,
        );
        assert_eq!(
            challenge,
            Some(Challenge {
                resource_metadata: Some(
                    "https://a/.well-known/oauth-protected-resource".to_owned()
                ),
                scope: Some("read write".to_owned()),
                error: None,
            })
        );
        let step_up = parse_challenge(r#"Bearer error="insufficient_scope", scope="admin""#);
        assert_eq!(
            step_up.and_then(|c| c.error).as_deref(),
            Some("insufficient_scope")
        );
        assert_eq!(parse_challenge("Basic realm=x"), None);
    }

    #[test]
    fn well_known_addresses() {
        assert_eq!(
            prm_urls("https://mcp.example.com/public/mcp"),
            [
                "https://mcp.example.com/.well-known/oauth-protected-resource/public/mcp",
                "https://mcp.example.com/.well-known/oauth-protected-resource",
            ]
        );
        assert_eq!(
            prm_urls("https://mcp.example.com"),
            ["https://mcp.example.com/.well-known/oauth-protected-resource"]
        );
        assert_eq!(
            as_metadata_urls("https://auth.example.com/tenant1"),
            [
                "https://auth.example.com/.well-known/oauth-authorization-server/tenant1",
                "https://auth.example.com/.well-known/openid-configuration/tenant1",
                "https://auth.example.com/tenant1/.well-known/openid-configuration",
            ]
        );
        assert_eq!(
            as_metadata_urls("https://auth.example.com"),
            [
                "https://auth.example.com/.well-known/oauth-authorization-server",
                "https://auth.example.com/.well-known/openid-configuration",
            ]
        );
    }
}
