//! A stand-in for GitHub's API in tests: an HTTP server on `127.0.0.1` (a `std::net`
//! listener, one thread per connection) that answers what a test told it to and records every
//! request it gets, headers included. No test of Glint talks to the real GitHub.
//!
//! ```no_run
//! use glint_github::fake::{Reply, Server};
//! let server = Server::start();
//! server.route("/user", Reply::json(200, r#"{"login":"octocat"}"#));
//! // … a `Client::with_api(server.url(), token)` asks it …
//! assert_eq!(server.requests()[0].path, "/user");
//! ```
//!
//! [`answers`] holds GitHub's answers for one repository (`glinthq/glint`), in the shape the
//! API gives them, and [`Server::github`] serves them all.

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What the stand-in answers to one path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// The HTTP status.
    pub status: u16,
    /// Headers besides `Content-Length` and `Connection`.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Vec<u8>,
}

impl Reply {
    /// A JSON answer.
    pub fn json(status: u16, body: &str) -> Self {
        Reply {
            status,
            headers: vec![(
                "Content-Type".into(),
                "application/json; charset=utf-8".into(),
            )],
            body: body.as_bytes().to_vec(),
        }
    }

    /// A plain-text answer (a job's log).
    pub fn text(status: u16, body: &str) -> Self {
        Reply {
            status,
            headers: vec![("Content-Type".into(), "text/plain; charset=utf-8".into())],
            body: body.as_bytes().to_vec(),
        }
    }

    /// No answer at all: the stand-in closes the connection, as a network that drops it
    /// does (what Glint calls "Could not reach GitHub").
    pub fn hang_up() -> Self {
        Reply {
            status: 0,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    /// A redirect to `location`.
    pub fn redirect(location: &str) -> Self {
        Reply {
            status: 302,
            headers: vec![("Location".into(), location.into())],
            body: Vec::new(),
        }
    }

    /// The same answer with one more header. An `ETag` makes the stand-in answer 304 to a
    /// request whose `If-None-Match` names it, as GitHub does.
    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
}

/// One request the stand-in got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// `GET`, `POST`, …
    pub method: String,
    /// The path with its query: `/repos/o/r/actions/runs?branch=main&per_page=20`.
    pub path: String,
    /// The headers, names in lower case.
    pub headers: Vec<(String, String)>,
    /// The body, as sent (empty for a `GET`).
    pub body: Vec<u8>,
}

impl Request {
    /// The body read as JSON, `None` when it is empty or is not JSON.
    pub fn json(&self) -> Option<serde_json::Value> {
        serde_json::from_slice(&self.body).ok()
    }

    /// The value of the header `name` (any case), if the request had it.
    pub fn header(&self, name: &str) -> Option<&str> {
        let name = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Default)]
struct State {
    /// The answers to a route, in turn: the last one stays.
    routes: HashMap<String, VecDeque<Reply>>,
    requests: Vec<Request>,
}

/// The stand-in server. It stops when dropped.
pub struct Server {
    url: String,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
}

impl Server {
    /// Starts a stand-in with no routes: every path is a 404 until [`Server::route`].
    pub fn start() -> Self {
        let listener = match TcpListener::bind("127.0.0.1:0") {
            Ok(listener) => listener,
            Err(error) => panic!("the stand-in server could not listen: {error}"),
        };
        let url = match listener.local_addr() {
            Ok(address) => format!("http://{address}"),
            Err(error) => panic!("the stand-in server has no address: {error}"),
        };
        let state = Arc::new(Mutex::new(State::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (shared, stopping) = (state.clone(), stop.clone());
        std::thread::Builder::new()
            .name("glint-github-fake".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if stopping.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    let shared = shared.clone();
                    std::thread::Builder::new()
                        .name("glint-github-fake-conn".into())
                        .spawn(move || serve(stream, &shared))
                        .ok();
                }
            })
            .ok();
        Server { url, state, stop }
    }

    /// A stand-in that serves every answer of [`answers`] for `glinthq/glint`.
    pub fn github() -> Self {
        let server = Self::start();
        answers::install(&server);
        server
    }

