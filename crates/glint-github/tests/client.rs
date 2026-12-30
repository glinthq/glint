//! The REST client against `glint_github::fake`, never the real GitHub.

use crate::common::{TOKEN, client, repo};
use glint_github::fake::{Reply, Request, Server, answers};
use glint_github::{
    API_VERSION, BRANCH_RUNS, Client, Dispatched, Error, Outcome, Timestamp, WORKFLOW_RUNS,
    WorkflowId,
};

#[test]
fn lists_runs_workflows_and_jobs() {
    let server = Server::github();
    let client = client(&server);
    let repo = repo();

    assert_eq!(client.user().expect("the user").login, "octocat");

    // The branch's runs, newest first, with what a row shows.
    let runs = client
        .branch_runs(&repo, answers::BRANCH, BRANCH_RUNS)
        .expect("the branch's runs");
    assert_eq!(runs.len(), 4);
    let newest = &runs[0];
    assert_eq!(newest.id, answers::RUN);
    assert_eq!(newest.name.as_deref(), Some("CI"));
    assert_eq!(
        newest.display_title,
        "Language servers: references and rename"
    );
    assert_eq!(newest.run_number, 412);
    assert_eq!(newest.head_sha, answers::HEAD_SHA);
    assert_eq!(newest.outcome(), Outcome::Failed);
    assert_eq!(newest.seconds(Timestamp(0)), Some(102));
    assert_eq!(
        newest.html_url,
        "https://github.com/glinthq/glint/actions/runs/9001"
    );
    let outcomes: Vec<Outcome> = runs.iter().map(|r| r.outcome()).collect();
    assert_eq!(
        outcomes,
        vec![
            Outcome::Failed,
            Outcome::Passed,
            Outcome::Passed,
            Outcome::Skipped
        ]
    );

    // The workflows, and one workflow's runs.
    let workflows = client.workflows(&repo).expect("the workflows");
    let names: Vec<&str> = workflows.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(names, vec!["CI", "Release", "Site"]);
    assert_eq!(workflows[0].id, answers::CI);
    assert_eq!(workflows[0].path, ".github/workflows/ci.yml");
    let ci_runs = client
        .workflow_runs(&repo, answers::CI, WORKFLOW_RUNS)
        .expect("CI's runs");
    let numbers: Vec<u64> = ci_runs.iter().map(|r| r.run_number).collect();
    assert_eq!(numbers, vec![412, 411, 410, 409]);
    assert_eq!(ci_runs[3].head_branch.as_deref(), Some("spec/012"));

    // A run's jobs, each with its steps.
    let jobs = client.jobs(&repo, answers::RUN).expect("the run's jobs");
    let jobs_seen: Vec<(&str, Outcome)> = jobs
        .iter()
        .map(|j| (j.name.as_str(), j.outcome()))
        .collect();
    assert_eq!(
        jobs_seen,
        vec![
            ("fmt + clippy", Outcome::Passed),
            ("test (macos-latest)", Outcome::Failed),
            ("test (ubuntu-latest)", Outcome::Passed),
            ("test (windows-latest)", Outcome::Skipped),
        ]
    );
    let failed = &jobs[1];
    assert_eq!(failed.id, answers::FAILED_JOB);
    assert_eq!(failed.seconds(), Some(95));
    let steps: Vec<(&str, Outcome, Option<i64>)> = failed
        .steps
        .iter()
        .map(|s| (s.name.as_str(), s.outcome(), s.seconds()))
        .collect();
    assert_eq!(
        steps,
        vec![
            ("Set up job", Outcome::Passed, Some(2)),
            ("Run actions/checkout@v4", Outcome::Passed, Some(2)),
            ("Cache cargo", Outcome::Passed, Some(6)),
            ("Run cargo test --workspace", Outcome::Failed, Some(83)),
            ("Upload screenshots", Outcome::Skipped, Some(0)),
            ("Post Run actions/checkout@v4", Outcome::Passed, Some(1)),
            ("Complete job", Outcome::Passed, Some(1)),
        ]
    );
    // A step that never ran has no times.
    assert_eq!(jobs[3].steps[4].seconds(), None);

    // A detached HEAD asks for its commit's runs.
    server.route(
        &answers::commit_runs_path(answers::HEAD_SHA),
        Reply::json(200, answers::BRANCH_RUNS),
    );
    let by_commit = client
        .commit_runs(&repo, answers::HEAD_SHA, BRANCH_RUNS)
        .expect("the commit's runs");
    assert_eq!(by_commit.len(), 4);

    // A branch with no runs.
    server.route(
        &answers::branch_runs_path("empty"),
        Reply::json(200, answers::NO_RUNS),
    );
    assert_eq!(
        client.branch_runs(&repo, "empty", BRANCH_RUNS),
        Ok(Vec::new())
    );

    // The paths asked, in order.
    let paths: Vec<String> = server.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(
        paths,
        vec![
            "/user".to_string(),
            answers::branch_runs_path("main"),
            answers::workflows_path(),
            answers::workflow_runs_path(answers::CI),
            answers::jobs_path(answers::RUN),
            answers::commit_runs_path(answers::HEAD_SHA),
            answers::branch_runs_path("empty"),
        ]
    );
}

