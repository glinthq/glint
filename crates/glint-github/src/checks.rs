//! A commit's checks: its check runs (an Actions job is one), its commit statuses, what they sum to
//! as GitHub's merge box counts them, and the end of a failed Actions job's failed steps, which Fix
//! CI gives the agent.
//!
//! GitHub lists a private repository's check runs only to classic tokens and GitHub Apps'
//! tokens; it refuses a fine-grained token. Then the commit's Actions runs and their jobs
//! stand for the check runs, each job a check, as the title bar's dot reads them, and the
//! answer says so. Statuses need "Commit statuses: Read"; without it the answer has none, and
//! says that too. Both reads go through the client's kept answers, so unchanged checks cost
//! nothing against GitHub's hourly limit.
//!
//! ```no_run
//! use glint_github::{Client, Repo, Token};
//! let repo = Repo { owner: "glinthq".into(), name: "glint".into() };
//! let client = Client::new(Token::new("github_pat_…").expect("a token"));
//! let checks = client.checks(&repo, "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678")?;
//! println!("{:?} — {}", checks.sum(), checks.line());
//! # Ok::<(), glint_github::Error>(())
//! ```

use std::collections::HashSet;

use serde::Deserialize;

use crate::client::{BRANCH_RUNS, Client, encode};
use crate::error::Error;
use crate::log::cut;
use crate::model::{Job, Outcome, Step};
use crate::remote::Repo;

/// How one check stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CheckState {
    /// Ended `failure`, `timed_out`, `action_required` or `startup_failure`; a status that is
    /// `error` or `failure`.
    Failed,
    /// Not ended yet: queued, waiting, in progress; a status that is `pending`.
    Running,
    /// Ended `cancelled` or `stale`.
    Cancelled,
    /// Ended `skipped`: it sums as passed.
    Skipped,
    /// Ended `success` or `neutral`; a status that is `success`.
    Passed,
}

impl CheckState {
    /// A check run's (or an Actions job's) `status` and `conclusion`.
    pub fn of_run(status: &str, conclusion: Option<&str>) -> Self {
        if status != "completed" {
            return CheckState::Running;
        }
        match conclusion.unwrap_or("") {
            "failure" | "timed_out" | "action_required" | "startup_failure" => CheckState::Failed,
            "cancelled" | "stale" => CheckState::Cancelled,
            "skipped" => CheckState::Skipped,
            "success" | "neutral" => CheckState::Passed,
            // A conclusion GitHub adds later neither passes nor fails: it keeps a merge
            // waiting without asking the agent for a fix.
            _ => CheckState::Cancelled,
        }
    }

    /// A commit status's `state`.
    pub fn of_status(state: &str) -> Self {
        match state {
            "error" | "failure" => CheckState::Failed,
            "pending" => CheckState::Running,
            "success" => CheckState::Passed,
            _ => CheckState::Cancelled,
        }
    }
}

/// What a commit's checks sum to, in this order: one failed makes it failed, else one
/// running makes it running, else one cancelled makes it cancelled, else it passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sum {
    /// A check failed.
    Failed,
    /// None failed, and one has not ended.
    Running,
    /// All ended, none failed, one was cancelled.
    Cancelled,
    /// All passed or were skipped.
    Passed,
}

impl Sum {
    /// How it is drawn: the Actions tool's icons, a cancelled sum as a slashed circle.
    pub fn outcome(self) -> Outcome {
        match self {
            Sum::Failed => Outcome::Failed,
            Sum::Running => Outcome::Running,
            Sum::Cancelled => Outcome::Skipped,
            Sum::Passed => Outcome::Passed,
        }
    }
}

/// Where a check comes from, and what Fix CI can tell the agent about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckSource {
    /// A GitHub Actions job: its run and the job, whose log can be read.
    Actions {
        /// The run's id.
        run: u64,
        /// The job's id.
        job: u64,
    },
    /// Another app's check run: its output's title and summary (Markdown), empty when it
    /// gave none.
    App {
        /// The output's title.
        title: String,
        /// The output's summary.
        summary: String,
    },
    /// A commit status: its description, empty when it gave none.
    Status {
        /// The status's description.
        description: String,
    },
}

/// One check of a commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    /// Its name: a check run's (an Actions job's own name) or a status's context.
    pub name: String,
    /// How it stands.
    pub state: CheckState,
    /// Its page: a check run's `details_url`, else its `html_url`; a status's `target_url`;
    /// an Actions job's page. Empty when GitHub gave none.
    pub url: String,
    /// Where it comes from.
    pub source: CheckSource,
}

/// A commit's checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checks {
    /// The commit they ran on.
    pub sha: String,
    /// Every check: the check runs in GitHub's order, then the statuses.
    pub checks: Vec<Check>,
    /// GitHub refused this token the check runs, so the commit's Actions jobs stand for
    /// them: other apps' checks are not here.
    pub actions_only: bool,
    /// GitHub refused this token the commit statuses: none are here.
    pub no_statuses: bool,
}

