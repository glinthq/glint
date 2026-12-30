//! A commit's checks through the REST client, against `glint_github::fake`, never the real GitHub.

use crate::common::{TOKEN, client, repo};
use glint_github::fake::{Reply, Server, answers};
use glint_github::{
    Check, CheckSource, CheckState, Checks, Error, FailedStep, Outcome, Sum, failed_steps,
};

/// The stand-in with the commit's check runs and statuses of `answers`.
fn with_checks() -> Server {
    let server = Server::github();
    server.route(
        &answers::check_runs_path(answers::HEAD_SHA),
        Reply::json(200, answers::CHECK_RUNS),
    );
    server.route(
        &answers::status_path(answers::HEAD_SHA),
        Reply::json(200, answers::STATUSES),
    );
    server
}

fn names(checks: &Checks) -> Vec<&str> {
    checks
        .checks
        .iter()
        .map(|check| check.name.as_str())
        .collect()
}

fn states(checks: &Checks) -> Vec<CheckState> {
    checks.checks.iter().map(|check| check.state).collect()
}

#[test]
fn a_commit_has_checks_and_statuses() {
    let server = with_checks();
    let checks = client(&server)
        .checks(&repo(), answers::HEAD_SHA)
        .expect("the checks");
    assert_eq!(checks.sha, answers::HEAD_SHA);
    assert!(!checks.actions_only);
    assert!(!checks.no_statuses);
    // The check runs in GitHub's order, then the statuses.
    assert_eq!(
        names(&checks),
        [
            "fmt + clippy",
            "test (macos-latest)",
            "test (ubuntu-latest)",
            "test (windows-latest)",
            "Lint",
            "ci/docs",
            "deploy/preview",
        ]
    );
    use CheckState::*;
    assert_eq!(
        states(&checks),
        [Passed, Failed, Passed, Cancelled, Failed, Passed, Failed]
    );

    // An Actions check names its run and its job, from `details_url`.
    let macos = &checks.checks[1];
    assert_eq!(
        macos.source,
        CheckSource::Actions {
            run: answers::RUN,
            job: answers::FAILED_JOB
        }
    );
    assert_eq!(
        macos.url,
        "https://github.com/glinthq/glint/actions/runs/9001/job/70002"
    );

    // Another app's check: its output's title and summary, its page (`details_url`).
    let lint = &checks.checks[4];
    let CheckSource::App { title, summary } = &lint.source else {
        panic!("Lint is another app's check: {:?}", lint.source);
    };
    assert_eq!(title, "35 lines are too long");
    assert!(
        summary.starts_with("crates/glint-tools/src/agent/checks.rs:11: line 1 is longer"),
        "{summary}"
    );
    assert_eq!(summary.lines().count(), 35);
    assert_eq!(lint.url, "https://lint.example.com/glinthq/glint/runs/5");

    // A status: its context, its description, its `target_url`.
    let preview = &checks.checks[6];
    assert_eq!(
        preview.source,
        CheckSource::Status {
            description: "The preview could not be deployed".into()
        }
    );
    assert_eq!(preview.url, "https://preview.example.com/deploys/77");

    // Both asked with the sign-in, the check runs 100 to a page.
    let runs = server.requests_to("GET", &answers::check_runs_path(answers::HEAD_SHA));
    assert_eq!(runs.len(), 1);
    assert!(
        runs[0].path.contains("per_page=100"),
        "asked at {}",
        runs[0].path
    );
    assert_eq!(
        runs[0].header("authorization"),
        Some(format!("Bearer {TOKEN}").as_str())
    );
    let statuses = server.requests_to("GET", &answers::status_path(answers::HEAD_SHA));
    assert_eq!(statuses.len(), 1);

    // Every page: 100 check runs on the first, two on the second. A check run without
    // `details_url` has its `html_url` for a page.
    let run = |id: u64| {
        serde_json::json!({
            "id": id,
            "name": format!("shard {id}"),
            "head_sha": answers::HEAD_SHA,
            "html_url": format!("https://github.com/glinthq/glint/runs/{id}"),
            "details_url": null,
            "status": "completed",
            "conclusion": "success",
            "output": {"title": null, "summary": null},
            "app": {"slug": "shard-bot"},
        })
    };
    let page = |ids: std::ops::Range<u64>| {
        let runs: Vec<serde_json::Value> = ids.map(run).collect();
        serde_json::json!({"total_count": 102, "check_runs": runs}).to_string()
    };
    let first = answers::check_runs_path(answers::HEAD_SHA);
    server.route(&first, Reply::json(200, &page(0..100)));
    server.route(
        &format!("{first}&page=2"),
        Reply::json(200, &page(100..102)),
    );
    let paged = client(&server)
        .checks(&repo(), answers::HEAD_SHA)
        .expect("the checks");
    // 102 check runs and the two statuses.
    assert_eq!(paged.checks.len(), 104);
    assert_eq!(paged.checks[101].name, "shard 101");
    assert_eq!(
        paged.checks[101].url,
        "https://github.com/glinthq/glint/runs/101"
    );
    assert_eq!(
        paged.checks[101].source,
        CheckSource::App {
            title: String::new(),
            summary: String::new()
        }
    );
}

