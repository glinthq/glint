//! A small client of GitHub's REST API (`https://api.github.com`) over `ureq`.
//!
//! Every request carries `Authorization: Bearer <token>` and `X-GitHub-Api-Version`, and goes
//! to the API's host only. The one answer that sends Glint elsewhere, a job's log (a 302 to a
//! storage host), is followed by hand without the `Authorization` header. The token is never
//! put in a URL or a log line.
//!
//! Each list answer's `ETag` is kept with the answer; asking again sends `If-None-Match`, and
//! GitHub's 304 ("not modified", which costs nothing against the hourly limit) gives back the
//! kept answer.
//!
//! The calls block: the app runs them on a background thread.

use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;
use std::time::Duration;

use serde::de::DeserializeOwned;

use crate::error::Error;
use crate::model::{
    DispatchAnswer, Dispatched, Environment, Environments, Job, Jobs, Repository, Run, Runs, User,
    Workflow, Workflows,
};
use crate::remote::Repo;
use crate::time::Timestamp;

/// Where GitHub's REST API is.
pub const API: &str = "https://api.github.com";

/// The API version every request names.
pub const API_VERSION: &str = "2022-11-28";

/// How many of a branch's runs the Actions tool lists.
pub const BRANCH_RUNS: u32 = 20;

/// How many of a workflow's runs the Actions tool lists.
pub const WORKFLOW_RUNS: u32 = 10;

/// Items per page of a list.
const PAGE: u32 = 100;

/// The most pages of one list that are read (1000 jobs or workflows).
const MAX_PAGES: u32 = 10;

/// The most a JSON answer may be.
const MAX_JSON: u64 = 16 * 1024 * 1024;

/// The most of a job's log that is read.
const MAX_LOG: u64 = 64 * 1024 * 1024;

/// How GitHub's refusal starts when a token lacks the permission a request needs
/// ("Resource not accessible by personal access token"), in its documentation's words.
const NOT_ACCESSIBLE: &str = "Resource not accessible";

/// How an answer that is not a success is read, by what was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusals {
    /// A read: a 404 is a repository the sign-in cannot see.
    Read,
    /// A write about a run or a workflow (re-run, cancel, dispatch): a 404 is a thing
    /// GitHub does not have, a 409 a run that has finished.
    Write,
    /// A write about a pull request: a 404 is a repository the sign-in cannot see, and
    /// the refusal's words are GitHub's `message` with its first `errors[].message`.
    Pulls,
}

/// A workflow, as a request to start it names it: GitHub's id when the workflows were
/// listed, else its file's name (`ci.yml`), which the API takes as well.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkflowId {
    /// GitHub's id.
    Id(u64),
    /// The file's name in `.github/workflows/`.
    File(String),
}

impl WorkflowId {
    fn segment(&self) -> String {
        match self {
            WorkflowId::Id(id) => id.to_string(),
            WorkflowId::File(name) => encode(name),
        }
    }
}

/// The scopes a classic or OAuth token was granted, as GitHub's `X-OAuth-Scopes` header
/// lists them; `None` when the answer had no such header (a fine-grained token).
pub type Scopes = Option<Vec<String>>;

/// A token GitHub accepts. Its `Debug` hides it, and it has no `Display`, so it cannot end up
/// in a message or a log line by accident.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    /// A token from text as the user pasted it or `gh` printed it: trimmed, and refused when
    /// empty or when it holds spaces or control characters (which no GitHub token does).
    pub fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        let ok = !text.is_empty() && !text.chars().any(|c| c.is_whitespace() || c.is_control());
        ok.then(|| Token(text.to_string()))
    }

    /// The token itself, for the `Authorization` header and the keychain only.
    pub fn secret(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(…)")
    }
}

/// An answer kept for `If-None-Match`.
struct Kept {
    etag: String,
    body: Vec<u8>,
}

/// A signed-in client of GitHub's REST API.
pub struct Client {
    api: String,
    token: Token,
    agent: ureq::Agent,
    /// Whether a redirect may go to `http://` (only for a stand-in server on this machine).
    plain_http: bool,
    kept: Mutex<HashMap<String, Kept>>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("api", &self.api)
            .finish_non_exhaustive()
    }
}