#[test]
fn the_token_goes_only_to_the_api() {
    // The API and, on a host of its own, the storage a log's redirect points to.
    let api = Server::github();
    let storage = Server::start();
    let stored = format!("{}/blobs/70002.txt?sig=abc", storage.url());
    api.route(
        &answers::log_path(answers::FAILED_JOB),
        Reply::redirect(&stored),
    );
    storage.route("/blobs/70002.txt", Reply::text(200, answers::LOG));

    let client = client(&api);
    let repo = repo();
    client.user().expect("the user");
    client
        .branch_runs(&repo, answers::BRANCH, BRANCH_RUNS)
        .expect("the runs");
    let log = client
        .job_log(&repo, answers::FAILED_JOB)
        .expect("the log, through the redirect");
    assert!(log.contains("Run cargo test --workspace"), "{log}");

    // Every request to the API carries the token and the API version.
    let to_api = api.requests();
    assert_eq!(to_api.len(), 3);
    for request in &to_api {
        assert_eq!(
            request.header("authorization"),
            Some(format!("Bearer {TOKEN}").as_str()),
            "{}",
            request.path
        );
        assert_eq!(request.header("x-github-api-version"), Some(API_VERSION));
        assert!(!request.path.contains(TOKEN));
        assert!(
            request
                .header("user-agent")
                .is_some_and(|ua| ua.starts_with("Glint/"))
        );
    }

    // The storage host gets the signed address and no token at all.
    let to_storage = storage.requests();
    assert_eq!(to_storage.len(), 1);
    assert_eq!(to_storage[0].path, "/blobs/70002.txt?sig=abc");
    assert_eq!(to_storage[0].header("authorization"), None);
    assert!(
        to_storage[0]
            .headers
            .iter()
            .all(|(_, value)| !value.contains(TOKEN)),
        "{:?}",
        to_storage[0].headers
    );
}

