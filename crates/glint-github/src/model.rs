//! What GitHub's Actions API answers, as far as Glint shows it: workflows, their runs, a run's
//! jobs and a job's steps (`docs.github.com/rest/actions`). Fields Glint does not show are not
//! read, so a new field in an answer changes nothing.

use serde::Deserialize;

use crate::time::Timestamp;

/// The four ways a run, a job or a step is drawn: its icon and colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Outcome {
    /// Finished and succeeded: a check in `primary`.
    Passed,
    /// Failed, timed out or could not start: a cross in `status.error`.
    Failed,
    /// Queued, waiting or in progress: a circle in `status.warning`.
    Running,
    /// Cancelled, skipped or neutral: a slashed circle in `text.muted`.
    Skipped,
}

impl Outcome {
    /// The outcome of GitHub's `status` and `conclusion` pair. Anything not finished is
    /// running; a conclusion GitHub adds later reads as skipped rather than as a failure.
    pub fn of(status: &str, conclusion: Option<&str>) -> Self {
        if status != "completed" {
            return Outcome::Running;
        }
        match conclusion.unwrap_or("") {
            "success" => Outcome::Passed,
            "failure" | "timed_out" | "startup_failure" => Outcome::Failed,
            // Waiting for someone to approve it: still to happen.
            "action_required" => Outcome::Running,
            _ => Outcome::Skipped,
        }
    }

    /// The one-character mark a log's step header starts with.
    pub fn mark(self) -> &'static str {
        match self {
            Outcome::Passed => "✓",
            Outcome::Failed => "✗",
            Outcome::Running => "○",
            Outcome::Skipped => "⊘",
        }
    }
}

/// The signed-in account (`GET /user`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct User {
    /// The account's name, as in `github.com/<login>`.
    pub login: String,
}

/// A workflow file of the repository (`GET /repos/{owner}/{repo}/actions/workflows`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Workflow {
    /// GitHub's id, which `…/workflows/{id}/runs` takes.
    pub id: u64,
    /// The workflow's `name:`, or its path when it has none.
    pub name: String,
    /// The file, as `.github/workflows/ci.yml`.
    pub path: String,
    /// `active`, `disabled_manually`, …
    #[serde(default)]
    pub state: String,
    /// Its page on github.com.
    #[serde(default)]
    pub html_url: String,
}

/// One run of a workflow (`…/actions/runs`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Run {
    /// GitHub's id, which `…/runs/{id}/jobs` takes.
    pub id: u64,
    /// The workflow's name.
    #[serde(default)]
    pub name: Option<String>,
    /// The title GitHub shows: the commit's first line, or the pull request's title.
    #[serde(default)]
    pub display_title: String,
    /// The run's number in its workflow (`#42`).
    pub run_number: u64,
    /// `queued`, `in_progress`, `completed`, …
    pub status: String,
    /// `success`, `failure`, … once completed.
    #[serde(default)]
    pub conclusion: Option<String>,
    /// The workflow it is a run of.
    #[serde(default)]
    pub workflow_id: u64,
    /// The branch it ran on.
    #[serde(default)]
    pub head_branch: Option<String>,
    /// The commit it ran on.
    #[serde(default)]
    pub head_sha: String,
    /// `push`, `pull_request`, …
    #[serde(default)]
    pub event: String,
    /// When the run was created.
    #[serde(default)]
    pub created_at: Option<String>,
    /// When this attempt started.
    #[serde(default)]
    pub run_started_at: Option<String>,
    /// When the run last changed (its end, once completed).
    #[serde(default)]
    pub updated_at: Option<String>,
    /// Its page on github.com.
    #[serde(default)]
    pub html_url: String,
    /// Which attempt this is: 1, then one more for each re-run.
    #[serde(default = "first_attempt")]
    pub run_attempt: u32,
    /// Who started the run.
    #[serde(default)]
    pub actor: Option<Actor>,
    /// Who started this attempt (a re-run's), when GitHub says.
    #[serde(default)]
    pub triggering_actor: Option<Actor>,
}

fn first_attempt() -> u32 {
    1
}

/// An account, as a run names who started it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Actor {
    /// The account's name.
    pub login: String,
}

/// How long after it was created GitHub lets a run be re-run, in days.
pub const RERUN_DAYS: i64 = 30;

impl Run {
    /// How it is drawn.
    pub fn outcome(&self) -> Outcome {
        Outcome::of(&self.status, self.conclusion.as_deref())
    }

    /// Whether it has finished (its status is `completed`).
    pub fn finished(&self) -> bool {
        self.status == "completed"
    }

    /// When it was created, which is what GitHub's 30 days of re-running count from.
    pub fn created(&self) -> Option<Timestamp> {
        self.created_at.as_deref().and_then(Timestamp::parse)
    }