    /// Where it listens: `http://127.0.0.1:<port>`, what `Client::with_api` takes.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Answers `path` with `reply` from now on. A path with a query (`/a?b=c`) matches that
    /// query only; a path without one matches any query. A path may start with a method
    /// (`POST /a`): it then answers that method only, before a route without one.
    pub fn route(&self, path: &str, reply: Reply) {
        self.lock()
            .routes
            .insert(path.to_string(), VecDeque::from([reply]));
    }

    /// Answers `path` with `replies` in turn, one per request; the last one stays. How a
    /// run changes while Glint follows it: queued, then in progress, then finished.
    pub fn route_in_turn(&self, path: &str, replies: Vec<Reply>) {
        if replies.is_empty() {
            return;
        }
        self.lock()
            .routes
            .insert(path.to_string(), VecDeque::from(replies));
    }

    /// The requests so far with `method` to `path` (its query included).
    pub fn requests_to(&self, method: &str, path: &str) -> Vec<Request> {
        self.lock()
            .requests
            .iter()
            .filter(|r| r.method == method && r.path == path)
            .cloned()
            .collect()
    }

    /// Every request so far, in order.
    pub fn requests(&self) -> Vec<Request> {
        self.lock().requests.clone()
    }

    /// Forgets the requests so far.
    pub fn clear_requests(&self) {
        self.lock().requests.clear();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wakes the accept loop so that it sees the flag.
        if let Some(address) = self.url.strip_prefix("http://") {
            TcpStream::connect(address).ok();
        }
    }
}

fn serve(stream: TcpStream, state: &Mutex<State>) {
    stream.set_read_timeout(Some(Duration::from_secs(10))).ok();
    let Ok(reader) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(reader);
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();
    let mut headers = Vec::new();
    let mut length = 0usize;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) == 0 {
            break;
        }
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim().to_string();
            if name == "content-length" {
                length = value.parse().unwrap_or(0);
            }
            headers.push((name, value));
        }
    }
    let mut body = Vec::new();
    if length > 0 {
        body = vec![0u8; length.min(1024 * 1024)];
        if reader.read_exact(&mut body).is_err() {
            body.clear();
        }
    }
    let request = Request {
        method: method.clone(),
        path: path.clone(),
        headers,
        body,
    };
    let reply = {
        let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
        state.requests.push(request.clone());
        let bare = path.split_once('?').map_or(path.as_str(), |(p, _)| p);
        let keys = [
            format!("{method} {path}"),
            format!("{method} {bare}"),
            path.clone(),
            bare.to_string(),
        ];
        keys.iter()
            .find(|key| state.routes.contains_key(key.as_str()))
            .cloned()
            .and_then(|key| {
                let replies = state.routes.get_mut(&key)?;
                if replies.len() > 1 {
                    replies.pop_front()
                } else {
                    replies.front().cloned()
                }
            })
    };
    let reply = match reply {
        Some(reply) => {
            let etag = reply
                .headers
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case("etag"))
                .map(|(_, v)| v.clone());
            match (etag, request.header("if-none-match")) {
                (Some(etag), Some(asked)) if etag == asked => Reply {
                    status: 304,
                    headers: vec![("ETag".into(), etag)],
                    body: Vec::new(),
                },
                _ => reply,
            }
        }
        None => Reply::json(
            404,
            r#"{"message":"Not Found","documentation_url":"https://docs.github.com/rest","status":"404"}"#,
        ),
    };
    if reply.status == 0 {
        // Reply::hang_up: the connection closes unanswered.
        stream.shutdown(std::net::Shutdown::Both).ok();
        return;
    }
    let mut out = stream;
    let mut head = format!("HTTP/1.1 {} {}\r\n", reply.status, reason(reply.status));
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

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        302 => "Found",
        304 => "Not Modified",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        _ => "Status",
    }
}

/// GitHub's answers for one repository, `glinthq/glint`, in the shape the API gives them
/// (fields Glint does not read included), and the paths Glint asks them at.
pub mod answers {
    use super::{Reply, Server};

