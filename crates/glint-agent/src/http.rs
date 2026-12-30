//! HTTPS for the ACP registry and the agents' builds it lists, as the updater
//! has it (`glint-update`'s `fetch`): what the OS trusts, plain GETs with
//! nothing about the person in them.
//!
//! Only `https://` is read, redirects included, but for `http://` on this
//! machine, which is how the tests serve a registry and a build (the update
//! feed allows the same). Redirects are followed here, one at a time, so each
//! address is checked before it is asked.

use std::time::Duration;

use ureq::http::{Response, StatusCode};

/// Redirects followed at most.
const REDIRECTS: usize = 5;

/// Whether Glint reads from `url`: `https://` with a host, or `http://` on this
/// machine (`127.0.0.1`, `localhost`, `::1`).
pub fn allowed(url: &str) -> bool {
    if let Some(rest) = url.strip_prefix("https://") {
        return authority_host(rest).is_some_and(|host| !host.is_empty());
    }
    url.strip_prefix("http://")
        .and_then(authority_host)
        .is_some_and(|host| matches!(host, "127.0.0.1" | "localhost" | "::1"))
}

/// Whether a redirect from `from` may be followed to `to`: an address Glint
/// reads from, and never from `https://` back to `http://`, this machine's
/// included (as the update feed never continues over http).
pub(crate) fn may_follow(from: &str, to: &str) -> bool {
    allowed(to) && (!from.starts_with("https://") || to.starts_with("https://"))
}

/// The host `url` names, in lower case (`github.com`), for what the picker
/// says a build comes from.
pub fn host(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    authority_host(rest)
        .filter(|host| !host.is_empty())
        .map(str::to_ascii_lowercase)
}

/// The host of what follows `scheme://`: no user, no port, no brackets.
fn authority_host(rest: &str) -> Option<&str> {
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit('@').next()?;
    match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next(),
        None => authority.split(':').next(),
    }
}

/// Why a file was not read. `what` names it for a person ("the ACP registry").
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Neither `https://` nor this machine.
    #[error("{what} is at {url}, and Glint reads only from https:// addresses")]
    NotHttps { what: String, url: String },
    /// A request with a sign-in was sent on to another host.
    #[error("{what} moved to another server")]
    OtherServer { what: String },
    /// A redirect without an address.
    #[error("{what} moved without saying where")]
    MovedNowhere { what: String },
    /// A redirect to an address Glint does not read from.
    #[error("{what} moved to {to}, and Glint follows only https:// addresses")]
    MovedOffHttps { what: String, to: String },
    /// More redirects than are followed.
    #[error("{what} moved too many times")]
    MovedTooOften { what: String },
    /// The server's answer was not a 200.
    #[error("{}", status_text(what, *status))]
    Status { what: String, status: u16 },
    /// The request or its body failed on the way.
    #[error("{}", network_text(what, source))]
    Network { what: String, source: ureq::Error },
}

impl Error {
    /// The network failed for `what`.
    pub(crate) fn network(what: &str, source: ureq::Error) -> Self {
        Self::Network {
            what: what.to_string(),
            source,
        }
    }
}

/// How long a request may take.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Patience {
    /// The whole request, body included (`None`: as long as bytes come).
    pub total: Option<Duration>,
    /// One read: longer without a byte is a stall.
    pub per_read: Duration,
}

fn agent(url: &str, patience: Patience) -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig};
    ureq::Agent::config_builder()
        // What the OS trusts, so a company's own root certificate works.
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .https_only(url.starts_with("https://"))
        .user_agent(format!("Glint/{}", env!("CARGO_PKG_VERSION")))
        // Each one is checked by `get` before it is followed.
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(patience.total)
        .timeout_resolve(Some(Duration::from_secs(15)))
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(patience.per_read))
        .build()
        .new_agent()
}

/// The size the server gives for `url` (its `Content-Length` to a HEAD),
/// following redirects as [`get`] does; `None` when it gives none. Nothing is
/// downloaded: a card names the size before the person asks for the file.
pub fn size(url: &str) -> Option<u64> {
    let patience = Patience {
        total: Some(Duration::from_secs(30)),
        per_read: Duration::from_secs(30),
    };
    let mut url = url.to_string();
    for _ in 0..=REDIRECTS {
        if !allowed(&url) {
            return None;
        }
        let response = agent(&url, patience).head(&url).call().ok()?;
        let status = response.status();
        if status.is_redirection() {
            let next = absolute(&url, response.headers().get("location")?.to_str().ok()?);
            if !may_follow(&url, &next) {
                return None;
            }
            url = next;
            continue;
        }
        if status != StatusCode::OK {
            return None;
        }
        return response
            .headers()
            .get("content-length")?
            .to_str()
            .ok()?
            .trim()
            .parse()
            .ok();
    }
    None
}

/// GETs `url` (`what` names it in an error: "the ACP registry"), following
/// redirects only to addresses [`allowed`] takes. Anything but a 200 is an
/// error in words a person can act on.
pub(crate) fn get(
    url: &str,
    what: &str,
    patience: Patience,
) -> Result<Response<ureq::Body>, Error> {
    get_with(url, what, &[], patience)
}