    /// Who started this attempt: a re-run's actor, else the run's.
    pub fn started_by(&self) -> Option<&str> {
        self.triggering_actor
            .as_ref()
            .or(self.actor.as_ref())
            .map(|actor| actor.login.as_str())
    }

    /// Whether GitHub still re-runs it, seen at `now`: it has finished, and it was created
    /// less than [`RERUN_DAYS`] ago. A run of unknown age is offered, and GitHub says no.
    pub fn can_rerun(&self, now: Timestamp) -> bool {
        self.finished()
            && self
                .created()
                .is_none_or(|created| created.seconds_until(now) < RERUN_DAYS * 86_400)
    }

    /// Whether its failed jobs can be re-run on their own, seen at `now`: it can be re-run,
    /// and it failed or timed out. (Whether GitHub takes a cancelled run's cancelled jobs
    /// for failed ones is not documented, so a cancelled run is not offered this.)
    pub fn can_rerun_failed_jobs(&self, now: Timestamp) -> bool {
        self.can_rerun(now) && matches!(self.conclusion.as_deref(), Some("failure" | "timed_out"))
    }

    /// Whether it can be cancelled: it has not finished.
    pub fn can_cancel(&self) -> bool {
        !self.finished()
    }

    /// When the run started (this attempt), else when it was created.
    pub fn started(&self) -> Option<Timestamp> {
        self.run_started_at
            .as_deref()
            .or(self.created_at.as_deref())
            .and_then(Timestamp::parse)
    }

    /// How long it ran, in seconds: to its last change when completed, to `now` while it runs.
    pub fn seconds(&self, now: Timestamp) -> Option<i64> {
        let start = self.started()?;
        let end = if self.status == "completed" {
            self.updated_at.as_deref().and_then(Timestamp::parse)?
        } else {
            now
        };
        Some(start.seconds_until(end).max(0))
    }
}

/// One job of a run (`…/runs/{id}/jobs`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Job {
    /// GitHub's id, which `…/jobs/{id}/logs` takes.
    pub id: u64,
    /// The run it belongs to.
    #[serde(default)]
    pub run_id: u64,
    /// The job's name (`build (ubuntu-latest)`).
    pub name: String,
    /// `queued`, `in_progress`, `completed`, …
    pub status: String,
    /// `success`, `failure`, … once completed.
    #[serde(default)]
    pub conclusion: Option<String>,
    /// When it started.
    #[serde(default)]
    pub started_at: Option<String>,
    /// When it ended.
    #[serde(default)]
    pub completed_at: Option<String>,
    /// Its steps, in order.
    #[serde(default)]
    pub steps: Vec<Step>,
    /// Its page on github.com.
    #[serde(default)]
    pub html_url: String,
}

impl Job {
    /// How it is drawn.
    pub fn outcome(&self) -> Outcome {
        Outcome::of(&self.status, self.conclusion.as_deref())
    }

    /// Whether it has finished, so that its log can be read.
    pub fn finished(&self) -> bool {
        self.status == "completed"
    }

    /// How long it ran, in seconds, once it has started and ended.
    pub fn seconds(&self) -> Option<i64> {
        span(self.started_at.as_deref(), self.completed_at.as_deref())
    }
}

/// One step of a job.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Step {
    /// The step's name (`Run cargo test`).
    pub name: String,
    /// Its place in the job, from 1.
    #[serde(default)]
    pub number: u32,
    /// `queued`, `in_progress`, `completed`, …
    pub status: String,
    /// `success`, `failure`, `skipped`, … once completed.
    #[serde(default)]
    pub conclusion: Option<String>,
    /// When it started (none for a step that never ran).
    #[serde(default)]
    pub started_at: Option<String>,
    /// When it ended.
    #[serde(default)]
    pub completed_at: Option<String>,
}

impl Step {
    /// How it is drawn.
    pub fn outcome(&self) -> Outcome {
        Outcome::of(&self.status, self.conclusion.as_deref())
    }

    /// How long it ran, in seconds, once it has started and ended.
    pub fn seconds(&self) -> Option<i64> {
        span(self.started_at.as_deref(), self.completed_at.as_deref())
    }
}

fn span(start: Option<&str>, end: Option<&str>) -> Option<i64> {
    let start = Timestamp::parse(start?)?;
    let end = Timestamp::parse(end?)?;
    Some(start.seconds_until(end).max(0))
}

/// The repository (`GET /repos/{owner}/{repo}`), as far as writing needs it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Repository {
    /// The branch a workflow is started on when there is no better one (`main`).
    #[serde(default)]
    pub default_branch: String,
    /// What the signed-in person may do in it; absent when GitHub does not say.
    #[serde(default)]
    pub permissions: Option<Permissions>,
    /// Whether a pull request may be merged with a merge commit; absent when GitHub does
    /// not show this sign-in the repository's settings.
    #[serde(default)]
    pub allow_merge_commit: Option<bool>,
    /// Whether a pull request may be squashed and merged.
    #[serde(default)]
    pub allow_squash_merge: Option<bool>,
    /// Whether a pull request may be rebased and merged.
    #[serde(default)]
    pub allow_rebase_merge: Option<bool>,
}