    /// The repository the answers are about.
    pub const OWNER: &str = "glinthq";
    /// Its name.
    pub const REPO: &str = "glint";
    /// The branch the runs are on.
    pub const BRANCH: &str = "main";
    /// The commit of the newest runs on the branch.
    pub const HEAD_SHA: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";
    /// The run whose jobs [`JOBS`] lists.
    pub const RUN: u64 = 9001;
    /// The job whose log [`LOG`] is.
    pub const FAILED_JOB: u64 = 70002;
    /// The CI workflow's id.
    pub const CI: u64 = 101;

    /// `GET /user`.
    pub const USER: &str = include_str!("fake/user.json");
    /// `GET /repos/glinthq/glint/actions/runs?branch=main&per_page=20`.
    pub const BRANCH_RUNS: &str = include_str!("fake/branch_runs.json");
    /// `GET /repos/glinthq/glint/actions/workflows?per_page=100`.
    pub const WORKFLOWS: &str = include_str!("fake/workflows.json");
    /// `GET /repos/glinthq/glint/actions/workflows/101/runs?per_page=10`.
    pub const WORKFLOW_RUNS: &str = include_str!("fake/workflow_runs.json");
    /// `GET /repos/glinthq/glint/actions/runs/9001/jobs?per_page=100`.
    pub const JOBS: &str = include_str!("fake/jobs.json");
    /// The log of job 70002 (`test (macos-latest)`), after the redirect.
    pub const LOG: &str = include_str!("fake/log.txt");
    /// No runs: what a branch without any gets.
    pub const NO_RUNS: &str = r#"{"total_count":0,"workflow_runs":[]}"#;
    /// `GET /repos/glinthq/glint`: the default branch, and a person who may write.
    pub const REPOSITORY: &str = include_str!("fake/repository.json");
    /// `GET /repos/glinthq/glint/environments?per_page=100`.
    pub const ENVIRONMENTS: &str = include_str!("fake/environments.json");
    /// The Release workflow's id.
    pub const RELEASE: u64 = 102;
    /// The id of the run a dispatch of Release starts ([`DISPATCHED`]).
    pub const DISPATCHED_RUN: u64 = 9100;
    /// A dispatch's answer with the new run's details (`return_run_details`).
    pub const DISPATCHED: &str = r#"{"workflow_run_id":9100,"run_url":"https://api.github.com/repos/glinthq/glint/actions/runs/9100","html_url":"https://github.com/glinthq/glint/actions/runs/9100"}"#;
    /// GitHub's words to a fine-grained token that may only read Actions.
    pub const NOT_ACCESSIBLE: &str = r#"{"message":"Resource not accessible by personal access token","documentation_url":"https://docs.github.com/rest/actions/workflow-runs#re-run-a-workflow","status":"403"}"#;

    /// GitHub's 422 to a second pull request of a branch.
    pub const PULL_EXISTS: &str = r#"{"message":"Validation Failed","errors":[{"resource":"PullRequest","code":"custom","message":"A pull request already exists for glinthq:glint/fix-the-caret-blink."}],"documentation_url":"https://docs.github.com/rest/pulls/pulls#create-a-pull-request","status":"422"}"#;

    /// A pull request of `branch` into `main`, as GitHub gives it (fields Glint does not
    /// read included). `state` is `open`, `draft`, `merged` or `closed`: the API's
    /// `state`, `draft` and `merged_at` follow from it. Its head commit is [`HEAD_SHA`].
    pub fn pull(number: u64, branch: &str, title: &str, state: &str) -> String {
        pull_at(number, branch, title, state, HEAD_SHA)
    }

