//! The network the extensions' downloads and the store use: HTTPS with the
//! system's roots (plain HTTP only to this machine, for the tests'
//! stand-ins), and npm's and GitHub's answers about a program's versions.

use std::time::Duration;

use serde_json::Value;

use super::Error;

/// The largest answer about a version read (npm's manifest of one version).
const MAX_METADATA: u64 = 8 * 1024 * 1024;

/// Where downloads come from: npm's registry and GitHub.
///
/// GitHub's releases are read from its web pages (`/releases/latest`
/// redirects to the newest tag, `/releases/download/<tag>/<file>` is a file
/// of it), not from its API: the API allows 60 requests an hour to everyone
/// behind one address without signing in, which an office's network uses up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sources {
    /// npm's registry: `https://registry.npmjs.org`.
    pub npm: String,
    /// GitHub: `https://github.com`.
    pub github: String,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            npm: "https://registry.npmjs.org".into(),
            github: "https://github.com".into(),
        }
    }
}

/// Whether `url` is on this machine: the stand-in sources of tests, which
/// speak plain HTTP. Everything else is HTTPS only.
fn is_loopback(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = match authority.find(']') {
        Some(end) => &authority[..=end],
        None => authority.split(':').next().unwrap_or(""),
    };
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

/// The host of `url`: `registry.npmjs.org`.
pub(crate) fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    match host.rsplit_once(':') {
        Some((name, port)) if port.chars().all(|c| c.is_ascii_digit()) => name.to_string(),
        _ => host.to_string(),
    }
}

/// An agent for `url`: HTTPS with the system's roots, plain HTTP only to this
/// machine (and then no proxy).
pub(crate) fn agent(url: &str) -> ureq::Agent {
    agent_with(url, 10)
}

/// [`agent`] that follows at most `redirects` redirects (0: none, the
/// redirect is the answer).
fn agent_with(url: &str, redirects: u32) -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig};
    let local = is_loopback(url);
    let mut config = ureq::Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .https_only(!local)
        .max_redirects(redirects)
        .user_agent(concat!("Glint/", env!("CARGO_PKG_VERSION")))
        .timeout_resolve(Some(Duration::from_secs(15)))
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(30)));
    if local {
        config = config.proxy(None);
    }
    config.build().new_agent()
}

/// What went wrong asking `url`, with its host.
pub(crate) fn source_error(url: &str, error: impl std::fmt::Display) -> Error {
    Error::Source(format!("{}: {error}", host_of(url)))
}

/// What went wrong asking `url`, in words: `github.com answered 503`.
pub(crate) fn http_error(url: &str, error: ureq::Error) -> Error {
    Error::Source(http_error_text(url, &error))
}

/// Why `url` gave nothing, by its host, in words for the interface.
pub(crate) fn http_error_text(url: &str, error: &ureq::Error) -> String {
    let host = host_of(url);
    match error {
        ureq::Error::StatusCode(403 | 429) => {
            format!("{host} refuses for now (too many requests); try again later")
        }
        ureq::Error::StatusCode(code) => format!("{host} answered {code}"),
        ureq::Error::Timeout(_) => format!("{host} did not answer in time"),
        ureq::Error::HostNotFound => format!("{host} was not found (is this computer online?)"),
        ureq::Error::ConnectionFailed => format!("could not connect to {host}"),
        ureq::Error::BodyExceedsLimit(_) => format!("{host} sent more than was expected"),
        error => format!("{host}: {error}"),
    }
}

fn get_json(url: &str, accept: &str) -> Result<Value, Error> {
    let text = agent(url)
        .get(url)
        .header("Accept", accept)
        .call()
        .map_err(|error| http_error(url, error))?
        .body_mut()
        .with_config()
        .limit(MAX_METADATA)
        .read_to_string()
        .map_err(|error| http_error(url, error))?;
    serde_json::from_str(&text).map_err(|error| source_error(url, error))
}

/// npm's manifest of `package` at `version` (or its `latest` tag).
pub(crate) fn npm_manifest(
    sources: &Sources,
    package: &str,
    version: &str,
) -> Result<Value, Error> {
    let url = format!("{}/{package}/{version}", sources.npm.trim_end_matches('/'));
    get_json(&url, "application/json")
}

/// The tag of `repository`'s newest release: `/releases/latest` redirects to
/// it (prereleases are not the latest).
pub(crate) fn github_latest_tag(sources: &Sources, repository: &str) -> Result<String, Error> {
    let base = sources.github.trim_end_matches('/');
    let url = format!("{base}/{repository}/releases/latest");
    let response = agent_with(&url, 0)
        .get(&url)
        .call()
        .map_err(|error| http_error(&url, error))?;
    response
        .headers()
        .get("location")
        .and_then(|value| value.to_str().ok())
        .and_then(|location| location.split_once("/releases/tag/"))
        .map(|(_, tag)| tag.split(['?', '#', '/']).next().unwrap_or(tag).to_string())
        .filter(|tag| !tag.is_empty())
        .ok_or_else(|| source_error(&url, format!("{repository} has no release")))
}

/// The file at `url`, at most `limit` bytes; `None` when there is none.
pub(crate) fn file_at(url: &str, limit: u64) -> Result<Option<Vec<u8>>, Error> {
    match agent(url).get(url).call() {
        Ok(mut response) => response
            .body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()
            .map(Some)
            .map_err(|error| http_error(url, error)),
        Err(ureq::Error::StatusCode(404)) => Ok(None),
        Err(error) => Err(http_error(url, error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_and_this_machine_are_told_apart() {
        assert_eq!(
            host_of("https://registry.npmjs.org/prettier/-/prettier-3.7.4.tgz"),
            "registry.npmjs.org"
        );
        assert_eq!(host_of("http://127.0.0.1:4100/npm/x"), "127.0.0.1");
        assert!(is_loopback("http://127.0.0.1:4100/npm"));
        assert!(is_loopback("http://localhost/x"));
        assert!(!is_loopback("http://registry.npmjs.org/x"));
        assert!(!is_loopback("https://127.0.0.1/x"), "plain HTTP only");
    }
}