impl Repository {
    /// The ways the repository lets a pull request be merged, in GitHub's order. A way
    /// GitHub does not say about is offered, and GitHub says no to it if it must; since
    /// GitHub always allows one, a repository that seems to allow none offers all three.
    pub fn merge_methods(&self) -> Vec<MergeMethod> {
        let allowed: Vec<MergeMethod> = MergeMethod::ALL
            .into_iter()
            .filter(|method| {
                let allowed = match method {
                    MergeMethod::Merge => self.allow_merge_commit,
                    MergeMethod::Squash => self.allow_squash_merge,
                    MergeMethod::Rebase => self.allow_rebase_merge,
                };
                allowed != Some(false)
            })
            .collect();
        if allowed.is_empty() {
            MergeMethod::ALL.to_vec()
        } else {
            allowed
        }
    }
}

/// How a pull request is merged (`merge_method` of `PUT …/pulls/{n}/merge`). Squash is
/// the default of `glint.agent.pullRequestMergeMethod`, as Claude's desktop app asks GitHub
/// for it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum MergeMethod {
    /// A merge commit of the head into the base.
    Merge,
    /// The pull request's commits as one commit on the base.
    #[default]
    Squash,
    /// Each commit rebased onto the base.
    Rebase,
}

impl MergeMethod {
    /// All three, in the order GitHub's merge button lists them.
    pub const ALL: [MergeMethod; 3] =
        [MergeMethod::Merge, MergeMethod::Squash, MergeMethod::Rebase];

    /// The value GitHub's API and the setting `glint.agent.pullRequestMergeMethod` take:
    /// `merge`, `squash`, `rebase`.
    pub fn setting(self) -> &'static str {
        match self {
            MergeMethod::Merge => "merge",
            MergeMethod::Squash => "squash",
            MergeMethod::Rebase => "rebase",
        }
    }

    /// The method a setting's value names, if it names one.
    pub fn from_setting(value: &str) -> Option<Self> {
        MergeMethod::ALL
            .into_iter()
            .find(|method| method.setting() == value)
    }

    /// GitHub's own words for it on the merge button.
    pub fn words(self) -> &'static str {
        match self {
            MergeMethod::Merge => "Create a merge commit",
            MergeMethod::Squash => "Squash and merge",
            MergeMethod::Rebase => "Rebase and merge",
        }
    }
}

/// A person's role in a repository, as `GET /repos/{owner}/{repo}` gives it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub struct Permissions {
    /// Administers it.
    #[serde(default)]
    pub admin: bool,
    /// Maintains it.
    #[serde(default)]
    pub maintain: bool,
    /// Writes to it (pushes).
    #[serde(default)]
    pub push: bool,
    /// Triages its issues.
    #[serde(default)]
    pub triage: bool,
    /// Reads it.
    #[serde(default)]
    pub pull: bool,
}

impl Permissions {
    /// Whether the role may re-run, cancel and start runs: write access or more.
    pub fn writes(&self) -> bool {
        self.admin || self.maintain || self.push
    }
}

/// A deployment environment of the repository (`GET …/environments`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Environment {
    /// Its name, which an `environment` input takes.
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Environments {
    #[serde(default)]
    pub environments: Vec<Environment>,
}

/// What GitHub said to a request to start a workflow.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dispatched {
    /// The new run's id, when GitHub gave it (a 200 with `return_run_details`); none after
    /// a 204.
    pub run: Option<u64>,
    /// The new run's page, when GitHub gave it.
    pub html_url: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct DispatchAnswer {
    #[serde(default)]
    pub workflow_run_id: Option<u64>,
    #[serde(default)]
    pub html_url: Option<String>,
}