    /// [`pull`] with its head at commit `sha`: after a push to the branch.
    pub fn pull_at(number: u64, branch: &str, title: &str, state: &str, sha: &str) -> String {
        let (api_state, draft, merged_at) = match state {
            "draft" => ("open", true, None),
            "merged" => ("closed", false, Some("2026-11-30T12:00:00Z")),
            "closed" => ("closed", false, None),
            _ => ("open", false, None),
        };
        serde_json::json!({
            "url": format!("https://api.github.com/repos/{OWNER}/{REPO}/pulls/{number}"),
            "id": 2_000_000_000u64 + number,
            "html_url": format!("https://github.com/{OWNER}/{REPO}/pull/{number}"),
            "number": number,
            "state": api_state,
            "locked": false,
            "title": title,
            "user": {"login": "octocat", "id": 1},
            "body": "",
            "created_at": "2026-11-30T10:00:00Z",
            "updated_at": "2026-11-30T11:00:00Z",
            "closed_at": if api_state == "closed" { Some("2026-11-30T12:00:00Z") } else { None },
            "merged_at": merged_at,
            "draft": draft,
            "head": {"label": format!("{OWNER}:{branch}"), "ref": branch, "sha": sha},
            "base": {"label": format!("{OWNER}:main"), "ref": "main", "sha": HEAD_SHA},
        })
        .to_string()
    }

    /// One pull request's own read (`GET …/pulls/{number}`): [`pull`] with GitHub's word on
    /// merging it, `mergeable` (`None` while GitHub works it out) and `mergeable_state`
    /// (`clean`, `unstable`, `blocked`, `behind`, `dirty`, `draft`, …).
    pub fn pull_read(
        number: u64,
        branch: &str,
        title: &str,
        state: &str,
        mergeable: Option<bool>,
        mergeable_state: &str,
    ) -> String {
        pull_read_at(
            number,
            branch,
            title,
            state,
            HEAD_SHA,
            mergeable,
            mergeable_state,
        )
    }

    /// [`pull_read`] with its head at commit `sha`.
    pub fn pull_read_at(
        number: u64,
        branch: &str,
        title: &str,
        state: &str,
        sha: &str,
        mergeable: Option<bool>,
        mergeable_state: &str,
    ) -> String {
        let Ok(mut value) =
            serde_json::from_str::<serde_json::Value>(&pull_at(number, branch, title, state, sha))
        else {
            return String::new();
        };
        value["mergeable"] = mergeable.into();
        value["mergeable_state"] = mergeable_state.into();
        value["merged"] = (state == "merged").into();
        value["rebaseable"] = true.into();
        value["commits"] = 1.into();
        value.to_string()
    }

    /// The path of one pull request.
    pub fn pull_path(number: u64) -> String {
        format!("/repos/{OWNER}/{REPO}/pulls/{number}")
    }

    /// The path a pull request is merged at (`PUT`).
    pub fn merge_path(number: u64) -> String {
        format!("/repos/{OWNER}/{REPO}/pulls/{number}/merge")
    }

    /// The merge commit [`MERGED`] names.
    pub const MERGE_SHA: &str = "9c1d2e4f5a6b7c8d9e0f1a2b3c4d5e6f7a8b9c0d";
    /// GitHub's answer to a merge.
    pub const MERGED: &str = r#"{"sha":"9c1d2e4f5a6b7c8d9e0f1a2b3c4d5e6f7a8b9c0d","merged":true,"message":"Pull Request successfully merged"}"#;
    /// GitHub's 405 to a merge it will not do (checks the repository requires, conflicts).
    pub const NOT_MERGEABLE: &str = r#"{"message":"Pull Request is not mergeable","documentation_url":"https://docs.github.com/rest/pulls/pulls#merge-a-pull-request","status":"405"}"#;
    /// GitHub's 409 to a merge whose `sha` is not the head any more.
    pub const HEAD_CHANGED: &str = r#"{"message":"Head branch was modified. Review and try the merge again.","documentation_url":"https://docs.github.com/rest/pulls/pulls#merge-a-pull-request","status":"409"}"#;

    /// `GET /repos/glinthq/glint/commits/<HEAD_SHA>/check-runs?per_page=100`: the four jobs
    /// of run [`RUN`] as Actions check runs (`test (macos-latest)` failed, `test
    /// (windows-latest)` was cancelled) and `Lint`, another app's check, failed.
    pub const CHECK_RUNS: &str = include_str!("fake/check_runs.json");
    /// `GET /repos/glinthq/glint/commits/<HEAD_SHA>/status?per_page=100`: `ci/docs` passed,
    /// `deploy/preview` failed.
    pub const STATUSES: &str = include_str!("fake/status.json");
    /// A commit without check runs.
    pub const NO_CHECK_RUNS: &str = r#"{"total_count":0,"check_runs":[]}"#;