/// An answer that did not change is asked for with its ETag and costs nothing of the hourly limit.
/// A changed one takes the place of the kept one.
#[test]
fn unchanged_answers_use_the_etag() {
    let server = Server::github();
    let client = client(&server);
    let repo = repo();
    let runs = answers::branch_runs_path(answers::BRANCH);
    let check_runs = answers::check_runs_path(answers::HEAD_SHA);
    let statuses = answers::status_path(answers::HEAD_SHA);
    let pulls = answers::branch_pulls_path("caret");
    let pull = format!("[{}]", answers::pull(42, "caret", "Caret", "open"));
    for (path, body, tag) in [
        (&runs, answers::BRANCH_RUNS, "runs-1"),
        (&check_runs, answers::CHECK_RUNS, "check-runs-1"),
        (&statuses, answers::STATUSES, "statuses-1"),
        (&pulls, &pull, "pulls-1"),
    ] {
        server.route(path, Reply::json(200, body).header("ETag", tag));
    }
    let sent = |path: &str| -> Vec<String> {
        let tag = |r: &Request| r.header("if-none-match").unwrap_or("none").to_string();
        server.requests_to("GET", path).iter().map(tag).collect()
    };

    let ask_runs = || client.branch_runs(&repo, answers::BRANCH, BRANCH_RUNS);
    let ask_checks = || client.checks(&repo, answers::HEAD_SHA);
    let ask_pull = || client.branch_pull_request(&repo, "caret");
    // The second answer is a 304 without a body: the kept one comes back.
    assert_eq!(ask_runs().expect("the runs"), ask_runs().expect("again"));
    assert_eq!(sent(&runs), ["none", "runs-1"]);
    assert_eq!(ask_checks().expect("checks"), ask_checks().expect("again"));
    assert_eq!(sent(&check_runs), ["none", "check-runs-1"]);
    assert_eq!(sent(&statuses), ["none", "statuses-1"]);
    assert_eq!(ask_pull().expect("the pull"), ask_pull().expect("again"));
    assert_eq!(sent(&pulls), ["none", "pulls-1"]);

    let changed = Reply::json(200, answers::NO_RUNS).header("ETag", "runs-2");
    server.route(&runs, changed);
    assert_eq!(ask_runs(), Ok(Vec::new()));
    assert_eq!(ask_runs(), Ok(Vec::new()));
    assert_eq!(sent(&runs), ["none", "runs-1", "runs-1", "runs-2"]);
}