fn of(states: &[CheckState]) -> Checks {
    Checks {
        sha: answers::HEAD_SHA.into(),
        checks: states
            .iter()
            .enumerate()
            .map(|(i, state)| Check {
                name: format!("check {i}"),
                state: *state,
                url: String::new(),
                source: CheckSource::Status {
                    description: String::new(),
                },
            })
            .collect(),
        actions_only: false,
        no_statuses: false,
    }
}

#[test]
fn checks_sum_as_the_merge_box_counts_them() {
    use CheckState::*;
    // A check run's status and conclusion.
    for (status, conclusion, state) in [
        ("completed", Some("failure"), Failed),
        ("completed", Some("timed_out"), Failed),
        ("completed", Some("action_required"), Failed),
        ("completed", Some("startup_failure"), Failed),
        ("queued", None, Running),
        ("in_progress", None, Running),
        ("waiting", None, Running),
        ("requested", None, Running),
        ("pending", None, Running),
        ("completed", Some("cancelled"), Cancelled),
        ("completed", Some("stale"), Cancelled),
        ("completed", Some("success"), Passed),
        ("completed", Some("neutral"), Passed),
        ("completed", Some("skipped"), Skipped),
    ] {
        assert_eq!(
            CheckState::of_run(status, conclusion),
            state,
            "{status} {conclusion:?}"
        );
    }
    // A status's state.
    for (status, state) in [
        ("error", Failed),
        ("failure", Failed),
        ("pending", Running),
        ("success", Passed),
    ] {
        assert_eq!(CheckState::of_status(status), state, "{status}");
    }

    // Failed, then running, then cancelled, then passed; none without checks.
    assert_eq!(
        of(&[Passed, Skipped, Cancelled, Running, Failed]).sum(),
        Some(Sum::Failed)
    );
    assert_eq!(
        of(&[Passed, Skipped, Cancelled, Running]).sum(),
        Some(Sum::Running)
    );
    assert_eq!(
        of(&[Passed, Skipped, Cancelled]).sum(),
        Some(Sum::Cancelled)
    );
    assert_eq!(of(&[Passed, Skipped]).sum(), Some(Sum::Passed));
    assert_eq!(of(&[Skipped]).sum(), Some(Sum::Passed));
    assert_eq!(of(&[]).sum(), None);

    // Statuses count as check runs do: a failed status over passed check runs, a pending
    // one over passed ones.
    let server = Server::github();
    let passed = r#"{"total_count":1,"check_runs":[{"id":1,"name":"build","status":"completed","conclusion":"success","html_url":"https://github.com/glinthq/glint/runs/1","app":{"slug":"github-actions"},"details_url":"https://github.com/glinthq/glint/actions/runs/9001/job/1"}]}"#;
    server.route(
        &answers::check_runs_path(answers::HEAD_SHA),
        Reply::json(200, passed),
    );
    let status = |state: &str| {
        serde_json::json!({
            "state": state,
            "statuses": [{"state": state, "context": "ci/docs", "description": "Docs", "target_url": "https://docs-ci.example.com/builds/12"}],
            "sha": answers::HEAD_SHA,
            "total_count": 1,
        })
        .to_string()
    };
    for (state, sum) in [
        ("failure", Sum::Failed),
        ("error", Sum::Failed),
        ("pending", Sum::Running),
        ("success", Sum::Passed),
    ] {
        server.route(
            &answers::status_path(answers::HEAD_SHA),
            Reply::json(200, &status(state)),
        );
        let checks = client(&server)
            .checks(&repo(), answers::HEAD_SHA)
            .expect("the checks");
        assert_eq!(checks.sum(), Some(sum), "a status that is {state}");
    }

    // The words: the counts in the sum's order, skipped after passed, and the failed ones.
    let server = with_checks();
    let checks = client(&server)
        .checks(&repo(), answers::HEAD_SHA)
        .expect("the checks");
    assert_eq!(checks.sum(), Some(Sum::Failed));
    assert_eq!(
        checks.line(),
        "Checks on a1b2c3d: 3 failed, 1 cancelled, 3 passed"
    );
    assert_eq!(
        checks.failed_line().as_deref(),
        Some("Failed: test (macos-latest), Lint, deploy/preview")
    );
    assert_eq!(
        of(&[Running, Running, Passed, Skipped]).line(),
        "Checks on a1b2c3d: 2 running, 1 passed, 1 skipped"
    );
    assert_eq!(of(&[Passed]).failed_line(), None);
    assert_eq!(of(&[]).line(), "No checks ran on a1b2c3d.");
    assert!(checks.token_lines().is_empty());

    // The sum is drawn with the Actions tool's icons: cancelled as a slashed circle.
    assert_eq!(Sum::Failed.outcome(), Outcome::Failed);
    assert_eq!(Sum::Running.outcome(), Outcome::Running);
    assert_eq!(Sum::Cancelled.outcome(), Outcome::Skipped);
    assert_eq!(Sum::Passed.outcome(), Outcome::Passed);
}