/// [`get`] with request headers (a sign-in's `Authorization`). They go to every address
/// a redirect names, so a redirect that leaves the first host is not followed.
pub(crate) fn get_with(
    url: &str,
    what: &str,
    headers: &[(&str, String)],
    patience: Patience,
) -> Result<Response<ureq::Body>, Error> {
    let first_host = host(url);
    let what = || what.to_string();
    let mut url = url.to_string();
    for _ in 0..=REDIRECTS {
        if !allowed(&url) {
            return Err(Error::NotHttps { what: what(), url });
        }
        if !headers.is_empty() && host(&url) != first_host {
            return Err(Error::OtherServer { what: what() });
        }
        let mut request = agent(&url, patience).get(&url);
        for (name, value) in headers {
            request = request.header(*name, value.as_str());
        }
        let response = request.call().map_err(|source| Error::Network {
            what: what(),
            source,
        })?;
        let status = response.status();
        if status.is_redirection() {
            let Some(next) = response
                .headers()
                .get("location")
                .and_then(|location| location.to_str().ok())
            else {
                return Err(Error::MovedNowhere { what: what() });
            };
            let next = absolute(&url, next);
            if !may_follow(&url, &next) {
                return Err(Error::MovedOffHttps {
                    what: what(),
                    to: next,
                });
            }
            url = next;
            continue;
        }
        if status != StatusCode::OK {
            return Err(Error::Status {
                what: what(),
                status: status.as_u16(),
            });
        }
        return Ok(response);
    }
    Err(Error::MovedTooOften { what: what() })
}

/// A redirect's `Location` against the address it answered.
fn absolute(base: &str, location: &str) -> String {
    if location.contains("://") {
        return location.to_string();
    }
    let scheme_end = base.find("://").map_or(0, |at| at + 3);
    let origin_end = base[scheme_end..]
        .find('/')
        .map_or(base.len(), |at| scheme_end + at);
    if location.starts_with('/') {
        format!("{}{location}", &base[..origin_end])
    } else {
        let folder_end = base.rfind('/').filter(|&at| at >= origin_end);
        match folder_end {
            Some(at) => format!("{}/{location}", &base[..at]),
            None => format!("{}/{location}", &base[..origin_end]),
        }
    }
}

/// A refusal by status in words a person can act on.
fn status_text(what: &str, status: u16) -> String {
    match status {
        404 => format!("{what} was not found on the server (404)"),
        code => format!("the server answered {code} for {what}"),
    }
}

/// A network error in words a person can act on.
fn network_text(what: &str, error: &ureq::Error) -> String {
    use ureq::Error;
    match error {
        Error::StatusCode(code) => format!("the server answered {code} for {what}"),
        Error::HostNotFound => format!("the server of {what} was not found; are you online?"),
        Error::ConnectionFailed | Error::Io(_) => {
            format!("could not connect to the server of {what}; are you online?")
        }
        Error::Timeout(_) => format!("{what} did not come in time"),
        Error::BodyExceedsLimit(_) => format!("{what} is larger than it may be"),
        other => format!("could not read {what}: {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_server::{Reply, Server};

    #[test]
    fn https_or_this_machine() {
        assert!(allowed("https://cdn.agentclientprotocol.com/registry.json"));
        assert!(allowed("http://127.0.0.1:8080/registry.json"));
        assert!(allowed("http://localhost/registry.json"));
        assert!(allowed("http://[::1]:9000/registry.json"));
        assert!(!allowed("http://example.com/registry.json"));
        assert!(!allowed("http://localhost@example.com/registry.json"));
        assert!(!allowed("http://127.0.0.1.example.com/registry.json"));
        assert!(!allowed("ftp://example.com/x"));
        assert!(!allowed("https:///x"));
        assert_eq!(
            host("https://github.com/anomalyco/opencode/releases/x.zip").as_deref(),
            Some("github.com")
        );
        assert_eq!(
            host("https://DL.Google.com:443/x").as_deref(),
            Some("dl.google.com")
        );
        assert_eq!(host("file:///x"), None);
    }

    #[test]
    fn redirects_are_checked_one_by_one() {
        let server = Server::start(|path| match path {
            "/moved" => Reply::redirect("/here"),
            "/here" => Reply::ok("found"),
            "/away" => Reply::redirect("http://example.com/x"),
            _ => Reply::status(404),
        });
        let patience = Patience {
            total: Some(Duration::from_secs(10)),
            per_read: Duration::from_secs(10),
        };
        let mut response = get(&server.url("/moved"), "the file", patience).unwrap();
        assert_eq!(response.body_mut().read_to_string().unwrap(), "found");
        let refused = get(&server.url("/away"), "the file", patience).unwrap_err();
        assert!(
            matches!(&refused, Error::MovedOffHttps { to, .. } if to == "http://example.com/x"),
            "{refused:?}"
        );
        assert!(refused.to_string().contains("https://"), "{refused}");
        assert_eq!(server.paths(), ["/moved", "/here", "/away"]);
        let missing = get(&server.url("/nothing"), "the file", patience).unwrap_err();
        assert!(
            matches!(missing, Error::Status { status: 404, .. }),
            "{missing:?}"
        );
        assert!(missing.to_string().contains("404"), "{missing}");
        assert_eq!(
            absolute("https://a.b/c/d.json", "e.json"),
            "https://a.b/c/e.json"
        );
        // Once on https, a redirect never goes to http, this machine included.
        assert!(may_follow(
            "https://cdn.example/r.json",
            "https://other.example/r.json"
        ));
        assert!(!may_follow(
            "https://cdn.example/r.json",
            "http://127.0.0.1:9/x"
        ));
        assert!(!may_follow(
            "https://cdn.example/r.json",
            "http://example.com/x"
        ));
        assert!(may_follow("http://127.0.0.1:9/a", "http://127.0.0.1:9/b"));
        assert!(may_follow(
            "http://127.0.0.1:9/a",
            "https://cdn.example/r.json"
        ));
        assert_eq!(absolute("https://a.b", "e.json"), "https://a.b/e.json");
        assert_eq!(absolute("https://a.b/c/d", "/e"), "https://a.b/e");
    }
}
