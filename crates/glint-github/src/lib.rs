//! GitHub for Glint, without any UI: what `glint-app` and the Actions tool build on.
//!
//! - [`remote`] — which repository on github.com a git remote names (`owner/repo`), with user
//!   info dropped, and which remote to use (`github-actions.remote-name`, else the first one on
//!   GitHub).
//! - [`client`] — a blocking REST client of `https://api.github.com` over `ureq`: the signed-in
//!   user, a branch's or a commit's runs, the workflows and their runs, a run's jobs with their
//!   steps, a job's log. The token goes only to the API's host; `ETag`s make an unchanged answer
//!   free. Errors come in the kinds the UI treats differently ([`Error`]). The requests that change
//!   something: re-run, re-run failed jobs, cancel, start a workflow by hand — and the repository,
//!   one run and the environments.
//! - [`pulls`] — pull requests: open one, find a branch's newest one and its state, and the
//!   repository's pull-request template; its head commit, whether GitHub can merge it, and merging
//!   it.
//! - [`checks`] — a commit's checks: check runs and statuses, what they sum to, and the end of a
//!   failed Actions job's failed steps.
//! - [`access`] — what a sign-in may write, and when it may not, why in words.
//! - [`workflow`] — a workflow file's `workflow_dispatch` and its inputs.
//! - [`token`] — the GitHub CLI's token (`gh auth token --hostname github.com`).
//! - [`log`] — a job's log cut into its steps, ready for a read-only tab that folds by
//!   indentation.
//! - [`fake`] — a stand-in server and GitHub's answers for one repository, for tests: no test
//!   talks to the real GitHub.
//!
//! No GPUI and no tokio: the calls block, and the app runs them on a background thread.
//!
//! ```no_run
//! use glint_github::{Client, Token, repo_from_url, BRANCH_RUNS};
//! let repo = repo_from_url("git@github.com:glinthq/glint.git").expect("on GitHub");
//! let client = Client::new(Token::new("github_pat_…").expect("a token"));
//! let login = client.user()?.login;
//! for run in client.branch_runs(&repo, "main", BRANCH_RUNS)? {
//!     println!("{} #{} {:?}", run.display_title, run.run_number, run.outcome());
//! }
//! # Ok::<(), glint_github::Error>(())
//! ```

#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

pub mod access;
pub mod checks;
pub mod client;
pub mod error;
pub mod fake;
pub mod log;
pub mod model;
pub mod pulls;
pub mod remote;
pub mod time;
pub mod token;
pub mod workflow;

pub use access::{ReadOnly, Remedy, TOKEN_SETTINGS_URL, read_only};
pub use checks::{Check, CheckSource, CheckState, Checks, FailedStep, Sum, failed_steps};
pub use client::{API, API_VERSION, BRANCH_RUNS, Client, Scopes, Token, WORKFLOW_RUNS, WorkflowId};
pub use error::{Error, clock};
pub use log::{JobLog, StepRows, cut};
pub use model::{
    Actor, Dispatched, Environment, Job, MergeMethod, Outcome, Permissions, RERUN_DAYS, Repository,
    Run, Step, Summary, User, Workflow,
};
pub use pulls::{
    CreateError, MergeError, NewPullRequest, PullDetails, PullRequest, PullState, template,
};
pub use remote::{Repo, choose_remote, repo_from_url};
pub use time::{Timestamp, ago, duration};
pub use token::{CliError, cli_token, find_gh};
pub use workflow::{Dispatch, DispatchInput, InputKind, dispatch_of};