impl Client {
    /// A client of `https://api.github.com` with `token`.
    pub fn new(token: Token) -> Self {
        Self::with_api(API, token)
    }

    /// A client of another API address: a stand-in server in tests (`http://127.0.0.1:…`).
    pub fn with_api(api: &str, token: Token) -> Self {
        use ureq::tls::{RootCerts, TlsConfig};
        let api = api.trim_end_matches('/').to_string();
        let plain_http = api.starts_with("http://");
        let mut config = ureq::Agent::config_builder()
            // What the OS trusts, so a company's own root certificate works.
            .tls_config(
                TlsConfig::builder()
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .https_only(!plain_http)
            .user_agent(format!("Glint/{}", env!("CARGO_PKG_VERSION")))
            .timeout_resolve(Some(Duration::from_secs(15)))
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .timeout_per_read(Some(Duration::from_secs(30)))
            // A status is an answer to read, and a redirect is followed by hand, so that the
            // token never leaves the API's host.
            .http_status_as_error(false)
            .max_redirects(0);
        if plain_http {
            // A stand-in on this machine is never reached through a proxy.
            config = config.proxy(None);
        }
        Self {
            api,
            token,
            agent: config.build().new_agent(),
            plain_http,
            kept: Mutex::new(HashMap::new()),
        }
    }

    /// The signed-in account: how a token is checked.
    pub fn user(&self) -> Result<User, Error> {
        self.json("/user")
    }

    /// The signed-in account and the scopes its token was granted (`X-OAuth-Scopes`; `None`
    /// when GitHub sent no such header, as for a fine-grained token). Asked without an
    /// `ETag`, so the header is always GitHub's latest.
    pub fn user_and_scopes(&self) -> Result<(User, Scopes), Error> {
        let url = format!("{}/user", self.api);
        let mut response = self
            .authorized(self.agent.get(&url))
            .call()
            .map_err(network)?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(refusal(&mut response));
        }
        let scopes = header(&response, "x-oauth-scopes").map(|list| {
            list.split(',')
                .map(str::trim)
                .filter(|scope| !scope.is_empty())
                .map(str::to_string)
                .collect()
        });
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_JSON)
            .read_to_vec()
            .map_err(network)?;
        let user = serde_json::from_slice(&body).map_err(unreadable)?;
        Ok((user, scopes))
    }

    /// The repository: its default branch and the signed-in person's role in it.
    pub fn repository(&self, repo: &Repo) -> Result<Repository, Error> {
        self.json(&format!("/repos/{}/{}", repo.owner, repo.name))
    }

    /// One run, as it is now (through the kept answers: an unchanged run is free).
    pub fn run(&self, repo: &Repo, run: u64) -> Result<Run, Error> {
        self.json(&format!(
            "/repos/{}/{}/actions/runs/{run}",
            repo.owner, repo.name
        ))
    }

    /// The repository's deployment environments (the first 100).
    pub fn environments(&self, repo: &Repo) -> Result<Vec<Environment>, Error> {
        let path = format!(
            "/repos/{}/{}/environments?per_page={PAGE}",
            repo.owner, repo.name
        );
        Ok(self.json::<Environments>(&path)?.environments)
    }

    /// Re-runs a finished run, every job of it (`POST …/runs/{id}/rerun`).
    pub fn rerun(&self, repo: &Repo, run: u64) -> Result<(), Error> {
        self.post(&run_path(repo, run, "rerun"), None).map(drop)
    }

    /// Re-runs a run's failed jobs and the jobs that need them
    /// (`POST …/runs/{id}/rerun-failed-jobs`).
    pub fn rerun_failed_jobs(&self, repo: &Repo, run: u64) -> Result<(), Error> {
        self.post(&run_path(repo, run, "rerun-failed-jobs"), None)
            .map(drop)
    }

    /// Cancels a run that has not finished (`POST …/runs/{id}/cancel`). A run that has
    /// finished is [`Error::Finished`].
    pub fn cancel(&self, repo: &Repo, run: u64) -> Result<(), Error> {
        self.post(&run_path(repo, run, "cancel"), None).map(drop)
    }

    /// Starts `workflow` on `git_ref` with `inputs`, every value a string as the API takes
    /// them (`POST …/workflows/{id}/dispatches`). GitHub is asked for the new run's id
    /// (`return_run_details`); an older answer, a 204, has none. Should GitHub refuse the
    /// field itself, the request goes again without it.
    pub fn dispatch(
        &self,
        repo: &Repo,
        workflow: &WorkflowId,
        git_ref: &str,
        inputs: &[(String, String)],
    ) -> Result<Dispatched, Error> {
        let path = format!(
            "/repos/{}/{}/actions/workflows/{}/dispatches",
            repo.owner,
            repo.name,
            workflow.segment()
        );
        let mut body = serde_json::Map::new();
        body.insert("ref".into(), git_ref.into());
        if !inputs.is_empty() {
            let inputs: serde_json::Map<String, serde_json::Value> = inputs
                .iter()
                .map(|(id, value)| (id.clone(), value.as_str().into()))
                .collect();
            body.insert("inputs".into(), inputs.into());
        }
        let plain = serde_json::Value::Object(body.clone());
        body.insert("return_run_details".into(), true.into());
        let answer = match self.post(&path, Some(&serde_json::Value::Object(body))) {
            Err(Error::Refused {
                status: 422,
                message,
            }) if message.contains("return_run_details") => self.post(&path, Some(&plain))?,
            other => other?,
        };
        let (status, bytes) = answer;
        if status == 204 || bytes.is_empty() {
            return Ok(Dispatched::default());
        }
        let answer: DispatchAnswer = serde_json::from_slice(&bytes).unwrap_or_default();
        Ok(Dispatched {
            run: answer.workflow_run_id,
            html_url: answer.html_url.filter(|url| !url.is_empty()),
        })
    }

    /// A `POST` of `path` on the API, with `body` as JSON or none, never through the kept
    /// answers. Any success is the status and the body; a refusal is read as a write's.
    fn post(&self, path: &str, body: Option<&serde_json::Value>) -> Result<(u16, Vec<u8>), Error> {
        self.post_with(path, body, Refusals::Write)
    }

    /// A `POST` as [`Client::post`], with a refusal read as `refusals` says.
    pub(crate) fn post_with(
        &self,
        path: &str,
        body: Option<&serde_json::Value>,
        refusals: Refusals,
    ) -> Result<(u16, Vec<u8>), Error> {
        let url = format!("{}{path}", self.api);
        self.send(self.agent.post(&url), body, refusals)
    }

    /// A `PUT` of `path` on the API (merging a pull request), as [`Client::post_with`] sends
    /// a `POST`.
    pub(crate) fn put_with(
        &self,
        path: &str,
        body: Option<&serde_json::Value>,
        refusals: Refusals,
    ) -> Result<(u16, Vec<u8>), Error> {
        let url = format!("{}{path}", self.api);
        self.send(self.agent.put(&url), body, refusals)
    }

    /// Sends a write, signed in and never conditional: any success is the status and the
    /// body, a refusal is read as `refusals` says.
    fn send(
        &self,
        request: ureq::RequestBuilder<ureq::typestate::WithBody>,
        body: Option<&serde_json::Value>,
        refusals: Refusals,
    ) -> Result<(u16, Vec<u8>), Error> {
        let request = self.authorized(request);
        let sent = match body {
            Some(body) => {
                let bytes = serde_json::to_vec(body).map_err(unreadable)?;
                request.content_type("application/json").send(&bytes[..])
            }
            None => request.send_empty(),
        };
        let mut response = sent.map_err(network)?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(refusal_of(&mut response, refusals));
        }
        let bytes = response
            .body_mut()
            .with_config()
            .limit(MAX_JSON)
            .read_to_vec()
            .unwrap_or_default();
        Ok((status, bytes))
    }

    /// The latest `count` runs on `branch`, newest first.
    pub fn branch_runs(&self, repo: &Repo, branch: &str, count: u32) -> Result<Vec<Run>, Error> {
        let path = format!(
            "/repos/{}/{}/actions/runs?branch={}&per_page={count}",
            repo.owner,
            repo.name,
            encode(branch)
        );
        Ok(self.json::<Runs>(&path)?.workflow_runs)
    }

    /// The latest `count` runs of the commit `sha` (a detached HEAD's), newest first.
    pub fn commit_runs(&self, repo: &Repo, sha: &str, count: u32) -> Result<Vec<Run>, Error> {
        let path = format!(
            "/repos/{}/{}/actions/runs?head_sha={}&per_page={count}",
            repo.owner,
            repo.name,
            encode(sha)
        );
        Ok(self.json::<Runs>(&path)?.workflow_runs)
    }

    /// The repository's workflows (every page).
    pub fn workflows(&self, repo: &Repo) -> Result<Vec<Workflow>, Error> {
        let path = format!(
            "/repos/{}/{}/actions/workflows?per_page={PAGE}",
            repo.owner, repo.name
        );
        self.pages(&path, |answer: Workflows| answer.workflows)
    }

    /// The latest `count` runs of a workflow, newest first.
    pub fn workflow_runs(&self, repo: &Repo, workflow: u64, count: u32) -> Result<Vec<Run>, Error> {
        let path = format!(
            "/repos/{}/{}/actions/workflows/{workflow}/runs?per_page={count}",
            repo.owner, repo.name
        );
        Ok(self.json::<Runs>(&path)?.workflow_runs)
    }

    /// A run's jobs (of its latest attempt, every page), each with its steps.
    pub fn jobs(&self, repo: &Repo, run: u64) -> Result<Vec<Job>, Error> {
        let path = format!(
            "/repos/{}/{}/actions/runs/{run}/jobs?per_page={PAGE}",
            repo.owner, repo.name
        );
        self.pages(&path, |answer: Jobs| answer.jobs)
    }

    /// Every page of a list: `path` is the first, `&page=2` the next, while a page is
    /// full (a matrix of more than 100 jobs), up to [`MAX_PAGES`].
    pub(crate) fn pages<A: DeserializeOwned, T>(
        &self,
        path: &str,
        items: impl Fn(A) -> Vec<T>,
    ) -> Result<Vec<T>, Error> {
        let mut all = Vec::new();
        for page in 1..=MAX_PAGES {
            let answer = if page == 1 {
                self.json::<A>(path)?
            } else {
                self.json::<A>(&format!("{path}&page={page}"))?
            };
            let got = items(answer);
            let full = got.len() >= PAGE as usize;
            all.extend(got);
            if !full {
                break;
            }
        }
        Ok(all)
    }

    /// A finished job's log, as GitHub writes it (see [`crate::log::cut`]).
    pub fn job_log(&self, repo: &Repo, job: u64) -> Result<String, Error> {
        let path = format!(
            "/repos/{}/{}/actions/jobs/{job}/logs",
            repo.owner, repo.name
        );
        let url = format!("{}{path}", self.api);
        let mut response = self
            .authorized(self.agent.get(&url))
            .call()
            .map_err(network)?;
        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let location = header(&response, "location").ok_or_else(|| {
                Error::Network("GitHub sent the log elsewhere without saying where".into())
            })?;
            let allowed = location.starts_with("https://")
                || (self.plain_http && location.starts_with("http://"));
            if !allowed {
                return Err(Error::Network(
                    "GitHub sent the log to an address that is not https".into(),
                ));
            }
            // The storage host gets a signed address and no token.
            let mut stored = self.agent.get(&location).call().map_err(network)?;
            let status = stored.status().as_u16();
            if !(200..300).contains(&status) {
                return Err(Error::Refused {
                    status,
                    message: format!("GitHub could not give the log ({status})"),
                });
            }
            return read_text(&mut stored);
        }
        if (200..300).contains(&status) {
            return read_text(&mut response);
        }
        // A log past GitHub's retention (or of a job that never wrote one) is gone; the
        // sign-in that just listed the job sees the repository well enough.
        if matches!(status, 404 | 410) {
            return Err(Error::NoLog);
        }
        Err(refusal(&mut response))
    }

    fn authorized<B>(&self, request: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        request
            .header("Accept", "application/vnd.github+json")
            .header("Authorization", format!("Bearer {}", self.token.secret()))
            .header("X-GitHub-Api-Version", API_VERSION)
    }

    /// A GET of `path` on the API, read as JSON, through the kept answers.
    pub(crate) fn json<T: DeserializeOwned>(&self, path: &str) -> Result<T, Error> {
        let body = self.get(path)?;
        serde_json::from_slice(&body)
            .map_err(|error| Error::Network(format!("GitHub's answer could not be read: {error}")))
    }

    fn get(&self, path: &str) -> Result<Vec<u8>, Error> {
        let url = format!("{}{path}", self.api);
        let etag = self
            .kept
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(path)
            .map(|kept| kept.etag.clone());
        let mut request = self.authorized(self.agent.get(&url));
        if let Some(etag) = &etag {
            request = request.header("If-None-Match", etag.as_str());
        }
        let mut response = request.call().map_err(network)?;
        let status = response.status().as_u16();
        if status == 304 {
            let kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(kept) = kept.get(path) {
                return Ok(kept.body.clone());
            }
            return Err(Error::Network(
                "GitHub said nothing changed, but no earlier answer is kept".into(),
            ));
        }
        if !(200..300).contains(&status) {
            return Err(refusal(&mut response));
        }
        let new_etag = header(&response, "etag");
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_JSON)
            .read_to_vec()
            .map_err(network)?;
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        match new_etag {
            Some(etag) => {
                kept.insert(
                    path.to_string(),
                    Kept {
                        etag,
                        body: body.clone(),
                    },
                );
            }
            None => {
                kept.remove(path);
            }
        }
        Ok(body)
    }
}