    /// A commit without statuses, as GitHub gives it (its combined state is `pending`).
    pub fn no_statuses(sha: &str) -> String {
        serde_json::json!({"state": "pending", "statuses": [], "sha": sha, "total_count": 0})
            .to_string()
    }

    /// The path of a commit's check runs.
    pub fn check_runs_path(sha: &str) -> String {
        format!("/repos/{OWNER}/{REPO}/commits/{sha}/check-runs?per_page=100")
    }

    /// The path of a commit's statuses.
    pub fn status_path(sha: &str) -> String {
        format!("/repos/{OWNER}/{REPO}/commits/{sha}/status?per_page=100")
    }

    /// The path of one Actions job.
    pub fn job_path(job: u64) -> String {
        format!("/repos/{OWNER}/{REPO}/actions/jobs/{job}")
    }

    /// The path a pull request is opened at (`POST`).
    pub fn create_pull_path() -> String {
        format!("/repos/{OWNER}/{REPO}/pulls")
    }

    /// The path a branch's pull requests are asked at.
    pub fn branch_pulls_path(branch: &str) -> String {
        crate::pulls::branch_pulls_path(
            &crate::Repo {
                owner: OWNER.into(),
                name: REPO.into(),
            },
            branch,
        )
    }

    /// The path of a branch's runs.
    pub fn branch_runs_path(branch: &str) -> String {
        format!("/repos/{OWNER}/{REPO}/actions/runs?branch={branch}&per_page=20")
    }

    /// The path of a commit's runs.
    pub fn commit_runs_path(sha: &str) -> String {
        format!("/repos/{OWNER}/{REPO}/actions/runs?head_sha={sha}&per_page=20")
    }

    /// The path of the workflows.
    pub fn workflows_path() -> String {
        format!("/repos/{OWNER}/{REPO}/actions/workflows?per_page=100")
    }

    /// The path of a workflow's runs.
    pub fn workflow_runs_path(workflow: u64) -> String {
        format!("/repos/{OWNER}/{REPO}/actions/workflows/{workflow}/runs?per_page=10")
    }

    /// The path of a run's jobs.
    pub fn jobs_path(run: u64) -> String {
        format!("/repos/{OWNER}/{REPO}/actions/runs/{run}/jobs?per_page=100")
    }

    /// The path of a job's log.
    pub fn log_path(job: u64) -> String {
        format!("/repos/{OWNER}/{REPO}/actions/jobs/{job}/logs")
    }

    /// The path of the repository.
    pub fn repository_path() -> String {
        format!("/repos/{OWNER}/{REPO}")
    }

    /// The path of one run.
    pub fn run_path(run: u64) -> String {
        format!("/repos/{OWNER}/{REPO}/actions/runs/{run}")
    }

    /// The path of an action on a run: `rerun`, `rerun-failed-jobs`, `cancel`.
    pub fn run_action_path(run: u64, action: &str) -> String {
        format!("/repos/{OWNER}/{REPO}/actions/runs/{run}/{action}")
    }

    /// The path of the environments.
    pub fn environments_path() -> String {
        format!("/repos/{OWNER}/{REPO}/environments?per_page=100")
    }

    /// The path that starts a workflow (`101`, or its file's name).
    pub fn dispatch_path(workflow: &str) -> String {
        format!("/repos/{OWNER}/{REPO}/actions/workflows/{workflow}/dispatches")
    }