/// Every refusal of a read and of a write is told apart, with words a person can act on.
#[test]
fn errors_in_their_kinds() {
    let server = Server::start();
    let client = client(&server);
    let repo = repo();
    let rerun = |client: &Client| client.rerun(&repo, answers::RUN);
    let refused = |status: u16, message: &str| Error::Refused {
        status,
        message: message.into(),
    };
    let until = Timestamp(1_795_950_300);
    let limited = |status: u16| {
        Reply::json(
            status,
            r#"{"message":"API rate limit exceeded for user ID 1042."}"#,
        )
        .header("x-ratelimit-limit", "5000")
        .header("x-ratelimit-remaining", "0")
        .header("x-ratelimit-reset", "1795950300")
    };
    let clock = glint_github::clock(until);
    let digits = clock.split(':').map(|part| part.parse::<u8>().ok());
    let digits: Vec<_> = digits.collect();
    assert!(matches!(digits[..], [Some(0..24), Some(0..60)]), "{clock}");
    let limit = format!("GitHub's limit is reached until {clock}");
    let signed_out = "GitHub refused the saved sign-in. Sign in again.";
    let no_log = "GitHub has no log for this job any more (logs are kept for a limited time)";
    let bad = r#"{"message":"Bad credentials","status":"401"}"#;
    let gone = r#"{"message":"Not Found"}"#;
    let old_attempt = "Only jobs from the current attempt can be re-run";
    let wrong_value =
        "Provided value 'nightly' for input 'channel' not in the list of allowed values";
    let message = |text: &str| serde_json::json!({ "message": text }).to_string();

    let rows = [
        // A read.
        ("user", Reply::json(401, bad), Error::SignedOut, signed_out),
        (
            // GitHub's answer for a repository this sign-in cannot see.
            "runs",
            Reply::json(404, gone),
            Error::NoAccess,
            "This sign-in cannot see glinthq/glint",
        ),
        ("runs", limited(403), Error::Limited { until }, &limit),
        (
            // A 403 with requests left is not the limit.
            "runs",
            Reply::json(
                403,
                &message("Resource protected by organization SAML enforcement."),
            )
            .header("x-ratelimit-remaining", "4999"),
            refused(403, "Resource protected by organization SAML enforcement."),
            "Resource protected by organization SAML enforcement.",
        ),
        (
            "runs",
            Reply::text(500, "oops"),
            refused(500, "GitHub answered 500 (Internal Server Error)"),
            "GitHub answered 500 (Internal Server Error)",
        ),
        (
            // A renamed or transferred repository, asked for by its old name.
            "runs",
            Reply::json(301, &message("Moved Permanently")).header(
                "Location",
                "https://api.github.com/repositories/1/actions/runs",
            ),
            Error::Moved,
            "glinthq/glint has moved on GitHub: point the remote at its new address (git remote \
             set-url)",
        ),
        ("log", Reply::json(404, gone), Error::NoLog, no_log),
        ("log", Reply::json(410, gone), Error::NoLog, no_log),
        // A write.
        ("rerun", Reply::json(401, bad), Error::SignedOut, signed_out),
        (
            "rerun",
            Reply::json(403, answers::NOT_ACCESSIBLE),
            Error::CannotWrite,
            "This token can only read Actions",
        ),
        (
            "rerun",
            Reply::json(403, &message(old_attempt)),
            refused(403, old_attempt),
            old_attempt,
        ),
        ("rerun", limited(403), Error::Limited { until }, &limit),
        (
            // The sign-in listed the runs, so it sees the repository.
            "rerun",
            Reply::json(404, gone),
            Error::NotFound,
            "GitHub has no such run any more",
        ),
        (
            "cancel",
            Reply::json(
                409,
                &message("Cannot cancel a workflow run that is completed."),
            ),
            Error::Finished,
            "The run has already finished",
        ),
        (
            "dispatch",
            Reply::json(422, &message(wrong_value)),
            refused(422, wrong_value),
            wrong_value,
        ),
        (
            "rerun",
            Reply::text(502, "<html>bad gateway</html>"),
            refused(502, "GitHub answered 502 (Bad Gateway)"),
            "GitHub answered 502 (Bad Gateway)",
        ),
    ];
    let ask = |what: &str| match what {
        "user" => client.user().map(drop),
        "runs" => client
            .branch_runs(&repo, answers::BRANCH, BRANCH_RUNS)
            .map(drop),
        "log" => client.job_log(&repo, answers::FAILED_JOB).map(drop),
        "rerun" => rerun(&client),
        "cancel" => client.cancel(&repo, answers::RUN),
        _ => client
            .dispatch(&repo, &WorkflowId::Id(answers::RELEASE), "main", &[])
            .map(drop),
    };
    let route = |what: &str, reply: Reply| {
        let path = match what {
            "user" => "/user".to_string(),
            "runs" => answers::branch_runs_path(answers::BRANCH),
            "log" => answers::log_path(answers::FAILED_JOB),
            "dispatch" => format!("POST {}", answers::dispatch_path("102")),
            action => format!("POST {}", answers::run_action_path(answers::RUN, action)),
        };
        server.route(&path, reply);
    };
    for (what, reply, error, words) in rows {
        route(what, reply);
        assert_eq!(ask(what), Err(error.clone()), "{what}");
        assert_eq!(error.describe(&repo), words, "{what}");
    }

    // The secondary limit says how long to wait, not until when.
    route(
        "rerun",
        Reply::json(429, &message("You have exceeded a secondary rate limit."))
            .header("retry-after", "60"),
    );
    let before = Timestamp::now();
    let Err(Error::Limited { until }) = ask("rerun") else {
        panic!("the secondary limit is a limit");
    };
    let wait = before.seconds_until(until);
    assert!((59..=61).contains(&wait), "{wait}");

    // No answer at all.
    for what in ["user", "rerun"] {
        route(what, Reply::hang_up());
        let Err(Error::Network(why)) = ask(what) else {
            panic!("{what}: a closed connection is the network's");
        };
        assert!(!why.is_empty(), "{what}");
    }
}

