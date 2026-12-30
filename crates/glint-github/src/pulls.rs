//! Pull requests: open one, find a branch's newest one and its state, and where a repository keeps
//! its pull-request template. Also the head commit (whose checks the chat shows), one pull
//! request's own read (whether GitHub can merge it) and merging.
//!
//! A branch's pull request is found the same way whoever opened it (Glint, `gh`, github.com):
//! the newest one whose head is `<owner>:<branch>`, in any state. Glint keeps nothing of it.
//! The read goes through the client's kept answers, so an unchanged state costs nothing
//! against GitHub's hourly limit.
//!
//! ```no_run
//! use glint_github::{Client, NewPullRequest, Repo, Token};
//! let repo = Repo { owner: "glinthq".into(), name: "glint".into() };
//! let client = Client::new(Token::new("github_pat_…").expect("a token"));
//! let opened = client.create_pull_request(&repo, &NewPullRequest {
//!     title: "Keep the caret solid while typing".into(),
//!     body: "- Keep the caret solid while typing".into(),
//!     head: "glint/fix-the-caret-blink".into(),
//!     base: "main".into(),
//!     draft: false,
//! })?;
//! println!("#{} {}", opened.number, opened.html_url);
//! # Ok::<(), glint_github::CreateError>(())
//! ```

use std::fmt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::client::{Client, Refusals, encode};
use crate::error::Error;
use crate::model::MergeMethod;
use crate::remote::Repo;

/// Where a pull request stands, in the words the chat's chip shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PullState {
    /// Open and ready for review.
    Open,
    /// Open as a draft.
    Draft,
    /// Closed by merging it.
    Merged,
    /// Closed without merging.
    Closed,
}

impl PullState {
    /// Whether it is still open (a draft too): new work can be pushed to it.
    pub fn is_open(self) -> bool {
        matches!(self, PullState::Open | PullState::Draft)
    }
}

/// A pull request, as Glint shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequest {
    /// Its number (`#42`).
    pub number: u64,
    /// Its title.
    pub title: String,
    /// Its page on github.com.
    pub html_url: String,
    /// Where it stands.
    pub state: PullState,
    /// Its head commit: the newest commit of its branch that GitHub has, whose checks
    /// decide whether it may be merged.
    pub head_sha: String,
    /// The branch it goes into (`main`).
    pub base: String,
}

/// One pull request as its own read gives it (`GET …/pulls/{number}`): what a branch's
/// list gives, and whether GitHub can merge it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullDetails {
    /// The pull request.
    pub pull: PullRequest,
    /// Whether GitHub can merge it now; `None` while GitHub still works it out (it starts
    /// doing so when asked, so a later read has the answer).
    pub mergeable: Option<bool>,
    /// GitHub's word for what stands in the way: `clean`, `unstable` (checks that are not
    /// required failed), `blocked`, `behind`, `dirty` (conflicts), `draft`, `has_hooks`,
    /// `unknown`.
    pub mergeable_state: String,
}

/// Why a pull request was not merged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeError {
    /// GitHub's 409: the pull request has a newer head than the commit whose checks were
    /// read. Its new commit's checks decide.
    HeadChanged,
    /// Any other refusal, in GitHub's words ([`Error::Refused`]), or a kind the app treats
    /// apart.
    Api(Error),
}

impl fmt::Display for MergeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MergeError::HeadChanged => f.write_str("Head branch was modified"),
            MergeError::Api(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for MergeError {}

/// What a new pull request is made of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewPullRequest {
    /// Its title.
    pub title: String,
    /// Its description, in Markdown.
    pub body: String,
    /// The branch it proposes (on the same repository).
    pub head: String,
    /// The branch it goes into, as the remote names it.
    pub base: String,
    /// Opened as a draft.
    pub draft: bool,
}

/// Why a pull request was not opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CreateError {
    /// GitHub has an open pull request for this branch already.
    Exists,
    /// Any other refusal, in GitHub's words: its `message` and its first
    /// `errors[].message` ([`Error::Refused`]), or a kind the app treats apart.
    Api(Error),
}