fn header(response: &ureq::http::Response<ureq::Body>, name: &str) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

fn read_text(response: &mut ureq::http::Response<ureq::Body>) -> Result<String, Error> {
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_LOG)
        .read_to_vec()
        .map_err(read_error)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The error an answer to a read that is not a success stands for.
fn refusal(response: &mut ureq::http::Response<ureq::Body>) -> Error {
    refusal_of(response, Refusals::Read)
}

/// The error an answer that is not a success stands for. To a write about a run
/// ([`Refusals::Write`]) a 404 is a thing GitHub does not have rather than a repository the
/// sign-in cannot see (it listed the runs), and a 409 is a run that has finished. To any
/// write, GitHub's words for a missing permission are a sign-in that can only read.
fn refusal_of(response: &mut ureq::http::Response<ureq::Body>, refusals: Refusals) -> Error {
    let status = response.status().as_u16();
    if let Some(until) = limited_until(response, status) {
        return Error::Limited { until };
    }
    let runs = refusals == Refusals::Write;
    match status {
        401 => return Error::SignedOut,
        404 if runs => return Error::NotFound,
        404 => return Error::NoAccess,
        409 if runs => return Error::Finished,
        301 | 308 => return Error::Moved,
        _ => {}
    }
    let message = message_of(response, status, refusals == Refusals::Pulls);
    if refusals != Refusals::Read && status == 403 && message.starts_with(NOT_ACCESSIBLE) {
        return Error::CannotWrite;
    }
    Error::Refused { status, message }
}

