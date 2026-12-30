//! Pull requests through the REST client, against `glint_github::fake`, never the real GitHub.

use std::path::{Path, PathBuf};

use crate::common::{TOKEN, client, repo};
use glint_github::fake::{Reply, Server, answers};
use glint_github::{
    CreateError, Error, MergeError, MergeMethod, NewPullRequest, PullRequest, PullState,
};

const BRANCH: &str = "glint/fix-the-caret-blink";

fn new_pull(draft: bool) -> NewPullRequest {
    NewPullRequest {
        title: "Keep the caret solid while typing".into(),
        body: "- Keep the caret solid while typing\n".into(),
        head: BRANCH.into(),
        base: "main".into(),
        draft,
    }
}

#[test]
fn creates_a_pull_request() {
    let server = Server::github();
    server.route(
        &format!("POST {}", answers::create_pull_path()),
        Reply::json(
            201,
            &answers::pull(42, BRANCH, "Keep the caret solid while typing", "open"),
        ),
    );
    let created = client(&server)
        .create_pull_request(&repo(), &new_pull(true))
        .expect("created");
    assert_eq!(created.number, 42);
    assert_eq!(created.html_url, "https://github.com/glinthq/glint/pull/42");
    assert_eq!(created.title, "Keep the caret solid while typing");

    let posts = server.requests_to("POST", &answers::create_pull_path());
    assert_eq!(posts.len(), 1);
    let body = posts[0].json().expect("a JSON body");
    assert_eq!(body["title"], "Keep the caret solid while typing");
    assert_eq!(body["body"], "- Keep the caret solid while typing\n");
    assert_eq!(body["head"], BRANCH);
    assert_eq!(body["base"], "main");
    assert_eq!(body["draft"], true);
    assert_eq!(
        posts[0].header("authorization"),
        Some(format!("Bearer {TOKEN}").as_str())
    );

    // Not a draft: the field says so too.
    client(&server)
        .create_pull_request(&repo(), &new_pull(false))
        .expect("created");
    let posts = server.requests_to("POST", &answers::create_pull_path());
    assert_eq!(posts[1].json().expect("a JSON body")["draft"], false);
}

/// The newest pull request of the branch, its state, and the commit and the branch it would merge.
#[test]
fn finds_the_branch_pull_request_and_its_state() {
    let server = Server::github();
    let client = client(&server);
    let path = answers::branch_pulls_path(BRANCH);
    // GitHub asks for `head=<owner>:<branch>` and every state.
    let decoded = path.replace("%3A", ":").replace("%2F", "/");
    assert!(
        decoded.contains(&format!("head={}:{BRANCH}&", answers::OWNER)),
        "{path}"
    );
    assert!(decoded.contains("state=all"), "{path}");

    let old = answers::pull(17, BRANCH, "The old one", "closed");
    let pushed = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c";
    let rows = [
        // The state GitHub's answer says, the head it names, and what is read of them.
        ("open", answers::HEAD_SHA, PullState::Open),
        ("open", pushed, PullState::Open),
        ("draft", answers::HEAD_SHA, PullState::Draft),
        ("merged", answers::HEAD_SHA, PullState::Merged),
        ("closed", answers::HEAD_SHA, PullState::Closed),
    ];
    for (state, head, expected) in rows {
        let new = answers::pull_at(42, BRANCH, "The new one", state, head);
        server.route(&path, Reply::json(200, &format!("[{new},{old}]")));
        assert_eq!(
            client.branch_pull_request(&repo(), BRANCH),
            Ok(Some(PullRequest {
                number: 42,
                title: "The new one".into(),
                state: expected,
                html_url: "https://github.com/glinthq/glint/pull/42".into(),
                head_sha: head.into(),
                base: "main".into(),
            })),
            "{state}"
        );
    }

    server.route(&path, Reply::json(200, "[]"));
    assert_eq!(client.branch_pull_request(&repo(), BRANCH), Ok(None));
}