impl Checks {
    /// What they sum to; `None` when the commit has no checks.
    pub fn sum(&self) -> Option<Sum> {
        if self.checks.is_empty() {
            None
        } else if self.count(CheckState::Failed) > 0 {
            Some(Sum::Failed)
        } else if self.count(CheckState::Running) > 0 {
            Some(Sum::Running)
        } else if self.count(CheckState::Cancelled) > 0 {
            Some(Sum::Cancelled)
        } else {
            Some(Sum::Passed)
        }
    }

    /// How many checks stand as `state`.
    pub fn count(&self, state: CheckState) -> usize {
        self.checks
            .iter()
            .filter(|check| check.state == state)
            .count()
    }

    /// The checks that failed, in order.
    pub fn failed(&self) -> impl Iterator<Item = &Check> {
        self.checks
            .iter()
            .filter(|check| check.state == CheckState::Failed)
    }

    /// The commit's short sha (`a1b2c3d`).
    pub fn short_sha(&self) -> String {
        self.sha.chars().take(7).collect()
    }

    /// The counts in the sum's order, skipped after passed: "Checks on a1b2c3d: 1 failed,
    /// 2 running, 3 passed", or "No checks ran on a1b2c3d." without any.
    pub fn line(&self) -> String {
        let short = self.short_sha();
        if self.checks.is_empty() {
            return format!("No checks ran on {short}.");
        }
        let parts: Vec<String> = [
            (CheckState::Failed, "failed"),
            (CheckState::Running, "running"),
            (CheckState::Cancelled, "cancelled"),
            (CheckState::Passed, "passed"),
            (CheckState::Skipped, "skipped"),
        ]
        .into_iter()
        .filter_map(|(state, word)| {
            let count = self.count(state);
            (count > 0).then(|| format!("{count} {word}"))
        })
        .collect();
        format!("Checks on {short}: {}", parts.join(", "))
    }

    /// "Failed: CI / Test (Windows), Lint", when some failed.
    pub fn failed_line(&self) -> Option<String> {
        let names: Vec<&str> = self.failed().map(|check| check.name.as_str()).collect();
        (!names.is_empty()).then(|| format!("Failed: {}", names.join(", ")))
    }

    /// What this token could not read, in words, for the end of the chip's tooltip.
    pub fn token_lines(&self) -> Vec<&'static str> {
        let mut lines = Vec::new();
        if self.actions_only {
            lines.push("Only GitHub Actions: this token cannot read other apps' checks.");
        }
        if self.no_statuses {
            lines.push("This token cannot read commit statuses.");
        }
        lines
    }
}

/// One failed step of an Actions job, with the end of its log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedStep {
    /// The step's name (`Run cargo test --workspace`).
    pub name: String,
    /// Its last lines, without their moments, as [`cut`] writes them.
    pub lines: Vec<String>,
}

/// The failed steps of a finished job's `log` (its `steps` in order), each with its last
/// `last` lines. A job that failed with no failed step gives the last step that wrote
/// lines.
pub fn failed_steps(log: &str, steps: &[Step], last: usize) -> Vec<FailedStep> {
    let cut = cut(log, steps);
    let lines: Vec<&str> = cut.text.lines().collect();
    let mut chosen: Vec<usize> = cut
        .steps
        .iter()
        .enumerate()
        .filter(|(_, rows)| rows.outcome == Outcome::Failed)
        .map(|(i, _)| i)
        .collect();
    if chosen.is_empty() {
        chosen.extend(cut.steps.iter().rposition(|rows| rows.has_lines()));
    }
    chosen
        .into_iter()
        .filter_map(|i| {
            // `cut` writes one row range per step, in the steps' order.
            let rows = cut.steps.get(i)?;
            let name = steps.get(i)?.name.clone();
            let body: &[&str] = if rows.has_lines() {
                lines.get(rows.header + 1..=rows.last).unwrap_or(&[])
            } else {
                &[]
            };
            let from = body.len().saturating_sub(last);
            Some(FailedStep {
                name,
                lines: body[from..]
                    .iter()
                    .map(|line| line.strip_prefix("  ").unwrap_or(line).to_string())
                    .collect(),
            })
        })
        .collect()
}

#[derive(Deserialize)]
struct CheckRuns {
    #[serde(default)]
    check_runs: Vec<RawCheckRun>,
}

#[derive(Deserialize)]
struct RawCheckRun {
    #[serde(default)]
    name: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    details_url: Option<String>,
    #[serde(default)]
    output: Option<RawOutput>,
    #[serde(default)]
    app: Option<RawApp>,
}

#[derive(Deserialize)]
struct RawOutput {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    summary: Option<String>,
}

#[derive(Deserialize)]
struct RawApp {
    #[serde(default)]
    slug: Option<String>,
}

#[derive(Deserialize)]
struct CombinedStatus {
    #[serde(default)]
    statuses: Vec<RawStatus>,
}

#[derive(Deserialize)]
struct RawStatus {
    #[serde(default)]
    state: String,
    #[serde(default)]
    context: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    target_url: Option<String>,
}

/// The app whose check runs are Actions jobs.
const ACTIONS_APP: &str = "github-actions";