impl fmt::Display for CreateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CreateError::Exists => f.write_str("A pull request for this branch already exists"),
            CreateError::Api(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for CreateError {}

/// How GitHub's error for a second pull request of a branch starts, in its own words.
const EXISTS: &str = "A pull request already exists";

/// How many of a branch's pull requests are asked for: GitHub lists the newest first.
const BRANCH_PULLS: u32 = 10;

#[derive(Deserialize)]
struct RawPull {
    number: u64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    merged_at: Option<String>,
    #[serde(default)]
    head: Option<RawRef>,
    #[serde(default)]
    base: Option<RawRef>,
}

#[derive(Deserialize)]
struct RawRef {
    #[serde(default, rename = "ref")]
    name: String,
    #[serde(default)]
    sha: String,
}

/// One pull request's own read: the list's fields and GitHub's word on merging it.
#[derive(Deserialize)]
struct RawPullRead {
    #[serde(flatten)]
    pull: RawPull,
    #[serde(default)]
    mergeable: Option<bool>,
    #[serde(default)]
    mergeable_state: Option<String>,
}

/// What GitHub answers to a merge.
#[derive(Deserialize)]
struct RawMerged {
    #[serde(default)]
    sha: String,
}

impl RawPull {
    fn into_pull(self) -> PullRequest {
        let state = if self.state == "open" {
            if self.draft {
                PullState::Draft
            } else {
                PullState::Open
            }
        } else if self.merged_at.as_deref().is_some_and(|at| !at.is_empty()) {
            PullState::Merged
        } else {
            PullState::Closed
        };
        PullRequest {
            number: self.number,
            title: self.title,
            html_url: self.html_url,
            state,
            head_sha: self
                .head
                .as_ref()
                .map(|head| head.sha.clone())
                .unwrap_or_default(),
            base: self.base.map(|base| base.name).unwrap_or_default(),
        }
    }
}

impl Client {
    /// Opens a pull request of `new.head` into `new.base` (`POST /repos/{owner}/{repo}/pulls`).
    /// A refusal keeps GitHub's words; a second pull request of the branch is
    /// [`CreateError::Exists`].
    pub fn create_pull_request(
        &self,
        repo: &Repo,
        new: &NewPullRequest,
    ) -> Result<PullRequest, CreateError> {
        let path = format!("/repos/{}/{}/pulls", repo.owner, repo.name);
        let body = serde_json::json!({
            "title": new.title,
            "body": new.body,
            "head": new.head,
            "base": new.base,
            "draft": new.draft,
        });
        let (_, bytes) = match self.post_with(&path, Some(&body), Refusals::Pulls) {
            Ok(answer) => answer,
            Err(Error::Refused {
                status: 422,
                message,
            }) if message.contains(EXISTS) => {
                return Err(CreateError::Exists);
            }
            Err(error) => return Err(CreateError::Api(error)),
        };
        let raw: RawPull = serde_json::from_slice(&bytes).map_err(|error| {
            CreateError::Api(Error::Network(format!(
                "GitHub's answer could not be read: {error}"
            )))
        })?;
        Ok(raw.into_pull())
    }

    /// The newest pull request whose head is `<owner>:<branch>`, in any state
    /// (`GET /repos/{owner}/{repo}/pulls?head=…&state=all`), through the kept answers.
    pub fn branch_pull_request(
        &self,
        repo: &Repo,
        branch: &str,
    ) -> Result<Option<PullRequest>, Error> {
        let pulls: Vec<RawPull> = self.json(&branch_pulls_path(repo, branch))?;
        Ok(pulls
            .into_iter()
            .max_by_key(|pull| pull.number)
            .map(RawPull::into_pull))
    }

    /// Pull request `number`, with whether GitHub can merge it
    /// (`GET /repos/{owner}/{repo}/pulls/{number}`), through the kept answers.
    pub fn pull_request(&self, repo: &Repo, number: u64) -> Result<PullDetails, Error> {
        let read: RawPullRead = self.json(&pull_path(repo, number))?;
        Ok(PullDetails {
            pull: read.pull.into_pull(),
            mergeable: read.mergeable,
            mergeable_state: read.mergeable_state.unwrap_or_default(),
        })
    }

    /// Merges pull request `number` with `method`, only if its head is still `sha`, the
    /// commit whose checks passed (`PUT /repos/{owner}/{repo}/pulls/{number}/merge`). Gives
    /// the merge commit's sha. A newer head is [`MergeError::HeadChanged`]; any other
    /// refusal keeps GitHub's words.
    pub fn merge_pull_request(
        &self,
        repo: &Repo,
        number: u64,
        method: MergeMethod,
        sha: &str,
    ) -> Result<String, MergeError> {
        let path = format!("{}/merge", pull_path(repo, number));
        let body = serde_json::json!({
            "merge_method": method.setting(),
            "sha": sha,
        });
        let (_, bytes) = match self.put_with(&path, Some(&body), Refusals::Pulls) {
            Ok(answer) => answer,
            Err(Error::Refused { status: 409, .. }) => return Err(MergeError::HeadChanged),
            Err(error) => return Err(MergeError::Api(error)),
        };
        let merged: RawMerged = serde_json::from_slice(&bytes).map_err(|error| {
            MergeError::Api(Error::Network(format!(
                "GitHub's answer could not be read: {error}"
            )))
        })?;
        Ok(merged.sha)
    }
}

/// The path of one pull request.
pub(crate) fn pull_path(repo: &Repo, number: u64) -> String {
    format!("/repos/{}/{}/pulls/{number}", repo.owner, repo.name)
}

/// The path a branch's pull requests are asked at.
pub(crate) fn branch_pulls_path(repo: &Repo, branch: &str) -> String {
    format!(
        "/repos/{}/{}/pulls?head={}&state=all&per_page={BRANCH_PULLS}",
        repo.owner,
        repo.name,
        encode(&format!("{}:{branch}", repo.owner))
    )
}

/// The repository's pull-request template, relative to `root`: `pull_request_template.md`
/// in any case of the name, in `.github/`, in the root or in `docs/`, the first found, as
/// GitHub looks for it.
pub fn template(root: &Path) -> Option<PathBuf> {
    for folder in [Some(".github"), None, Some("docs")] {
        let dir = match folder {
            Some(folder) => root.join(folder),
            None => root.to_path_buf(),
        };
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.eq_ignore_ascii_case("pull_request_template.md"))
            .collect();
        names.sort();
        if let Some(name) = names.into_iter().next() {
            return Some(match folder {
                Some(folder) => Path::new(folder).join(name),
                None => PathBuf::from(name),
            });
        }
    }
    None
}