/// A run with more than 100 jobs is read to its end, page by page.
#[test]
fn jobs_past_one_page_are_read() {
    let server = Server::github();
    let client = client(&server);
    let repo = repo();
    let job = |id: u64| {
        format!(
            r#"{{"id":{id},"run_id":9001,"name":"shard {id}","status":"completed","conclusion":"success","steps":[]}}"#
        )
    };
    let page = |ids: std::ops::Range<u64>| {
        let jobs: Vec<String> = ids.map(job).collect();
        format!(r#"{{"total_count":130,"jobs":[{}]}}"#, jobs.join(","))
    };
    server.route(
        &answers::jobs_path(answers::RUN),
        Reply::json(200, &page(0..100)),
    );
    server.route(
        &format!(
            "/repos/{}/{}/actions/runs/{}/jobs?per_page=100&page=2",
            answers::OWNER,
            answers::REPO,
            answers::RUN
        ),
        Reply::json(200, &page(100..130)),
    );
    let jobs = client.jobs(&repo, answers::RUN).expect("the jobs");
    assert_eq!(jobs.len(), 130);
    assert_eq!(jobs[129].name, "shard 129");
}

/// The writes, their paths, their bodies and their answers. Each is signed in, and none is
/// conditional.
#[test]
fn reruns_cancels_and_dispatches() {
    let server = Server::github();
    let client = client(&server);
    let repo = repo();
    // A run read first keeps its ETag; the writes about it must not use it.
    let run = answers::run_of(answers::BRANCH_RUNS, answers::RUN).expect("the run");
    let run_path = answers::run_path(answers::RUN);
    server.route(&run_path, Reply::json(200, &run).header("ETag", "run-1"));
    client.run(&repo, answers::RUN).expect("the run");

    client.rerun(&repo, answers::RUN).expect("a re-run (201)");
    client
        .rerun_failed_jobs(&repo, answers::RUN)
        .expect("a re-run of the failed jobs (201)");
    client.cancel(&repo, answers::RUN).expect("a cancel (202)");
    for action in ["rerun", "rerun-failed-jobs", "cancel"] {
        let sent = server.requests_to("POST", &answers::run_action_path(answers::RUN, action));
        assert_eq!(sent.len(), 1, "{action}");
        assert!(sent[0].body.is_empty(), "{action} has no body");
    }

    // A dispatch: the ref, every input as a string, and the run's details asked for.
    let inputs = [("version", "0.5.0"), ("dry_run", "false"), ("retries", "3")]
        .map(|(id, value)| (id.to_string(), value.to_string()));
    let dispatched = client
        .dispatch(&repo, &WorkflowId::Id(answers::RELEASE), "main", &inputs)
        .expect("a dispatch (200)");
    assert_eq!(
        dispatched,
        Dispatched {
            run: Some(answers::DISPATCHED_RUN),
            html_url: Some("https://github.com/glinthq/glint/actions/runs/9100".into()),
        }
    );
    let sent = server.requests_to("POST", &answers::dispatch_path("102"));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].header("content-type"), Some("application/json"));
    assert_eq!(
        sent[0].json(),
        Some(serde_json::json!({
            "ref": "main",
            "inputs": { "version": "0.5.0", "dry_run": "false", "retries": "3" },
            "return_run_details": true,
        }))
    );

    // An older answer: 204 and no body, so no run id. A workflow named by its file.
    let by_file = answers::dispatch_path("ci.yml");
    server.route(&format!("POST {by_file}"), Reply::json(204, ""));
    let dispatched = client
        .dispatch(&repo, &WorkflowId::File("ci.yml".into()), "feature/x", &[])
        .expect("a dispatch (204)");
    assert_eq!(dispatched, Dispatched::default());
    assert_eq!(
        server.requests_to("POST", &by_file)[0].json(),
        Some(serde_json::json!({ "ref": "feature/x", "return_run_details": true })),
        "no inputs, no inputs field"
    );

    // GitHub refusing the field itself: the request goes again without it.
    let by_id = answers::dispatch_path("101");
    let not_permitted =
        r#"{"message":"Invalid request.\n\n\"return_run_details\" is not a permitted key."}"#;
    server.route_in_turn(
        &format!("POST {by_id}"),
        vec![Reply::json(422, not_permitted), Reply::json(204, "")],
    );
    let dispatched = client
        .dispatch(&repo, &WorkflowId::Id(answers::CI), "main", &[])
        .expect("a dispatch without the details");
    assert_eq!(dispatched, Dispatched::default());
    let sent = server.requests_to("POST", &by_id);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].json(), Some(serde_json::json!({ "ref": "main" })));

    let requests = server.requests();
    let posts: Vec<&Request> = requests.iter().filter(|r| r.method == "POST").collect();
    assert_eq!(posts.len(), 7);
    let bearer = format!("Bearer {TOKEN}");
    for post in posts {
        let path = &post.path;
        assert_eq!(post.header("authorization"), Some(&*bearer), "{path}");
        assert_eq!(post.header("x-github-api-version"), Some(API_VERSION));
        assert_eq!(post.header("if-none-match"), None, "{path}");
        assert!(!path.contains(TOKEN));
    }
    // What was kept of the run is still good: the writes changed nothing kept.
    client.run(&repo, answers::RUN).expect("the run again");
    let reads = server.requests_to("GET", &run_path);
    assert_eq!(reads[1].header("if-none-match"), Some("run-1"));
}