impl RawCheckRun {
    fn into_check(self) -> Check {
        let state = CheckState::of_run(&self.status, self.conclusion.as_deref());
        let url = self
            .details_url
            .filter(|url| !url.is_empty())
            .or(self.html_url)
            .unwrap_or_default();
        let actions = self
            .app
            .as_ref()
            .and_then(|app| app.slug.as_deref())
            .is_some_and(|slug| slug == ACTIONS_APP);
        let source = match actions.then(|| actions_ids(&url)).flatten() {
            Some((run, job)) => CheckSource::Actions { run, job },
            None => {
                let output = self.output.unwrap_or(RawOutput {
                    title: None,
                    summary: None,
                });
                CheckSource::App {
                    title: output.title.unwrap_or_default(),
                    summary: output.summary.unwrap_or_default(),
                }
            }
        };
        Check {
            name: self.name,
            state,
            url,
            source,
        }
    }
}

impl RawStatus {
    fn into_check(self) -> Check {
        Check {
            name: self.context,
            state: CheckState::of_status(&self.state),
            url: self.target_url.unwrap_or_default(),
            source: CheckSource::Status {
                description: self.description.unwrap_or_default(),
            },
        }
    }
}

/// The run and the job an Actions check's page names: `…/actions/runs/<run>/job/<job>`.
fn actions_ids(url: &str) -> Option<(u64, u64)> {
    let (_, rest) = url.split_once("/actions/runs/")?;
    let (run, rest) = rest.split_once("/job/")?;
    let job: String = rest.chars().take_while(char::is_ascii_digit).collect();
    Some((run.parse().ok()?, job.parse().ok()?))
}

impl Client {
    /// The checks of commit `sha`: its check runs (every page; GitHub gives the latest run
    /// of each name) and its statuses (the latest of each context). A token GitHub refuses
    /// the check runs reads the commit's Actions jobs instead; a token it refuses the
    /// statuses goes on without them. Either is said in the answer.
    pub fn checks(&self, repo: &Repo, sha: &str) -> Result<Checks, Error> {
        let mut checks = Vec::new();
        let mut actions_only = false;
        let runs = format!(
            "/repos/{}/{}/commits/{}/check-runs?per_page=100",
            repo.owner,
            repo.name,
            encode(sha)
        );
        match self.pages(&runs, |answer: CheckRuns| answer.check_runs) {
            Ok(runs) => checks.extend(runs.into_iter().map(RawCheckRun::into_check)),
            // A fine-grained token ("Resource not accessible by personal access token"),
            // or an app's token without the Checks permission.
            Err(Error::Refused { status: 403, .. }) => {
                actions_only = true;
                checks.extend(self.actions_checks(repo, sha)?);
            }
            Err(error) => return Err(error),
        }
        let mut no_statuses = false;
        let statuses = format!(
            "/repos/{}/{}/commits/{}/status?per_page=100",
            repo.owner,
            repo.name,
            encode(sha)
        );
        match self.json::<CombinedStatus>(&statuses) {
            Ok(combined) => checks.extend(combined.statuses.into_iter().map(RawStatus::into_check)),
            Err(Error::Refused { status: 403, .. }) => no_statuses = true,
            Err(error) => return Err(error),
        }
        Ok(Checks {
            sha: sha.to_string(),
            checks,
            actions_only,
            no_statuses,
        })
    }

    /// The jobs of commit `sha`'s Actions runs as checks: the newest run of a workflow
    /// names a job first, and an older run's job of the same name is left out.
    fn actions_checks(&self, repo: &Repo, sha: &str) -> Result<Vec<Check>, Error> {
        let runs = self.commit_runs(repo, sha, BRANCH_RUNS)?;
        let mut seen = HashSet::new();
        let mut checks = Vec::new();
        for run in runs.iter().filter(|run| run.head_sha == sha) {
            for job in self.jobs(repo, run.id)? {
                if !seen.insert((run.workflow_id, job.name.clone())) {
                    continue;
                }
                checks.push(Check {
                    state: CheckState::of_run(&job.status, job.conclusion.as_deref()),
                    url: job.html_url,
                    source: CheckSource::Actions {
                        run: run.id,
                        job: job.id,
                    },
                    name: job.name,
                });
            }
        }
        Ok(checks)
    }

    /// One Actions job, with its steps (`GET /repos/{owner}/{repo}/actions/jobs/{id}`).
    pub fn job(&self, repo: &Repo, job: u64) -> Result<Job, Error> {
        self.json(&format!(
            "/repos/{}/{}/actions/jobs/{job}",
            repo.owner, repo.name
        ))
    }

    /// The failed steps of Actions job `job`, each with the last `last` lines of its log
    /// ([`failed_steps`]). `None` while the job still runs: its log is not whole yet.
    pub fn job_failures(
        &self,
        repo: &Repo,
        job: u64,
        last: usize,
    ) -> Result<Option<Vec<FailedStep>>, Error> {
        let job = self.job(repo, job)?;
        if !job.finished() {
            return Ok(None);
        }
        let log = self.job_log(repo, job.id)?;
        Ok(Some(failed_steps(&log, &job.steps, last)))
    }
}