#[test]
fn refusals_keep_githubs_words() {
    let server = Server::github();
    let client = client(&server);
    let post = format!("POST {}", answers::create_pull_path());

    // GitHub's `message` and its first `errors[].message`.
    server.route(
        &post,
        Reply::json(
            422,
            r#"{"message":"Validation Failed","errors":[{"resource":"PullRequest","code":"custom","message":"No commits between main and glint/fix-the-caret-blink"},{"resource":"PullRequest","code":"custom","message":"A second one"}],"documentation_url":"https://docs.github.com/rest/pulls/pulls#create-a-pull-request","status":"422"}"#,
        ),
    );
    let refused = client
        .create_pull_request(&repo(), &new_pull(false))
        .expect_err("refused");
    assert_eq!(
        refused.to_string(),
        "Validation Failed: No commits between main and glint/fix-the-caret-blink"
    );
    assert!(matches!(
        refused,
        CreateError::Api(Error::Refused { status: 422, .. })
    ));

    // A message alone.
    server.route(
        &post,
        Reply::json(
            422,
            r#"{"message":"Validation Failed","errors":[{"resource":"PullRequest","field":"base","code":"invalid"}]}"#,
        ),
    );
    let refused = client
        .create_pull_request(&repo(), &new_pull(false))
        .expect_err("refused");
    assert_eq!(refused.to_string(), "Validation Failed");

    // "A pull request already exists" is its own error.
    server.route(&post, Reply::json(422, answers::PULL_EXISTS));
    assert_eq!(
        client.create_pull_request(&repo(), &new_pull(false)),
        Err(CreateError::Exists)
    );

    // A token that may not write pull requests, and a repository the sign-in cannot see.
    server.route(&post, Reply::json(403, answers::NOT_ACCESSIBLE));
    assert_eq!(
        client.create_pull_request(&repo(), &new_pull(false)),
        Err(CreateError::Api(Error::CannotWrite))
    );
    server.route(&post, Reply::json(404, r#"{"message":"Not Found"}"#));
    assert_eq!(
        client.create_pull_request(&repo(), &new_pull(false)),
        Err(CreateError::Api(Error::NoAccess))
    );
}

/// GitHub's own places for a pull-request template, in any case of the name: `.github/`,
/// the root, then `docs/`.
#[test]
fn finds_the_pull_request_template() {
    let root = glint_platform::temp::run_dir("glint-github-template");
    std::fs::remove_dir_all(&root).ok();
    std::fs::create_dir_all(root.join("docs")).expect("docs");
    std::fs::create_dir_all(root.join(".github")).expect(".github");
    assert_eq!(glint_github::template(&root), None);
    std::fs::write(
        root.join("docs").join("pull_request_template.md"),
        "## What\n",
    )
    .expect("a template");
    assert_eq!(
        glint_github::template(&root),
        Some(Path::new("docs").join("pull_request_template.md"))
    );
    std::fs::write(root.join("PULL_REQUEST_TEMPLATE.md"), "## What\n").expect("a template");
    assert_eq!(
        glint_github::template(&root),
        Some(PathBuf::from("PULL_REQUEST_TEMPLATE.md"))
    );
    std::fs::write(
        root.join(".github").join("Pull_Request_Template.md"),
        "## What\n",
    )
    .expect("a template");
    assert_eq!(
        glint_github::template(&root),
        Some(Path::new(".github").join("Pull_Request_Template.md"))
    );
    // A folder of that name is no template.
    let other = glint_platform::temp::run_dir("glint-github-template-folder");
    std::fs::remove_dir_all(&other).ok();
    std::fs::create_dir_all(other.join(".github").join("pull_request_template.md"))
        .expect("a folder");
    assert_eq!(glint_github::template(&other), None);
    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&other).ok();
}

#[test]
fn merges_a_pull_request() {
    let server = Server::github();
    let client = client(&server);

    // One pull request's own read: whether GitHub can merge it.
    server.route(
        &answers::pull_path(42),
        Reply::json(
            200,
            &answers::pull_read(42, BRANCH, "Caret", "open", Some(true), "clean"),
        ),
    );
    let read = client.pull_request(&repo(), 42).expect("read");
    assert_eq!(read.pull.number, 42);
    assert_eq!(read.pull.state, PullState::Open);
    assert_eq!(read.pull.head_sha, answers::HEAD_SHA);
    assert_eq!(read.mergeable, Some(true));
    assert_eq!(read.mergeable_state, "clean");
    // A draft, while GitHub still works out whether it can be merged.
    server.route(
        &answers::pull_path(42),
        Reply::json(
            200,
            &answers::pull_read(42, BRANCH, "Caret", "draft", None, "draft"),
        ),
    );
    let read = client.pull_request(&repo(), 42).expect("read");
    assert_eq!(read.pull.state, PullState::Draft);
    assert_eq!(read.mergeable, None);
    assert_eq!(read.mergeable_state, "draft");
    // Conflicts with the base.
    server.route(
        &answers::pull_path(42),
        Reply::json(
            200,
            &answers::pull_read(42, BRANCH, "Caret", "open", Some(false), "dirty"),
        ),
    );
    let read = client.pull_request(&repo(), 42).expect("read");
    assert_eq!(read.mergeable, Some(false));
    assert_eq!(read.mergeable_state, "dirty");

    // The merge sends the method and the head commit whose checks passed, and gives the
    // merge commit.
    let merge = format!("PUT {}", answers::merge_path(42));
    server.route(&merge, Reply::json(200, answers::MERGED));
    for (method, word) in [
        (MergeMethod::Squash, "squash"),
        (MergeMethod::Merge, "merge"),
        (MergeMethod::Rebase, "rebase"),
    ] {
        let merged = client
            .merge_pull_request(&repo(), 42, method, answers::HEAD_SHA)
            .expect("merged");
        assert_eq!(merged, answers::MERGE_SHA);
        let puts = server.requests_to("PUT", &answers::merge_path(42));
        let body = puts.last().and_then(|put| put.json()).expect("a JSON body");
        assert_eq!(body["merge_method"], word);
        assert_eq!(body["sha"], answers::HEAD_SHA);
        assert_eq!(
            puts.last().and_then(|put| put.header("authorization")),
            Some(format!("Bearer {TOKEN}").as_str())
        );
    }

    // GitHub's 409: the head changed since its checks were read.
    server.route(&merge, Reply::json(409, answers::HEAD_CHANGED));
    assert_eq!(
        client.merge_pull_request(&repo(), 42, MergeMethod::Squash, answers::HEAD_SHA),
        Err(MergeError::HeadChanged)
    );
    // Other refusals keep GitHub's words.
    server.route(&merge, Reply::json(405, answers::NOT_MERGEABLE));
    let refused = client
        .merge_pull_request(&repo(), 42, MergeMethod::Squash, answers::HEAD_SHA)
        .expect_err("refused");
    assert_eq!(refused.to_string(), "Pull Request is not mergeable");
    assert!(matches!(
        refused,
        MergeError::Api(Error::Refused { status: 405, .. })
    ));
    server.route(
        &merge,
        Reply::json(
            405,
            r#"{"message":"Merge commits are not allowed on this repository.","status":"405"}"#,
        ),
    );
    assert_eq!(
        client
            .merge_pull_request(&repo(), 42, MergeMethod::Merge, answers::HEAD_SHA)
            .expect_err("refused")
            .to_string(),
        "Merge commits are not allowed on this repository."
    );
    // A token that may not write pull requests.
    server.route(&merge, Reply::json(403, answers::NOT_ACCESSIBLE));
    assert_eq!(
        client.merge_pull_request(&repo(), 42, MergeMethod::Squash, answers::HEAD_SHA),
        Err(MergeError::Api(Error::CannotWrite))
    );
}

#[test]
fn the_repository_says_how_it_merges() {
    let server = Server::github();
    let client = client(&server);
    // The stand-in allows all three, listed in GitHub's order.
    let repository = client.repository(&repo()).expect("read");
    assert_eq!(
        repository.merge_methods(),
        [MergeMethod::Merge, MergeMethod::Squash, MergeMethod::Rebase]
    );

    // A repository that allows only squashing and rebasing.
    let mut value: serde_json::Value = serde_json::from_str(answers::REPOSITORY).expect("JSON");
    value["allow_merge_commit"] = false.into();
    server.route(
        &answers::repository_path(),
        Reply::json(200, &value.to_string()),
    );
    assert_eq!(
        client.repository(&repo()).expect("read").merge_methods(),
        [MergeMethod::Squash, MergeMethod::Rebase]
    );

    // GitHub leaves the fields out for a sign-in that cannot see the settings: every
    // method is offered, and GitHub says no to one it does not allow.
    for field in [
        "allow_merge_commit",
        "allow_squash_merge",
        "allow_rebase_merge",
    ] {
        value.as_object_mut().expect("an object").remove(field);
    }
    server.route(
        &answers::repository_path(),
        Reply::json(200, &value.to_string()),
    );
    assert_eq!(
        client.repository(&repo()).expect("read").merge_methods(),
        [MergeMethod::Merge, MergeMethod::Squash, MergeMethod::Rebase]
    );

    // GitHub's words, and the setting's values.
    assert_eq!(MergeMethod::Merge.words(), "Create a merge commit");
    assert_eq!(MergeMethod::Squash.words(), "Squash and merge");
    assert_eq!(MergeMethod::Rebase.words(), "Rebase and merge");
    for method in MergeMethod::ALL {
        assert_eq!(MergeMethod::from_setting(method.setting()), Some(method));
    }
    assert_eq!(MergeMethod::Squash.setting(), "squash");
    assert_eq!(MergeMethod::from_setting("fast-forward"), None);
}