/// When GitHub's limit lets requests through again, if the answer says it is reached: the
/// hourly limit (`x-ratelimit-remaining: 0` and its reset), or the secondary limit
/// (`retry-after`, in seconds).
fn limited_until(response: &ureq::http::Response<ureq::Body>, status: u16) -> Option<Timestamp> {
    if !matches!(status, 403 | 429) {
        return None;
    }
    let remaining = header(response, "x-ratelimit-remaining");
    let reset = header(response, "x-ratelimit-reset").and_then(|r| r.trim().parse::<i64>().ok());
    if remaining.as_deref().map(str::trim) == Some("0")
        && let Some(reset) = reset
    {
        return Some(Timestamp(reset));
    }
    let wait = header(response, "retry-after").and_then(|r| r.trim().parse::<i64>().ok())?;
    Some(Timestamp(Timestamp::now().0 + wait.max(0)))
}

/// GitHub's `message`, or the status's reason when it gave none. With `errors`, the first
/// of its `errors[].message` follows: "Validation Failed: No commits between main and …".
fn message_of(
    response: &mut ureq::http::Response<ureq::Body>,
    status: u16,
    errors: bool,
) -> String {
    let body = response
        .body_mut()
        .with_config()
        .limit(64 * 1024)
        .read_to_vec()
        .unwrap_or_default();
    let value = serde_json::from_slice::<serde_json::Value>(&body).ok();
    let detail = value
        .as_ref()
        .filter(|_| errors)
        .and_then(|v| v.get("errors"))
        .and_then(|errors| errors.as_array())
        .and_then(|errors| {
            errors
                .iter()
                .find_map(|error| error.get("message").and_then(|m| m.as_str()))
        })
        .map(str::trim)
        .filter(|detail| !detail.is_empty())
        .map(str::to_string);
    value
        .as_ref()
        .and_then(|v| {
            v.get("message")
                .and_then(|m| m.as_str())
                .map(str::to_string)
        })
        .filter(|m| !m.trim().is_empty())
        .map(|message| match &detail {
            Some(detail) => format!("{message}: {detail}"),
            None => message,
        })
        .or(detail)
        .unwrap_or_else(|| {
            let reason = response.status().canonical_reason().unwrap_or("an error");
            format!("GitHub answered {status} ({reason})")
        })
}