#[test]
fn a_fine_grained_token_sees_the_actions_jobs() {
    let server = Server::github();
    // GitHub refuses a fine-grained token both the check runs and, without "Commit
    // statuses: Read", the statuses.
    server.route(
        &answers::check_runs_path(answers::HEAD_SHA),
        Reply::json(403, answers::NOT_ACCESSIBLE),
    );
    server.route(
        &answers::status_path(answers::HEAD_SHA),
        Reply::json(403, answers::NOT_ACCESSIBLE),
    );
    // The commit's Actions runs (the stand-in gives runs of other commits too) and their
    // jobs stand for the check runs.
    server.route(
        &answers::commit_runs_path(answers::HEAD_SHA),
        Reply::json(200, answers::BRANCH_RUNS),
    );
    server.route(
        &answers::jobs_path(9002),
        Reply::json(
            200,
            r#"{"total_count":1,"jobs":[{"id":71001,"run_id":9002,"name":"build site","status":"completed","conclusion":"success","html_url":"https://github.com/glinthq/glint/actions/runs/9002/job/71001","steps":[]}]}"#,
        ),
    );
    let checks = client(&server)
        .checks(&repo(), answers::HEAD_SHA)
        .expect("the checks");
    assert!(checks.actions_only);
    assert!(checks.no_statuses);
    assert_eq!(
        names(&checks),
        [
            "fmt + clippy",
            "test (macos-latest)",
            "test (ubuntu-latest)",
            "test (windows-latest)",
            "build site",
        ]
    );
    use CheckState::*;
    assert_eq!(states(&checks), [Passed, Failed, Passed, Cancelled, Passed]);
    assert_eq!(
        checks.checks[1].source,
        CheckSource::Actions {
            run: answers::RUN,
            job: answers::FAILED_JOB
        }
    );
    assert_eq!(
        checks.checks[1].url,
        "https://github.com/glinthq/glint/actions/runs/9001/job/70002"
    );
    assert_eq!(checks.sum(), Some(Sum::Failed));
    assert_eq!(
        checks.token_lines(),
        [
            "Only GitHub Actions: this token cannot read other apps' checks.",
            "This token cannot read commit statuses.",
        ]
    );
    // Only the runs of this commit were asked for their jobs.
    assert_eq!(
        server.requests_to("GET", &answers::jobs_path(9003)).len(),
        0
    );

    // Statuses refused alone: the check runs stay, and the answer says what is missing.
    server.route(
        &answers::check_runs_path(answers::HEAD_SHA),
        Reply::json(200, answers::CHECK_RUNS),
    );
    let checks = client(&server)
        .checks(&repo(), answers::HEAD_SHA)
        .expect("the checks");
    assert!(!checks.actions_only);
    assert!(checks.no_statuses);
    assert_eq!(checks.checks.len(), 5);
    assert_eq!(
        checks.token_lines(),
        ["This token cannot read commit statuses."]
    );

    // Any other refusal is the read's error.
    server.route(
        &answers::check_runs_path(answers::HEAD_SHA),
        Reply::json(404, r#"{"message":"Not Found"}"#),
    );
    assert_eq!(
        client(&server).checks(&repo(), answers::HEAD_SHA),
        Err(Error::NoAccess)
    );
}

/// What Fix CI sends of an Actions job: the end of each failed step of its log, without the
/// moments, and nothing while the job still runs.
#[test]
fn a_failed_job_gives_the_end_of_its_failed_steps() {
    let server = Server::github();
    let failures = client(&server)
        .job_failures(&repo(), answers::FAILED_JOB, 5)
        .expect("the log")
        .expect("a finished job");
    // The log's moments are to the second, so the two lines written in the second the step ended
    // are still its own.
    assert_eq!(
        failures,
        [FailedStep {
            name: "Run cargo test --workspace".into(),
            lines: vec![
                "assertion `left == right` failed".into(),
                "test result: FAILED. 6 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.41s".into(),
                "##[error]Process completed with exit code 101.".into(),
                "Post job cleanup.".into(),
                "[command]/usr/bin/git version".into(),
            ],
        }]
    );
    // The same from the log and the steps alone; fewer lines than asked are all there is.
    let jobs: serde_json::Value = serde_json::from_str(answers::JOBS).expect("JSON");
    let steps: Vec<glint_github::Step> =
        serde_json::from_value(jobs["jobs"][1]["steps"].clone()).expect("the steps");
    let all = failed_steps(answers::LOG, &steps, 1000);
    assert_eq!(all.len(), 1);
    assert_eq!(
        all[0].lines.first().map(String::as_str),
        Some("Run cargo test --workspace")
    );
    assert_eq!(all[0].lines.len(), 16);

    // A job that still runs has no log yet.
    let running = r#"{"id":70009,"run_id":9001,"name":"test (linux-arm)","status":"in_progress","conclusion":null,"html_url":"https://github.com/glinthq/glint/actions/runs/9001/job/70009","steps":[]}"#;
    server.route(&answers::job_path(70009), Reply::json(200, running));
    assert_eq!(client(&server).job_failures(&repo(), 70009, 100), Ok(None));
    assert!(
        server
            .requests_to("GET", &answers::log_path(70009))
            .is_empty()
    );
}