/// The list answers wrap their items in an object with a count.
#[derive(Debug, Deserialize)]
pub(crate) struct Runs {
    #[serde(default)]
    pub workflow_runs: Vec<Run>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Workflows {
    #[serde(default)]
    pub workflows: Vec<Workflow>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Jobs {
    #[serde(default)]
    pub jobs: Vec<Job>,
}

/// How the newest commit's runs on a branch add up, as GitHub sums a commit's checks: one
/// failure makes it failed, else one still running makes it running, else it passed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    /// The sum: [`Outcome::Failed`], [`Outcome::Running`] or [`Outcome::Passed`].
    pub outcome: Outcome,
    /// The commit the runs ran on.
    pub sha: String,
    /// How many runs passed.
    pub passed: usize,
    /// How many failed.
    pub failed: usize,
    /// How many are still running.
    pub running: usize,
    /// How many were cancelled or skipped.
    pub skipped: usize,
    /// When the newest of them last changed.
    pub updated: Option<Timestamp>,
}

impl Summary {
    /// The sum of the newest commit's runs among `runs` (newest first, as GitHub lists
    /// them). `None` without runs, or when every run of that commit was skipped.
    pub fn of(runs: &[Run]) -> Option<Self> {
        let sha = runs.first()?.head_sha.clone();
        let mut summary = Summary {
            outcome: Outcome::Passed,
            sha: sha.clone(),
            passed: 0,
            failed: 0,
            running: 0,
            skipped: 0,
            updated: None,
        };
        for run in runs.iter().filter(|r| r.head_sha == sha) {
            match run.outcome() {
                Outcome::Passed => summary.passed += 1,
                Outcome::Failed => summary.failed += 1,
                Outcome::Running => summary.running += 1,
                Outcome::Skipped => summary.skipped += 1,
            }
            let updated = run.updated_at.as_deref().and_then(Timestamp::parse);
            summary.updated = summary.updated.max(updated);
        }
        summary.outcome = if summary.failed > 0 {
            Outcome::Failed
        } else if summary.running > 0 {
            Outcome::Running
        } else if summary.passed > 0 {
            Outcome::Passed
        } else {
            return None;
        };
        Some(summary)
    }

    /// The dot's tooltip: `Actions: 3 passed, 1 failed on a1b2c3d · 3 min ago`.
    pub fn tooltip(&self, now: Timestamp) -> String {
        let mut parts = Vec::new();
        if self.passed > 0 {
            parts.push(format!("{} passed", self.passed));
        }
        if self.failed > 0 {
            parts.push(format!("{} failed", self.failed));
        }
        if self.running > 0 {
            parts.push(format!("{} running", self.running));
        }
        if self.skipped > 0 {
            parts.push(format!("{} skipped", self.skipped));
        }
        let short: String = self.sha.chars().take(7).collect();
        let mut text = format!("Actions: {} on {short}", parts.join(", "));
        if let Some(updated) = self.updated {
            text.push_str(" · ");
            text.push_str(&crate::time::ago(updated, now));
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(sha: &str, status: &str, conclusion: Option<&str>) -> Run {
        Run {
            id: 1,
            name: Some("CI".into()),
            display_title: "t".into(),
            run_number: 1,
            status: status.into(),
            conclusion: conclusion.map(Into::into),
            workflow_id: 1,
            head_branch: Some("main".into()),
            head_sha: sha.into(),
            event: "push".into(),
            created_at: Some("2026-11-29T10:00:00Z".into()),
            run_started_at: Some("2026-11-29T10:00:00Z".into()),
            updated_at: Some("2026-11-29T10:01:42Z".into()),
            html_url: String::new(),
            run_attempt: 1,
            actor: None,
            triggering_actor: None,
        }
    }

    #[test]
    fn outcomes() {
        assert_eq!(Outcome::of("completed", Some("success")), Outcome::Passed);
        for failed in ["failure", "timed_out", "startup_failure"] {
            assert_eq!(Outcome::of("completed", Some(failed)), Outcome::Failed);
        }
        for running in ["queued", "waiting", "in_progress", "requested", "pending"] {
            assert_eq!(Outcome::of(running, None), Outcome::Running);
        }
        for skipped in ["cancelled", "skipped", "neutral", "stale"] {
            assert_eq!(Outcome::of("completed", Some(skipped)), Outcome::Skipped);
        }
    }

    #[test]
    fn sums_the_newest_commit() {
        let a = "a1b2c3d4e5f6";
        let runs = vec![
            run(a, "completed", Some("success")),
            run(a, "completed", Some("failure")),
            run(a, "in_progress", None),
            run("old", "completed", Some("failure")),
        ];
        let sum = Summary::of(&runs).expect("a sum");
        assert_eq!(sum.outcome, Outcome::Failed);
        assert_eq!((sum.passed, sum.failed, sum.running), (1, 1, 1));
        let now = Timestamp::parse("2026-11-29T10:04:42Z").expect("time");
        assert_eq!(
            sum.tooltip(now),
            "Actions: 1 passed, 1 failed, 1 running on a1b2c3d · 3 min ago"
        );
        let running = Summary::of(&runs[2..3]).expect("a sum");
        assert_eq!(running.outcome, Outcome::Running);
        let passed = Summary::of(&[
            run(a, "completed", Some("success")),
            run("b", "completed", Some("failure")),
        ])
        .expect("a sum");
        assert_eq!(passed.outcome, Outcome::Passed);
        assert_eq!(Summary::of(&[]), None);
        assert_eq!(Summary::of(&[run(a, "completed", Some("skipped"))]), None);
    }
}