    /// `runs` (a list answer) with its moments moved so that its newest run was created
    /// `minutes` ago, now: how a test keeps GitHub's 30 days of re-running from passing
    /// under it. The runs keep their order and their distances in time.
    pub fn recent(runs: &str, minutes: i64) -> String {
        let Ok(mut value) = serde_json::from_str::<serde_json::Value>(runs) else {
            return runs.to_string();
        };
        let newest = value["workflow_runs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|run| run["created_at"].as_str())
            .filter_map(crate::Timestamp::parse)
            .max();
        let Some(newest) = newest else {
            return runs.to_string();
        };
        let shift = crate::Timestamp::now().0 - minutes * 60 - newest.0;
        if let Some(list) = value["workflow_runs"].as_array_mut() {
            for run in list {
                shift_moments(run, shift);
            }
        }
        value.to_string()
    }

    /// One run of `runs` (a list answer) by its id, as `GET …/runs/{id}` gives it.
    pub fn run_of(runs: &str, id: u64) -> Option<String> {
        let value = serde_json::from_str::<serde_json::Value>(runs).ok()?;
        value["workflow_runs"]
            .as_array()?
            .iter()
            .find(|run| run["id"].as_u64() == Some(id))
            .map(|run| run.to_string())
    }

    fn shift_moments(run: &mut serde_json::Value, shift: i64) {
        let Some(fields) = run.as_object_mut() else {
            return;
        };
        for (key, field) in fields.iter_mut() {
            if !key.ends_with("_at") {
                continue;
            }
            if let Some(moment) = field.as_str().and_then(crate::Timestamp::parse) {
                *field = crate::Timestamp(moment.0 + shift).rfc3339().into();
            }
        }
    }

    /// Where the log's redirect sends the client (on the same stand-in, without a token).
    pub fn stored_log_path(job: u64) -> String {
        format!("/stored-logs/{job}.txt?sig=signed")
    }

    /// Serves every answer above on `server`. The head commit has no checks until a test
    /// routes [`CHECK_RUNS`] and [`STATUSES`].
    pub fn install(server: &Server) {
        server.route("/user", Reply::json(200, USER));
        server.route(&check_runs_path(HEAD_SHA), Reply::json(200, NO_CHECK_RUNS));
        server.route(
            &status_path(HEAD_SHA),
            Reply::json(200, &no_statuses(HEAD_SHA)),
        );
        if let Ok(jobs) = serde_json::from_str::<serde_json::Value>(JOBS) {
            for job in jobs["jobs"].as_array().into_iter().flatten() {
                if let Some(id) = job["id"].as_u64() {
                    server.route(&job_path(id), Reply::json(200, &job.to_string()));
                }
            }
        }
        server.route(
            &branch_runs_path(BRANCH),
            Reply::json(200, BRANCH_RUNS).header("ETag", "W/\"branch-runs-1\""),
        );
        server.route(
            &workflows_path(),
            Reply::json(200, WORKFLOWS).header("ETag", "W/\"workflows-1\""),
        );
        server.route(
            &workflow_runs_path(CI),
            Reply::json(200, WORKFLOW_RUNS).header("ETag", "W/\"ci-runs-1\""),
        );
        server.route(&jobs_path(RUN), Reply::json(200, JOBS));
        server.route(
            &repository_path(),
            Reply::json(200, REPOSITORY).header("ETag", "W/\"repository-1\""),
        );
        server.route(&environments_path(), Reply::json(200, ENVIRONMENTS));
        for list in [BRANCH_RUNS, WORKFLOW_RUNS] {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(list) else {
                continue;
            };
            for run in value["workflow_runs"].as_array().into_iter().flatten() {
                let Some(id) = run["id"].as_u64() else {
                    continue;
                };
                server.route(&run_path(id), Reply::json(200, &run.to_string()));
                for (action, status) in
                    [("rerun", 201), ("rerun-failed-jobs", 201), ("cancel", 202)]
                {
                    server.route(
                        &format!("POST {}", run_action_path(id, action)),
                        Reply::json(status, "{}"),
                    );
                }
            }
        }
        for workflow in [CI.to_string(), RELEASE.to_string(), "103".to_string()] {
            server.route(
                &format!("POST {}", dispatch_path(&workflow)),
                Reply::json(200, DISPATCHED),
            );
        }
        let stored = format!("{}{}", server.url(), stored_log_path(FAILED_JOB));
        server.route(&log_path(FAILED_JOB), Reply::redirect(&stored));
        server.route(&stored_log_path(FAILED_JOB), Reply::text(200, LOG));
    }
}