fn network(error: ureq::Error) -> Error {
    Error::Network(error.to_string())
}

fn unreadable(error: serde_json::Error) -> Error {
    Error::Network(format!("GitHub's answer could not be read: {error}"))
}

/// The path of an action on a run: `/repos/{owner}/{repo}/actions/runs/{id}/{action}`.
fn run_path(repo: &Repo, run: u64, action: &str) -> String {
    format!(
        "/repos/{}/{}/actions/runs/{run}/{action}",
        repo.owner, repo.name
    )
}

/// An error while reading an answer's body: past the limit is not a network problem.
fn read_error(error: ureq::Error) -> Error {
    match error {
        ureq::Error::BodyExceedsLimit(_) => Error::TooLarge,
        other => network(other),
    }
}

/// Percent-encodes a query value (a branch name may hold `/`, `#`, `&`, `+` and more).
pub(crate) fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_hides_itself() {
        let token = Token::new("  ghp_abc123\n").expect("a token");
        assert_eq!(token.secret(), "ghp_abc123");
        assert_eq!(format!("{token:?}"), "Token(…)");
        assert_eq!(Token::new(""), None);
        assert_eq!(Token::new("ghp abc"), None);
        let client = Client::new(token);
        assert!(!format!("{client:?}").contains("ghp_abc123"));
    }

    #[test]
    fn a_log_past_the_limit_says_so() {
        assert_eq!(
            read_error(ureq::Error::BodyExceedsLimit(MAX_LOG)),
            Error::TooLarge
        );
        assert_eq!(
            Error::TooLarge.to_string(),
            "The log is larger than Glint reads (64 MB): open it on GitHub"
        );
        assert!(matches!(
            read_error(ureq::Error::ConnectionFailed),
            Error::Network(_)
        ));
    }

    #[test]
    fn branch_names_are_encoded() {
        assert_eq!(encode("main"), "main");
        assert_eq!(encode("feature/a b#c&d+e"), "feature%2Fa%20b%23c%26d%2Be");
        assert_eq!(encode("ветка"), "%D0%B2%D0%B5%D1%82%D0%BA%D0%B0");
    }
}