/// The repository and the token's scopes.
#[test]
fn reads_the_repository_and_the_scopes() {
    let server = Server::github();
    let client = client(&server);
    let repo = repo();

    let repository = client.repository(&repo).expect("the repository");
    assert_eq!(repository.default_branch, "main");
    let role = repository.permissions.expect("the person's role");
    assert!(role.push && role.writes());
    assert!(!role.admin);

    // A fine-grained token: GitHub sends no X-OAuth-Scopes.
    let (user, scopes) = client.user_and_scopes().expect("the user");
    assert_eq!(user.login, "octocat");
    assert_eq!(scopes, None);

    // A classic token or the GitHub CLI's: the header lists them.
    server.route(
        "/user",
        Reply::json(200, answers::USER).header("X-OAuth-Scopes", "gist, read:org, repo"),
    );
    let (_, scopes) = client.user_and_scopes().expect("the user");
    assert_eq!(
        scopes,
        Some(vec!["gist".to_string(), "read:org".into(), "repo".into()])
    );
    // A token with no scopes at all says so with an empty header.
    server.route(
        "/user",
        Reply::json(200, answers::USER).header("X-OAuth-Scopes", ""),
    );
    assert_eq!(client.user_and_scopes().expect("the user").1, Some(vec![]));

    // A repository whose answer has no permissions.
    server.route(
        &answers::repository_path(),
        Reply::json(200, r#"{"default_branch":"trunk"}"#),
    );
    let repository = client.repository(&repo).expect("the repository");
    assert_eq!(repository.default_branch, "trunk");
    assert_eq!(repository.permissions, None);
}

/// One run with its attempt and who started it; the environments.
#[test]
fn reads_one_run_and_the_environments() {
    let server = Server::github();
    let client = client(&server);
    let repo = repo();

    let run = client.run(&repo, answers::RUN).expect("the run");
    assert_eq!(run.id, answers::RUN);
    assert_eq!(run.run_attempt, 1);
    assert_eq!(run.started_by(), Some("octocat"));

    // A re-run: the second attempt, started by someone else.
    let mut again: serde_json::Value = serde_json::from_str(
        &answers::run_of(answers::BRANCH_RUNS, answers::RUN).expect("the run"),
    )
    .expect("json");
    again["run_attempt"] = 2.into();
    again["status"] = "queued".into();
    again["triggering_actor"] = serde_json::json!({ "login": "hubot" });
    server.route(
        &answers::run_path(answers::RUN),
        Reply::json(200, &again.to_string()),
    );
    let run = client.run(&repo, answers::RUN).expect("the run");
    assert_eq!(run.run_attempt, 2);
    assert_eq!(run.started_by(), Some("hubot"));
    assert!(!run.finished());

    let environments = client.environments(&repo).expect("the environments");
    let names: Vec<&str> = environments.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["staging", "production"]);
    assert!(
        server
            .requests()
            .iter()
            .any(|r| r.path == answers::environments_path())
    );
}
