//! The pull request of a chat that works in a worktree, in the window: the agent writes its title
//! and description, Glint pushes the branch and opens it, shows its checks, has the agent fix the
//! ones that failed, and merges it once they pass.
//!
//! GitHub is `glint_github::fake`. The project's `origin` is a repository there, and what git
//! pushes goes to a bare repository of the test's own: nothing reaches the real one. The sentence of
//! each obstacle, the request with the failed checks and the count of Auto-fix's tries are tested
//! in `glint-agent-ui`, reading GitHub in `glint-github`.

#![cfg(unix)]

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use glint_agent::EntryKind;
use glint_agent::fake::{self, Step};
use glint_agent_ui::agent::{MergeWait, PULL_EVERY, PullPlace, PullRequestFields};
use glint_base::github::{self, GitHubEnv, Keychain, MemoryKeychain};
use glint_github::fake::{Reply, Server, answers};
use glint_github::{MergeMethod, Sum, Timestamp, Token};
use glint_tabs::chats::{RowAction, RowActionKind};
use glint_tabs::items::tools::ChangesItem;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Focusable as _, Modifiers, TestAppContext, point, px};
use serde_json::{Value, json};

use crate::app::{
    App, Chat, agent, commits, fails, git, removal_waits, replies, repository, writes,
};
use crate::common::{self, Project};

/// The address of the project's `origin`.
pub(super) const ORIGIN: &str = "https://github.com/glinthq/glint.git";

/// The page of its pull request #42, which is called [`TITLE`].
const PAGE: &str = "https://github.com/glinthq/glint/pull/42";
pub(super) const TITLE: &str = "Keep the caret solid";

/// The commit at the head of the pull request, and the one after it.
pub(super) const SHA: &str = answers::HEAD_SHA;
const NEXT: &str = "b2c3d4e5f60718293a4b5c6d7e8f9012345678a1";

/// What the place beside Merge offers, when nothing dims it.
pub(super) const OPEN: PullPlace = PullPlace::Open { dimmed: None };
pub(super) const VIEW: PullPlace = PullPlace::View { number: 42 };
const PUSH: PullPlace = PullPlace::Push {
    number: 42,
    dimmed: None,
};

/// The checks of a commit: `(name, status, conclusion)` of each. Another app than GitHub Actions
/// ran them.
type Checks = [(&'static str, &'static str, Option<&'static str>)];
const RUNNING: &Checks = &[("build", "in_progress", None)];
const FAILED: &Checks = &[("build", "completed", Some("failure"))];
const PASSED: &Checks = &[("build", "completed", Some("success"))];

/// A project with `src/lib.rs`.
fn project() -> Project {
    repository(&[("src/lib.rs", "pub fn a() {}\n")])
}

/// GitHub's repository, as it is told to an account that may not write to it.
fn read_only() -> String {
    let mut told: Value = serde_json::from_str(answers::REPOSITORY).expect("the repository");
    for permission in ["push", "maintain", "admin"] {
        told["permissions"][permission] = false.into();
    }
    told.to_string()
}

/// GitHub, and the repository that the project's pushes go to.
pub(super) struct Hub {
    server: Server,
    home: Project,
}

impl Hub {
    /// The project's `origin` is on GitHub, which has its `main`.
    pub(super) fn new(project: &Project) -> Self {
        let home = Project::new(&[("bin/README", "`gh` is looked for here alone")]);
        git(
            home.root(),
            &["init", "-q", "--bare", "-b", "main", "remote"],
        );
        let pushes = format!("url.{}.pushInsteadOf", home.path("remote").display());
        project.git(&["remote", "add", "origin", ORIGIN]);
        project.git(&["config", &pushes, ORIGIN]);
        project.git(&["push", "-q", "-u", "origin", "main"]);
        let server = Server::github();
        Self { server, home }
    }

    /// A window on the project, whose person is signed in to GitHub.
    pub(super) fn open<'a>(
        &self,
        project: &'a Project,
        settings: Value,
        cx: &'a mut TestAppContext,
    ) -> App<'a> {
        let env = GitHubEnv {
            api: self.server.url().to_owned(),
            path: Some(self.home.path("bin").into_os_string()),
            keychain: Keychain::Memory(MemoryKeychain::default()),
            state_file: None,
        };
        cx.update(|cx| github::install(env, cx));
        let mut app = App::open(project, settings, cx);
        app.sign_in();
        app
    }

    /// GitHub answers `request` so from now on.
    fn answers(&self, request: &str, status: u16, body: &str) {
        self.server.route(request, Reply::json(status, body));
    }

    /// The repository there, as git names it.
    pub(super) fn repository(&self) -> PathBuf {
        self.home.path("remote")
    }

    /// The commit that `branch` is on there, empty when it has no such branch.
    pub(super) fn tip(&self, branch: &str) -> String {
        let branch = format!("refs/heads/{branch}");
        git(
            &self.repository(),
            &["for-each-ref", "--format=%(objectname)", &branch],
        )
    }

    /// Pull request #42 goes from `branch` into `main`, is `state` and has the commit `sha` at its
    /// head.
    fn has_pull(&self, branch: &str, state: &str, sha: &str) {
        let pull = answers::pull_at(42, branch, TITLE, state, sha);
        self.answers(
            &answers::branch_pulls_path(branch),
            200,
            &format!("[{pull}]"),
        );
    }

    /// How GitHub answers when a pull request is opened, and how it was asked to.
    pub(super) fn opens_with(&self, status: u16, body: &str) {
        let request = format!("POST {}", answers::create_pull_path());
        self.answers(&request, status, body);
    }

    pub(super) fn opened(&self) -> Vec<Value> {
        let asked = self
            .server
            .requests_to("POST", &answers::create_pull_path());
        asked.iter().filter_map(|request| request.json()).collect()
    }

    /// The checks of the commit `sha`.
    fn has_checks(&self, sha: &str, checks: &Checks) {
        let runs = checks.iter().zip(90_001..).map(|(check, id)| {
            let (name, status, conclusion) = check;
            json!({
                "id": id,
                "name": name,
                "status": status,
                "conclusion": conclusion,
                "html_url": format!("https://github.com/glinthq/glint/runs/{id}"),
                "details_url": format!("https://ci.example.com/glinthq/glint/runs/{id}"),
                "output": { "title": format!("{name} said so"), "summary": "Why." },
                "app": { "slug": "ci-bot" },
            })
        });
        let runs: Vec<Value> = runs.collect();
        let runs = json!({ "total_count": runs.len(), "check_runs": runs });
        self.answers(&answers::check_runs_path(sha), 200, &runs.to_string());
        self.answers(&answers::status_path(sha), 200, &answers::no_statuses(sha));
    }

    /// GitHub's word on whether #42 can be merged at the commit `sha`.
    fn can_merge(&self, branch: &str, sha: &str, can: bool, state: &str) {
        let read = answers::pull_read_at(42, branch, TITLE, "open", sha, Some(can), state);
        self.answers(&answers::pull_path(42), 200, &read);
    }

    /// How GitHub answers when #42 is merged, and how it was asked to.
    fn merges_with(&self, status: u16, body: &str) {
        self.answers(&format!("PUT {}", answers::merge_path(42)), status, body);
    }

    fn merges(&self) -> Vec<Value> {
        let asked = self.server.requests_to("PUT", &answers::merge_path(42));
        asked.iter().filter_map(|request| request.json()).collect()
    }

    /// How often the pull request of `branch` was read, and the checks of `sha`.
    fn reads(&self, branch: &str) -> usize {
        let path = answers::branch_pulls_path(branch);
        self.server.requests_to("GET", &path).len()
    }

    fn check_reads(&self, sha: &str) -> usize {
        let path = answers::check_runs_path(sha);
        self.server.requests_to("GET", &path).len()
    }

    /// What `act` does has #42 and the checks of its commit read so many times, and no more.
    fn is_read(
        &self,
        times: usize,
        what: &str,
        branch: &str,
        app: &mut App,
        act: &dyn Fn(&mut App),
    ) {
        let count = || [self.reads(branch), self.check_reads(SHA)];
        let expected = count().map(|reads| reads + times);
        act(app);
        app.held(what, |_| {
            let mut reads = count().into_iter().zip(expected);
            reads.all(|(now, expected)| now >= expected)
        });
        app.quiet();
        assert_eq!(count(), expected, "{what}");
    }
}

impl App<'_> {
    fn sign_in(&mut self) {
        self.act(|_, _, cx| {
            github::account(cx).update(cx, |account, cx| {
                let token = Token::new("github_pat_standin_0123456789").expect("a token");
                let _kept = account.sign_in_with_token(token, "octocat".into(), cx);
            })
        });
    }

    fn sign_out(&mut self) {
        self.act(|_, _, cx| {
            github::account(cx).update(cx, |account, cx| account.sign_out(false, cx))
        });
    }

    fn signed_in(&mut self) -> bool {
        self.act(|_, _, cx| github::account(cx).read(cx).signed_in())
    }

    /// The branch of the worktree `chat` works in.
    fn branch(&mut self, chat: &Chat) -> String {
        let branch = chat.read_with(self.cx, |chat, _| {
            chat.chat_worktree().map(|worktree| worktree.branch.clone())
        });
        branch.expect("its worktree")
    }

    /// What the place beside Merge offers in `chat`.
    pub(super) fn pull_place(&mut self, chat: &Chat) -> Option<PullPlace> {
        chat.read_with(self.cx, |chat, _| chat.pull_place())
    }

    /// What the open card of a pull request has in its fields.
    pub(super) fn pull_fields(&mut self, chat: &Chat) -> PullRequestFields {
        let fields = chat.read_with(self.cx, |chat, cx| chat.pull_request_fields(cx));
        fields.expect("the card of the pull request")
    }

    /// Puts a new chat in front of `chat`.
    fn hide(&mut self, chat: &Chat) {
        self.new_by(|app| app.with(chat, |chat, window, cx| chat.new_chat(window, cx)));
        assert!(!self.in_sight(chat));
        self.quiet();
    }

    /// Lets what Glint asked on threads of its own come back, with the test's clock held.
    fn quiet(&mut self) {
        for _ in 0..5 {
            self.cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(20));
        }
        self.cx.run_until_parked();
    }

    /// Moves the test's clock on by a minute: a chat in sight reads its pull request.
    fn minute(&mut self) {
        self.cx.executor().advance_clock(PULL_EVERY);
        self.cx.run_until_parked();
    }

    /// A minute later, when the checks of `sha` were read once more.
    fn next_minute(&mut self, sha: &str, hub: &Hub) {
        let reads = hub.check_reads(sha);
        self.minute();
        self.held("the minute's read", |_| hub.check_reads(sha) > reads);
        self.quiet();
    }

    /// The requests to fix the checks among what was said in `chat`.
    fn fix_requests(&mut self, chat: &Chat) -> Vec<String> {
        let mut said = self.said(chat);
        said.retain(|text| text.starts_with("The checks of pull request"));
        said
    }

    /// Clicks the last note of `chat` that says `text`: the page that the browser opens then.
    #[track_caller]
    fn note_opens(&mut self, text: &str, chat: &Chat) -> Option<String> {
        let note = chat.read_with(self.cx, |chat, _| {
            let mut entries = chat.session().thread().entries().iter().rev();
            let note = entries.find(
                |entry| matches!(&entry.kind, EntryKind::Notice { text: said, .. } if said == text),
            );
            note.expect("the note").id.0
        });
        self.cx.update(|_, cx| cx.open_url(""));
        self.click_drawn(format!("agent-worktree-note-{note}").leak());
        self.cx.opened_url()
    }

    /// Another commit in the worktree of `chat`, which GitHub does not have.
    fn commits_more(&mut self, chat: &Chat) {
        let worktree = self.worktree(chat);
        std::fs::write(worktree.join("more.rs"), "more\n").expect("more.rs");
        git(&worktree, &["add", "-A"]);
        git(&worktree, &["commit", "-q", "-m", "More"]);
        self.with(chat, |chat, _, cx| chat.git_changed(cx));
        self.held("Push to #42", |app| app.pull_place(chat) == Some(PUSH));
    }

    /// The same commit pushed by hand.
    fn pushes_by_hand(&mut self, chat: &Chat) {
        git(&self.worktree(chat), &["push", "-q", "origin", "HEAD"]);
        self.with(chat, |chat, _, cx| chat.git_changed(cx));
        self.held("#42", |app| app.pull_place(chat) == Some(VIEW));
    }
}

/// A chat in a worktree whose first turn made a commit. Its branch is on GitHub, where somebody
/// opened #42 for it, and the chat knows. `turns` follow the first. From here on the test's clock
/// moves only where the test moves it.
fn chat_with_pull(text: &str, turns: &[Vec<Step>], hub: &Hub, app: &mut App) -> (Chat, String) {
    let first = commits("src/lib.rs", text);
    let turns: Vec<_> = [first].into_iter().chain(turns.to_vec()).collect();
    let chat = app.worktree_chat(text, &turns);
    let branch = app.branch(&chat);
    let push = ["push", "-q", "-u", "origin", &branch];
    git(&app.worktree(&chat), &push);
    hub.has_pull(&branch, "open", SHA);
    app.with(&chat, |chat, _, cx| chat.git_changed(cx));
    app.minute();
    app.held("#42", |app| app.pull_place(&chat) == Some(VIEW));
    (chat, branch)
}

// ----- opening it -----

/// Pull Request is beside Merge, in the bar over the field and in the worktree's Changes tab, for a
/// chat in a worktree alone. It waits, dimmed with why, while a turn runs. The Changes tab follows
/// the chat that closed and came back.
#[gpui_kit::test]
fn the_pull_request_action_sits_beside_merge(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({}), cx);
    let local = app.new_chat("local", &[vec![]]);
    app.say("Stay here", &local);
    assert_eq!(app.pull_place(&local), None);

    let turns = [
        writes("src/lib.rs", "pub fn b() {}"),
        vec![Step::Wait("go".into())],
    ];
    let chat = app.worktree_chat("Beside merge", &turns);
    app.until("Pull Request", |app| app.pull_place(&chat) == Some(OPEN));
    let bounds = |selector: &'static str, app: &mut App| {
        common::frame(app.cx);
        let bounds = app.cx.debug_bounds(selector);
        bounds.unwrap_or_else(|| panic!("{selector} is not drawn"))
    };
    let bar = bounds("agent-worktree-bar", &mut app);
    let merge = bounds("agent-worktree-merge", &mut app);
    let pull = bounds("agent-worktree-pull-request", &mut app);
    assert!(bar.contains(&pull.center()));
    assert!(pull.left() >= merge.right() || pull.top() >= merge.bottom());

    app.run("glint.agent.reviewWorktree");
    let worktree = app.worktree(&chat);
    let changes = app.compared(Some(&worktree));
    let merge = bounds("changes-merge-worktree", &mut app);
    let pull = bounds("changes-pull-request-worktree", &mut app);
    assert!(pull.left() >= merge.right());
    assert_eq!(app.dimmed("changes-pull-request-worktree"), None);
    // A click there brings the chat with the card, whose question to the agent is a turn.
    common::click("changes-pull-request-worktree", app.cx);
    let branch = app.branch(&chat);
    let title = format!("Open a pull request from {branch} into main");
    app.until("the turn", |app| app.runs(&chat));
    assert_eq!(app.card(&chat).map(|card| card.title), Some(title));
    let waits = "Open a pull request when Claude Code is done.";
    let why = app.dimmed("agent-worktree-pull-request");
    assert_eq!(why.as_deref(), Some(waits));
    app.run("glint.agent.reviewWorktree");
    let why = app.dimmed("changes-pull-request-worktree");
    assert_eq!(why.as_deref(), Some(waits));

    let chat = app.reopen(chat);
    let header = |app: &mut App| changes.read_with(app.cx, |tool, cx| tool.pull_place(cx));
    app.until("the chat that came back", |app| {
        header(app) == Some(OPEN) && app.pull_place(&chat) == Some(OPEN)
    });
}

/// The card has the chat's title and its commits at once, and asks the agent for better words, once
/// the turn that runs is over. The question goes without the field's attachments, and names the
/// repository's template when it has one. The reply fills the fields. Draft is ticked as the
/// settings say when the card opens.
#[gpui_kit::test]
fn the_agent_writes_the_title_and_description(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({}), cx);
    let mut answer = vec![Step::Wait("reply".into())];
    answer.extend(replies(
        "# Keep it solid while typing\n\nIt blinks again after a pause.\n\nChecked by typing.",
    ));
    let turns = [
        commits("src/lib.rs", TITLE),
        vec![Step::Wait("turn".into())],
        answer,
        replies("Other\n\nWords"),
    ];
    let chat = app.worktree_chat("Fix the caret blink", &turns);
    let branch = app.branch(&chat);
    let gates = agent(&project, "Fix-the-caret-blink");
    let attached = project.path("src/lib.rs");
    app.with(&chat, |chat, _, cx| {
        chat.send("Go on", cx);
        chat.attach_paths(vec![attached], cx);
    });
    app.run("glint.agent.openPullRequest");
    assert!(!app.pull_fields(&chat).writing, "asked while a turn runs");
    fake::open_gate(&gates, "turn").expect("the gate");
    app.until("the question", |app| app.pull_fields(&chat).writing);
    let shown = app.pull_fields(&chat);
    let filled = (shown.title.as_str(), shown.description.as_str());
    assert_eq!(filled, ("Fix the caret blink", "- Keep the caret solid"));
    assert!(!shown.draft);
    let question = format!(
        "Write a title and a description for a pull request of this branch ({branch}) into main. \
         Reply with the title on the first line, then an empty line, then the description in \
         Markdown: what changed and why, and how it was checked. Do not change files or run \
         commands."
    );
    assert_eq!(app.said(&chat).last(), Some(&question));
    let attachments = chat.read_with(app.cx, |chat, _| {
        let entries = chat.session().thread().entries().iter();
        let sent = entries.rev().find_map(|entry| match &entry.kind {
            EntryKind::User { attachments, .. } => Some(attachments.len()),
            _ => None,
        });
        (chat.attachments().len(), sent)
    });
    assert_eq!(attachments, (1, Some(0)));
    let waits = "Create when Claude Code is done.";
    let create = "agent-pull-request-card-0";
    assert_eq!(app.dimmed(create).as_deref(), Some(waits));

    fake::open_gate(&gates, "reply").expect("the gate");
    app.until("the reply", |app| !app.pull_fields(&chat).writing);
    let shown = app.pull_fields(&chat);
    assert_eq!(shown.title, "Keep it solid while typing");
    let description = "It blinks again after a pause.\n\nChecked by typing.";
    assert_eq!(shown.description, description);
    assert_eq!(shown.note, None);
    app.until("Create", |app| app.dimmed(create).is_none());
    app.press("Cancel", &chat);

    let template = app.worktree(&chat).join(".github/pull_request_template.md");
    std::fs::create_dir_all(template.parent().expect("a folder")).expect(".github");
    std::fs::write(template, "## What\n").expect("the template");
    let draft = json!({ "glint.agent.pullRequestDraft": true });
    common::settings(&draft.to_string(), app.cx);
    common::click("agent-worktree-pull-request", app.cx);
    app.until("the second reply", |app| {
        app.pull_fields(&chat).title == "Other"
    });
    assert!(app.pull_fields(&chat).draft);
    let follow = " Follow the template in .github/pull_request_template.md.";
    assert_eq!(app.said(&chat).last(), Some(&(question + follow)));
}

/// When the agent is stopped, fails or says nothing, the card keeps the chat's title and its
/// commits, says so, and can be created.
#[gpui_kit::test]
fn a_stopped_writing_keeps_the_prefill(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({}), cx);
    // The first question is stopped: the stand-in reads that before its turn ends.
    let turns = [
        commits("src/lib.rs", TITLE),
        vec![Step::Read],
        fails(),
        vec![],
    ];
    let chat = app.worktree_chat("Stop the writing", &turns);
    for how in ["stopped", "failed", "empty"] {
        app.run("glint.agent.openPullRequest");
        if how == "stopped" {
            app.until("the question", |app| app.pull_fields(&chat).writing);
            app.with(&chat, |chat, _, cx| chat.stop(cx));
        }
        app.until(how, |app| app.pull_fields(&chat).note.is_some());
        let shown = app.pull_fields(&chat);
        let filled = (shown.title.as_str(), shown.description.as_str());
        assert_eq!(
            filled,
            ("Stop the writing", "- Keep the caret solid"),
            "{how}"
        );
        assert!(!shown.writing, "{how}");
        let card = app.card_with("Create Pull Request", &chat);
        let note = "Claude Code did not write it. The chat's title and commits are filled in.";
        assert_eq!(card.lines.last().map(String::as_str), Some(note), "{how}");
        app.press("Cancel", &chat);
    }
}

/// Create commits what is uncommitted, pushes the branch and opens the pull request as the card
/// says. Meanwhile the worktree is neither merged nor removed. The Draft choice is kept.
#[gpui_kit::test]
fn create_commits_pushes_and_opens(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({}), cx);
    let turns = [
        writes("src/lib.rs", "pub fn opened() {}"),
        replies("Keep the caret solid\n\nIt blinks after a pause."),
    ];
    let chat = app.worktree_chat("Open it", &turns);
    let branch = app.branch(&chat);
    app.run("glint.agent.openPullRequest");
    app.until("the agent's title", |app| {
        app.pull_fields(&chat).title == TITLE
    });
    let card = app.card_with("Create Pull Request", &chat);
    let title = format!("Open a pull request from {branch} into main");
    assert_eq!(
        (card.title, card.lines[0].as_str()),
        (title, "glinthq/glint")
    );
    let message = app.pull_fields(&chat).message;
    assert_eq!(message.as_deref(), Some("Open it"));
    common::click("agent-pull-request-draft", app.cx);
    app.with(&chat, |chat, window, cx| {
        chat.edit_pull_request("A solid caret", "By hand.", window, cx)
    });

    // What GitHub answers to Create is all that the chat has to go by: it lists #42 later.
    let pull = answers::pull_at(42, &branch, TITLE, "draft", SHA);
    hub.opens_with(201, &pull);
    let reads = hub.reads(&branch);
    common::frame(app.cx);
    // The moment Create is pressed, before git runs. Remove, asked by its command, does nothing.
    let (merge, remove, card) = app.cx.update(|window, cx| {
        window.click("agent-pull-request-card-0", cx);
        window.render_frame(cx);
        let merge = window.find("agent-worktree-merge");
        let merge = (merge.disabled(), merge.description().map(str::to_owned));
        chat.update(cx, |chat, cx| {
            chat.ask_remove_worktree(cx);
            (
                merge,
                removal_waits(chat),
                chat.worktree_card(cx).expect("the card").title,
            )
        })
    });
    let runs = "A push to GitHub is running.".to_owned();
    assert_eq!(merge, (Some(true), Some(runs)));
    let waits = "Remove when the push to GitHub is done.";
    assert_eq!(remove.as_deref(), Some(waits));
    assert!(card.starts_with("Open a pull request"), "{card}");

    let opened = "Opened pull request #42 · Keep the caret solid".to_owned();
    app.held("the pull request", |app| app.notes(&chat).contains(&opened));
    assert_eq!(app.note_opens(&opened, &chat).as_deref(), Some(PAGE));
    app.held("its state read", |app| {
        hub.reads(&branch) > reads && app.pull_place(&chat) == Some(VIEW)
    });
    assert_eq!(app.card(&chat), None);
    let worktree = app.worktree(&chat);
    assert_eq!(git(&worktree, &["log", "-1", "--format=%s"]), "Open it");
    assert_eq!(git(&worktree, &["status", "--porcelain"]), "");
    assert_eq!(hub.tip(&branch), git(&worktree, &["rev-parse", "HEAD"]));
    let upstream = git(&worktree, &["rev-parse", "--abbrev-ref", "@{upstream}"]);
    assert_eq!(upstream, format!("origin/{branch}"));
    let asked = json!({
        "title": "A solid caret",
        "body": "By hand.",
        "head": branch,
        "base": "main",
        "draft": true,
    });
    assert_eq!(hub.opened(), [asked]);
    app.until("the kept choice", |app| {
        app.settings()["glint.agent.pullRequestDraft"] == true
    });
}

/// What stands in the way is on the card, with its way out, until it is gone. Sign In opens the
/// sign-in of the GitHub tool. (Every sentence: `the_card_names_what_stands_in_the_way`.)
#[gpui_kit::test]
fn the_card_offers_the_way_out(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({}), cx);
    app.sign_out();
    let turns = [writes("src/lib.rs", "pub fn w() {}"), vec![], vec![]];
    let chat = app.worktree_chat("In the way", &turns);
    app.run("glint.agent.openPullRequest");
    let card = app.card_with("Sign In", &chat);
    let sign_in = "Sign in to GitHub to open a pull request.";
    assert_eq!(card.lines.last().map(String::as_str), Some(sign_in));
    app.press("Sign In", &chat);
    let asked = app.act(|ws, _, _| ws.github_sign_in().is_some());
    assert!(asked, "no sign-in opened");
    app.cx.simulate_keystrokes("escape");

    hub.answers(&answers::repository_path(), 200, &read_only());
    app.sign_in();
    let read_only = "Your account can read glinthq/glint but not write to it, so it cannot open \
                     pull requests.";
    app.until("what the account cannot do", |app| {
        let lines = app.card(&chat).expect("the card").lines;
        lines.iter().any(|line| line == read_only)
    });
    hub.answers(&answers::repository_path(), 200, answers::REPOSITORY);
    app.press("Cancel", &chat);
    assert_eq!(app.card(&chat), None);
    app.run("glint.agent.openPullRequest");
    app.card_with("Create Pull Request", &chat);
}

/// A push that git refuses and a pull request that GitHub refuses are told in their own words, and
/// nothing is lost: Create goes again. A refused sign-in signs out. A pull request that exists
/// already takes the card's place.
#[gpui_kit::test]
fn refusals_are_said_in_their_own_words(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({}), cx);
    let turns = [
        writes("src/lib.rs", "pub fn r() {}"),
        replies("Refused\n\nBody"),
    ];
    let chat = app.worktree_chat("Refuse me", &turns);
    let branch = app.branch(&chat);
    app.run("glint.agent.openPullRequest");
    // Presses Create, and waits until the card ends with `words`.
    let create = |words: &str, app: &mut App| {
        app.card_with("Create Pull Request", &chat);
        app.press("Create Pull Request", &chat);
        app.until(words, |app| {
            let card = app.card(&chat).expect("the card");
            card.lines.last().is_some_and(|line| line.contains(words))
        });
    };

    let hook = "remote/hooks/pre-receive";
    let refuses = "#!/bin/sh\necho 'No pushes today' >&2\nexit 1\n";
    hub.home.program(hook, refuses);
    create("No pushes today", &mut app);
    assert!(hub.opened().is_empty());
    assert_eq!(hub.tip(&branch), "");
    std::fs::remove_file(hub.home.path(hook)).expect("the hook goes");

    let words = format!("No commits between main and {branch}");
    let refusal = json!({
        "message": "Validation Failed",
        "errors": [{ "resource": "PullRequest", "code": "custom", "message": words }],
    });
    hub.opens_with(422, &refusal.to_string());
    create(&format!("Validation Failed: {words}"), &mut app);
    assert_eq!(app.pull_place(&chat), Some(OPEN));

    hub.opens_with(401, r#"{"message":"Bad credentials"}"#);
    create("Sign in to GitHub to open a pull request.", &mut app);
    assert!(!app.signed_in());
    app.sign_in();

    hub.opens_with(422, answers::PULL_EXISTS);
    hub.has_pull(&branch, "open", SHA);
    app.card_with("Create Pull Request", &chat);
    app.press("Create Pull Request", &chat);
    app.until("the one that exists", |app| {
        app.card(&chat).is_none() && app.pull_place(&chat) == Some(VIEW)
    });
}

/// The bar follows the pull request, also one that was not opened in Glint. Later commits are
/// pushed to it, and it is read again. Merged, it leaves Remove Worktree…; closed, Pull Request
/// comes back. A chat that closed finds its pull request again.
#[gpui_kit::test]
fn the_bar_follows_the_pull_request(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({}), cx);
    let (chat, branch) = chat_with_pull("Follow it", &[], &hub, &mut app);
    app.commits_more(&chat);
    common::click("agent-worktree-pull-request", app.cx);
    app.held("Push", |app| {
        let card = app.card(&chat).expect("the form");
        card.title == "Push to #42 · Keep the caret solid" && card.buttons == ["Push", "Cancel"]
    });
    let reads = hub.reads(&branch);
    app.press("Push", &chat);
    let pushed = "Pushed 1 commit to #42".to_owned();
    app.held("the push", |app| {
        app.notes(&chat).contains(&pushed) && hub.reads(&branch) > reads
    });
    assert_eq!(app.note_opens(&pushed, &chat).as_deref(), Some(PAGE));
    app.held("#42", |app| app.pull_place(&chat) == Some(VIEW));
    let head = git(&app.worktree(&chat), &["rev-parse", "HEAD"]);
    assert_eq!(hub.tip(&branch), head);

    hub.has_pull(&branch, "merged", SHA);
    app.minute();
    let merged = PullPlace::Merged { number: 42 };
    app.held("merged", |app| {
        app.pull_place(&chat) == Some(merged.clone())
    });
    let link = app.cx.debug_bounds("agent-worktree-merged-link");
    let link = link.expect("the link").origin + point(px(10.), px(8.));
    app.cx.simulate_click(link, Modifiers::none());
    assert_eq!(app.cx.opened_url().as_deref(), Some(PAGE));
    common::click("agent-worktree-remove-merged", app.cx);
    let card = app.card_with("Remove", &chat);
    assert_eq!(card.title, format!("Remove the worktree {branch}?"));
    app.press("Cancel", &chat);

    hub.has_pull(&branch, "closed", SHA);
    app.minute();
    app.held("closed", |app| app.pull_place(&chat) == Some(OPEN));

    hub.has_pull(&branch, "open", SHA);
    let chat = app.reopen(chat);
    app.until("#42 again", |app| app.pull_place(&chat) == Some(VIEW));
}

/// GitHub is asked about the pull request and its checks once a minute, when a turn ends and when
/// the chat comes into sight, while it is in sight in an active window. Else not at all.
#[gpui_kit::test]
fn the_state_is_read_when_it_can_change(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({}), cx);
    let turns = [vec![], vec![]];
    let (chat, branch) = chat_with_pull("Count reads", &turns, &hub, &mut app);
    app.quiet();
    let brings = |reads: usize, what: &str, app: &mut App, act: &dyn Fn(&mut App)| {
        hub.is_read(reads, what, &branch, app, act);
    };
    // A turn that starts and ends, with the clock held.
    let turn = |app: &mut App| {
        let turns = app.turns(&chat);
        app.with(&chat, |chat, _, cx| chat.send("Go on", cx));
        app.held("the turn", |app| {
            app.turns(&chat) > turns && !app.runs(&chat)
        });
    };
    brings(1, "a minute in sight", &mut app, &|app| app.minute());
    brings(1, "a turn in sight", &mut app, &turn);
    app.hide(&chat);
    brings(0, "three minutes out of sight", &mut app, &|app| {
        (0..3).for_each(|_| app.minute());
    });
    brings(0, "a turn out of sight", &mut app, &turn);
    let comes = |app: &mut App| app.bring_to_front(&chat);
    brings(1, "in sight again", &mut app, &comes);
    brings(0, "two minutes in another program", &mut app, &|app| {
        app.cx.deactivate_window();
        (0..2).for_each(|_| app.minute());
    });
    brings(1, "Glint again", &mut app, &|app| {
        app.cx.update(|window, _| window.activate_window());
    });
}

/// The palette has the commands of a worktree for a chat that works in one, and they act on the
/// chat in sight while the keyboard is in an editor. (Run Worktree Setup is offered, and acts, in
/// `run_worktree_setup_again`.)
#[gpui_kit::test]
fn worktree_commands_act_on_the_chat_in_front(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({}), cx);
    let commands = [
        "reviewWorktree",
        "mergeWorktree",
        "removeWorktree",
        "openWorktreeInNewWindow",
        "revealWorktree",
        "openPullRequest",
        "pushToPullRequest",
        "viewPullRequest",
        "fixChecks",
        "toggleAutoFix",
        "mergePullRequest",
        "cancelAutoMerge",
    ];
    let offered = |app: &mut App| {
        let ids = app.act(|ws, _, cx| ws.palette_commands(cx));
        let of_the_chat = |name: &&str| ids.contains(&format!("glint.agent.{name}"));
        commands.into_iter().filter(of_the_chat).count()
    };
    let local = app.new_chat("local", &[vec![]]);
    app.say("Stay here", &local);
    assert_eq!(offered(&mut app), 0);

    let turns = [replies("Fixed."), replies("Fixed again.")];
    hub.has_checks(SHA, FAILED);
    let (chat, _) = chat_with_pull("Run it", &turns, &hub, &mut app);
    assert_eq!(offered(&mut app), commands.len());
    app.open_file(&project.path("src/lib.rs"));
    let run = |name: &str, app: &mut App| {
        let focused = app.with(&chat, |chat, window, cx| {
            chat.focus_handle(cx).contains_focused(window, cx)
        });
        assert!(!focused, "{name}: the keyboard is in the chat");
        app.run(&format!("glint.agent.{name}"));
    };

    let revealed = Rc::new(RefCell::new(Vec::<PathBuf>::new()));
    let shows = revealed.clone();
    app.act(|ws, _, _| {
        ws.set_reveal(Rc::new(move |path, _| {
            shows.borrow_mut().push(path.to_path_buf())
        }))
    });
    run("revealWorktree", &mut app);
    let worktree = app.worktree(&chat);
    assert_eq!(*revealed.borrow(), std::slice::from_ref(&worktree));
    run("viewPullRequest", &mut app);
    assert_eq!(app.cx.opened_url().as_deref(), Some(PAGE));
    run("fixChecks", &mut app);
    app.held("the request", |app| {
        app.fix_requests(&chat).len() == 1 && !app.runs(&chat)
    });
    let auto_fix = |app: &mut App| chat.read_with(app.cx, |chat, _| chat.auto_fix());
    run("toggleAutoFix", &mut app);
    assert!(auto_fix(&mut app));
    // On, it asks at once, also for a commit that was asked about before.
    app.held("Auto-fix's own request", |app| {
        app.fix_requests(&chat).len() == 2 && !app.runs(&chat)
    });
    run("toggleAutoFix", &mut app);
    assert!(!auto_fix(&mut app));

    for (name, title) in [
        ("mergeWorktree", "Merge glint/run-it into main"),
        ("removeWorktree", "Remove the worktree glint/run-it?"),
        // There is an open pull request, so this one leads to the push too.
        ("openPullRequest", "Push to #42 · Keep the caret solid"),
        ("pushToPullRequest", "Push to #42 · Keep the caret solid"),
        (
            "mergePullRequest",
            "Merge #42 into main when its checks pass",
        ),
    ] {
        run(name, &mut app);
        app.held(name, |app| {
            app.card(&chat).is_some_and(|card| card.title == title)
        });
        if name != "mergePullRequest" {
            app.press("Cancel", &chat);
        }
    }
    let waits = |app: &mut App| chat.read_with(app.cx, |chat, _| chat.auto_merge().is_some());
    app.held("Merge When Ready", |app| {
        app.card(&chat).expect("the card").buttons[0] == "Merge When Ready"
    });
    app.press("Merge When Ready", &chat);
    assert!(waits(&mut app));
    run("cancelAutoMerge", &mut app);
    assert!(!waits(&mut app));

    let windows = app.cx.windows().len();
    run("openWorktreeInNewWindow", &mut app);
    app.held("its window", |app| app.cx.windows().len() == windows + 1);

    // The review stands where the chat does, in front of it.
    run("reviewWorktree", &mut app);
    let changes = app.workspace.read_with(app.cx, |ws, cx| {
        let tabs = ws.items_of::<ChangesItem>(cx);
        let of = |tab: &gpui_kit::Entity<ChangesItem>| tab.read(cx).worktree().map(|it| it.path);
        tabs.iter().filter_map(of).collect::<Vec<_>>()
    });
    assert_eq!(changes, std::slice::from_ref(&worktree));
}

/// The menu of the chat's row in Chats has what can be done with its worktree and its pull request,
/// and does it.
#[gpui_kit::test]
fn a_rows_menu_acts_on_the_worktree_and_the_pull_request(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({ "glint.agents.mainChat": false }), cx);
    let turns = [replies("Fixed."), replies("Fixed again.")];
    hub.has_checks(SHA, FAILED);
    let (chat, _) = chat_with_pull("Run it", &turns, &hub, &mut app);
    let worktree = app.worktree(&chat);
    let menu = |app: &mut App| {
        let (list, row) = (app.chats_list(), app.chats_row("Run it"));
        let rows = list.update(app.cx, |list, cx| list.row_actions(row, cx));
        let says = |row: RowAction| match (row.dimmed, row.ticked) {
            (Some(why), _) => format!("{}: {why}", row.label),
            (None, true) => format!("✓ {}", row.label),
            (None, false) => row.label,
        };
        rows.into_iter().map(says).collect::<Vec<_>>()
    };
    let picks = |kind: RowActionKind, app: &mut App| app.choose_in_row_menu(kind, "Run it");
    let with = |auto_fix: &str, merge: &str| {
        [
            "Close Chat",
            "Pin",
            "Rename…",
            "Move to Trash",
            "Fix CI",
            auto_fix,
            merge,
            "Open in New Window",
            "Reveal in Finder",
            "Copy Path",
            "Remove Worktree…",
        ]
        .map(str::to_owned)
    };
    assert_eq!(menu(&mut app), with("Auto-Fix CI", "Merge When Ready…"));

    picks(RowActionKind::CopyPath, &mut app);
    let copied = app.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied, Some(worktree.display().to_string()));
    let revealed = Rc::new(RefCell::new(Vec::<PathBuf>::new()));
    let shows = revealed.clone();
    app.act(|ws, _, _| {
        ws.set_reveal(Rc::new(move |path, _| {
            shows.borrow_mut().push(path.to_path_buf())
        }))
    });
    picks(RowActionKind::Reveal, &mut app);
    assert_eq!(*revealed.borrow(), std::slice::from_ref(&worktree));

    picks(RowActionKind::FixChecks, &mut app);
    app.held("the request", |app| {
        app.fix_requests(&chat).len() == 1 && !app.runs(&chat)
    });
    picks(RowActionKind::ToggleAutoFix, &mut app);
    app.held("Auto-fix's own request", |app| {
        app.fix_requests(&chat).len() == 2 && !app.runs(&chat)
    });
    assert_eq!(menu(&mut app), with("✓ Auto-Fix CI", "Merge When Ready…"));
    picks(RowActionKind::MergePullRequest, &mut app);
    app.held("its card", |app| {
        let card = app.card(&chat);
        card.is_some_and(|card| card.buttons[0] == "Merge When Ready")
    });
    app.press("Merge When Ready", &chat);
    assert_eq!(menu(&mut app), with("✓ Auto-Fix CI", "Cancel Auto-Merge"));
    picks(RowActionKind::CancelAutoMerge, &mut app);
    picks(RowActionKind::ToggleAutoFix, &mut app);
    assert_eq!(menu(&mut app), with("Auto-Fix CI", "Merge When Ready…"));

    picks(RowActionKind::RemoveWorktree, &mut app);
    let card = app.card_with("Remove", &chat);
    assert_eq!(card.title, "Remove the worktree glint/run-it?");
    app.press("Cancel", &chat);
    let windows = app.cx.windows().len();
    picks(RowActionKind::OpenInNewWindow, &mut app);
    app.held("its window", |app| app.cx.windows().len() == windows + 1);
}

// ----- its checks -----

/// The checks of the pull request's commit are an icon after "#42". It says what failed, and what a
/// narrow token may not read; a click opens them on GitHub. There is none without checks, once
/// merged, and for nobody signed in.
#[gpui_kit::test]
fn the_bar_shows_the_checks(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({}), cx);
    let (chat, branch) = chat_with_pull("Show the checks", &[], &hub, &mut app);
    const ICON: &str = "agent-worktree-checks";
    app.held("the first read", |_| hub.check_reads(SHA) > 0);
    app.quiet();
    assert!(!app.draws(ICON));
    // The next minute's read brings an icon of `sum`, which says `lines`.
    let brings = |sum: Sum, lines: &[&str], app: &mut App| {
        app.minute();
        app.held(lines[0], |app| {
            let shown = chat.read_with(app.cx, |chat, _| chat.chip_checks());
            shown.is_some_and(|shown| shown.sum == sum && shown.tooltip == lines)
        });
        assert!(app.draws(ICON));
    };

    let (runs, statuses) = (answers::check_runs_path(SHA), answers::status_path(SHA));
    hub.answers(&runs, 200, answers::CHECK_RUNS);
    hub.answers(&statuses, 200, answers::STATUSES);
    let failed = [
        "Checks on a1b2c3d: 3 failed, 1 cancelled, 3 passed",
        "Failed: test (macos-latest), Lint, deploy/preview",
    ];
    brings(Sum::Failed, &failed, &mut app);
    let left = |selector: &'static str, app: &mut App| {
        let bounds = app.cx.debug_bounds(selector);
        bounds.expect("it is drawn").left()
    };
    assert!(left(ICON, &mut app) > left("agent-worktree-pull-request", &mut app));
    common::click("agent-worktree-checks-button", app.cx);
    let page = format!("{PAGE}/checks");
    assert_eq!(app.cx.opened_url(), Some(page));

    let tests = ("tests", "completed", Some("success"));
    hub.has_checks(SHA, &[RUNNING[0], tests]);
    let running = ["Checks on a1b2c3d: 1 running, 1 passed"];
    brings(Sum::Running, &running, &mut app);

    // A token that may read neither has the jobs of GitHub Actions instead.
    hub.answers(&runs, 403, answers::NOT_ACCESSIBLE);
    hub.answers(&statuses, 403, answers::NOT_ACCESSIBLE);
    let actions = answers::commit_runs_path(SHA);
    hub.answers(&actions, 200, answers::BRANCH_RUNS);
    let job = json!({
        "id": 71_001, "run_id": 9_002, "name": "build site", "status": "completed",
        "conclusion": "success", "steps": [],
        "html_url": "https://github.com/glinthq/glint/actions/runs/9002/job/71001",
    });
    let jobs = json!({ "total_count": 1, "jobs": [job] });
    hub.answers(&answers::jobs_path(9_002), 200, &jobs.to_string());
    let narrow = [
        "Checks on a1b2c3d: 1 failed, 1 cancelled, 3 passed",
        "Failed: test (macos-latest)",
        "Only GitHub Actions: this token cannot read other apps' checks.",
        "This token cannot read commit statuses.",
    ];
    brings(Sum::Failed, &narrow, &mut app);

    hub.has_pull(&branch, "merged", SHA);
    app.minute();
    app.held("merged", |app| !app.draws(ICON));
    hub.has_pull(&branch, "open", SHA);
    brings(Sum::Failed, &narrow, &mut app);
    app.sign_out();
    app.held("signed out", |app| !app.draws(ICON));
}

/// A chat out of sight reads on, once a minute, while Auto-fix is on or a merge waits, also when
/// nothing is known of its pull request. Nothing is asked before GitHub's limit lifts; the last
/// checks stay.
#[gpui_kit::test]
fn a_hidden_chat_reads_only_while_auto_fix_or_a_merge_waits(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({}), cx);
    hub.has_checks(SHA, RUNNING);
    let (chat, branch) = chat_with_pull("Read on", &[], &hub, &mut app);
    app.hide(&chat);
    let brings = |reads: usize, what: &str, app: &mut App, act: &dyn Fn(&mut App)| {
        hub.is_read(reads, what, &branch, app, act);
    };
    let toggle = |app: &mut App| app.with(&chat, |chat, _, cx| chat.toggle_auto_fix(cx));
    let minutes = |app: &mut App| (0..2).for_each(|_| app.minute());

    brings(0, "nothing waits", &mut app, &minutes);
    brings(1, "Auto-fix turns on", &mut app, &toggle);
    app.cx.deactivate_window();
    brings(1, "a minute with Auto-fix", &mut app, &|app| app.minute());
    brings(1, "another", &mut app, &|app| app.minute());
    app.sign_out();
    assert_eq!(app.pull_place(&chat), Some(OPEN));
    app.sign_in();
    app.held("#42 again", |app| app.pull_place(&chat) == Some(VIEW));
    app.quiet();
    toggle(&mut app);
    app.quiet();
    brings(0, "Auto-fix is off", &mut app, &minutes);

    app.with(&chat, |chat, _, cx| chat.open_merge_pull_request(cx));
    app.quiet();
    brings(1, "a merge waits", &mut app, &|app| {
        app.with(&chat, |chat, _, cx| chat.merge_when_ready(cx));
    });
    brings(1, "a minute with a merge", &mut app, &|app| app.minute());

    let limited = |until: i64| {
        let refusal = Reply::json(403, r#"{"message":"API rate limit exceeded"}"#)
            .header("x-ratelimit-remaining", "0")
            .header("x-ratelimit-reset", &until.to_string());
        hub.server.route(&answers::check_runs_path(SHA), refusal);
    };
    let now = Timestamp::now().0;
    limited(now - 10);
    brings(1, "a limit that has lifted", &mut app, &|app| app.minute());
    limited(now + 3600);
    brings(1, "a limit for an hour", &mut app, &|app| app.minute());
    brings(0, "until it lifts", &mut app, &minutes);
    let sum = chat.read_with(app.cx, |chat, _| chat.chip_checks().map(|shown| shown.sum));
    assert_eq!(sum, Some(Sum::Running));
    app.with(&chat, |chat, _, cx| chat.cancel_auto_merge(cx));
    assert!(hub.merges().is_empty());
}

/// Fix CI is after the pull request's place while the checks failed. It waits, dimmed with why,
/// while a turn runs. Pressed, it asks the agent in the interface's language, and leaves the push
/// of the fix to the person.
#[gpui_kit::test]
fn fix_ci_sits_beside_the_pull_request(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({}), cx);
    let turns = [
        vec![Step::Wait("go".into())],
        writes("src/fix.rs", "pub fn fixed() {}"),
    ];
    let (chat, branch) = chat_with_pull("Fix it here", &turns, &hub, &mut app);
    const FIX: &str = "agent-worktree-fix-ci";
    assert!(!app.draws(FIX));
    hub.has_checks(SHA, FAILED);
    app.minute();
    app.held("Fix CI", |app| app.draws(FIX));
    let bounds = ["agent-worktree-pull-request", FIX].map(|selector| {
        let bounds = app.cx.debug_bounds(selector);
        bounds.expect("it is drawn")
    });
    let [place, fix] = bounds;
    assert!(fix.left() >= place.right() || fix.top() >= place.bottom());

    app.with(&chat, |chat, _, cx| chat.send("Hold on", cx));
    let waits = "Fix CI when Claude Code is done.";
    assert_eq!(app.dimmed(FIX).as_deref(), Some(waits));
    app.run("glint.agent.fixChecks");
    fake::open_gate(&agent(&project, "Fix-it-here"), "go").expect("the gate");
    app.held("the turn's end", |app| !app.runs(&chat));
    assert!(app.fix_requests(&chat).is_empty());
    let pushed = hub.tip(&branch);
    common::click(FIX, app.cx);
    app.held("the fix", |app| {
        app.pull_place(&chat) == Some(PUSH) && app.fix_requests(&chat).len() == 1
    });
    app.quiet();
    assert_eq!(hub.tip(&branch), pushed);
    let changed = git(&app.worktree(&chat), &["status", "--porcelain"]);
    assert_eq!(changed, "?? src/fix.rs");

    app.act(|_, _, cx| glint_ui::set_locale(glint_l10n::Locale::Ru, cx));
    app.run("glint.agent.fixChecks");
    app.held("the request in Russian", |app| {
        let said = app.said(&chat).pop().expect("a message");
        said.starts_with("Проверки pull request #42 не прошли на a1b2c3d: build. ")
    });
}

/// Auto-fix is off until somebody turns it on. It is each chat's own, and the next one starts as
/// the last choice, or the settings, say.
#[gpui_kit::test]
fn auto_fix_is_a_choice_that_is_kept(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({}), cx);
    let on = |chat: &Chat, app: &mut App| chat.read_with(app.cx, |chat, _| chat.auto_fix());
    let next = |app: &mut App| app.new_by(|app| app.run("glint.agent.newWorktreeChat"));
    let kept = |on: bool, app: &mut App| {
        app.until("the kept choice", |app| {
            app.settings()["glint.agent.pullRequestAutoFix"] == on
        });
    };
    let (first, _) = chat_with_pull("Keep Auto fix", &[], &hub, &mut app);
    assert!(!on(&first, &mut app));
    app.run("glint.agent.toggleAutoFix");
    assert!(on(&first, &mut app));
    kept(true, &mut app);
    let second = next(&mut app);
    assert!(on(&second, &mut app));
    app.with(&first, |chat, _, cx| chat.toggle_auto_fix(cx));
    assert!(!on(&first, &mut app) && on(&second, &mut app));
    kept(false, &mut app);
    let third = next(&mut app);
    assert!(!on(&third, &mut app));
    let settings = json!({ "glint.agent.pullRequestAutoFix": true });
    common::settings(&settings.to_string(), app.cx);
    let fourth = next(&mut app);
    assert!(on(&fourth, &mut app) && !on(&first, &mut app));
}

/// With Auto-fix on, the agent is asked to fix the checks that failed, also out of sight, and Glint
/// commits and pushes what it changed, once a commit. That GitHub refused the sign-in while Glint
/// read the failures does not cost the commit its try. The third of its commits in a row whose
/// checks fail as well is the last.
#[gpui_kit::test]
fn auto_fix_fixes_and_pushes(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({}), cx);
    let turns = ["fix", "again", "last"].map(|name| writes(&format!("src/{name}.rs"), name));
    let (chat, branch) = chat_with_pull("Push the fix", &turns, &hub, &mut app);
    let says = |note: &str, times: usize, app: &mut App| {
        app.held(note, |app| {
            let notes = app.notes(&chat);
            notes.iter().filter(|it| *it == note).count() == times
        });
    };
    let pushed = "Pushed 1 commit to #42 (Auto-fix)";
    app.run("glint.agent.toggleAutoFix");
    app.hide(&chat);
    let jobs: Value = serde_json::from_str(answers::JOBS).expect("the jobs");
    let mut jobs = jobs["jobs"].as_array().expect("a list").iter();
    let job = jobs.find(|job| job["id"] == answers::FAILED_JOB);
    let refused = Reply::json(401, r#"{"message":"Bad credentials"}"#);
    let answer = Reply::json(200, &job.expect("the failed job").to_string());
    let path = answers::job_path(answers::FAILED_JOB);
    hub.server.route_in_turn(&path, vec![refused, answer]);
    hub.has_checks(SHA, &[]);
    hub.answers(&answers::check_runs_path(SHA), 200, answers::CHECK_RUNS);
    app.minute();
    app.held("the refused sign-in", |app| !app.signed_in());
    assert!(app.fix_requests(&chat).is_empty());

    app.sign_in();
    says(pushed, 1, &mut app);
    let request = app.fix_requests(&chat).remove(0);
    let failed = "The checks of pull request #42 failed on a1b2c3d: test (macos-latest), Lint. ";
    assert!(request.starts_with(failed), "{request}");
    let worktree = app.worktree(&chat);
    assert_eq!(hub.tip(&branch), git(&worktree, &["rev-parse", "HEAD"]));
    let subject = git(&worktree, &["log", "-1", "--format=%s"]);
    assert_eq!(subject, "Fix CI: test (macos-latest), Lint");
    assert_eq!(git(&worktree, &["status", "--porcelain"]), "");
    (0..2).for_each(|_| app.next_minute(SHA, &hub));
    assert_eq!(app.fix_requests(&chat).len(), 1);

    let fails_again = |app: &mut App| {
        let head = hub.tip(&branch);
        hub.has_checks(&head, FAILED);
        hub.has_pull(&branch, "open", &head);
        app.minute();
    };
    for times in [2, 3] {
        fails_again(&mut app);
        says(pushed, times, &mut app);
    }
    fails_again(&mut app);
    let stopped = "Auto-fix stopped after 3 tries: the checks of #42 still fail.";
    says(stopped, 1, &mut app);
    app.next_minute(&hub.tip(&branch), &hub);
    assert_eq!(app.fix_requests(&chat).len(), 3);

    app.bring_to_front(&chat);
    assert_eq!(app.note_opens(pushed, &chat).as_deref(), Some(PAGE));
    let checks = format!("{PAGE}/checks");
    assert_eq!(app.note_opens(stopped, &chat), Some(checks));
}

/// Auto-fix waits while a card is open, while a turn runs and while the branch has work that GitHub
/// lacks. It pushes nothing when its turn was stopped or changed nothing, and says so.
#[gpui_kit::test]
fn auto_fix_knows_when_to_wait(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({}), cx);
    let turns = [
        vec![Step::Wait("go".into())],
        // Its first request is stopped: the stand-in reads that before the turn ends.
        vec![Step::Read],
        replies("Nothing to change."),
    ];
    let (chat, branch) = chat_with_pull("Wait for me", &turns, &hub, &mut app);
    app.run("glint.agent.toggleAutoFix");
    app.quiet();
    let waits = |what: &str, app: &mut App| {
        app.next_minute(SHA, &hub);
        assert!(
            app.fix_requests(&chat).is_empty(),
            "it does not wait for {what}"
        );
    };
    app.run("glint.agent.mergePullRequest");
    hub.has_checks(SHA, FAILED);
    waits("the card", &mut app);
    app.with(&chat, |chat, _, cx| {
        chat.send("Hold on", cx);
        chat.cancel_worktree_card(cx);
    });
    waits("the turn", &mut app);
    let worktree = app.worktree(&chat);
    std::fs::write(worktree.join("more.rs"), "more\n").expect("more.rs");
    fake::open_gate(&agent(&project, "Wait-for-me"), "go").expect("the gate");
    app.held("the turn's end", |app| {
        !app.runs(&chat) && app.pull_place(&chat) == Some(PUSH)
    });
    waits("the push", &mut app);

    let says = |note: &str, app: &mut App| {
        app.held(note, |app| app.notes(&chat).iter().any(|it| it == note));
    };
    git(&worktree, &["add", "-A"]);
    git(&worktree, &["commit", "-q", "-m", "More"]);
    app.pushes_by_hand(&chat);
    app.held("the request", |app| {
        app.fix_requests(&chat).len() == 1 && app.runs(&chat)
    });
    let pushed = hub.tip(&branch);
    app.with(&chat, |chat, _, cx| chat.stop(cx));
    says("Auto-fix pushed nothing: the turn was stopped.", &mut app);
    hub.has_checks(NEXT, FAILED);
    hub.has_pull(&branch, "open", NEXT);
    app.minute();
    let nothing = "Auto-fix pushed nothing: Claude Code changed no files.";
    says(nothing, &mut app);
    assert_eq!(app.note_opens(nothing, &chat).as_deref(), Some(PAGE));
    assert_eq!(app.fix_requests(&chat).len(), 2);
    assert_eq!(hub.tip(&branch), pushed);
}

/// What Auto-fix's turn changed waits for the person, as after Fix CI, once Auto-fix was turned off
/// or the pull request was merged meanwhile.
#[gpui_kit::test]
fn auto_fix_pushes_only_while_on_and_the_pull_request_is_open(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({}), cx);
    let turns = ["first", "second"].map(|name| {
        let mut turn = vec![Step::Wait(name.into())];
        turn.extend(writes(&format!("{name}.rs"), name));
        turn
    });
    let (chat, branch) = chat_with_pull("Off midway", &turns, &hub, &mut app);
    let worktree = app.worktree(&chat);
    let gates = agent(&project, "Off-midway");
    let toggle = |app: &mut App| app.run("glint.agent.toggleAutoFix");
    let requests = |count: usize, app: &mut App| {
        app.held("the request", |app| {
            app.fix_requests(&chat).len() == count && app.runs(&chat)
        });
    };
    hub.has_checks(SHA, FAILED);
    toggle(&mut app);
    requests(1, &mut app);
    let pushed = hub.tip(&branch);
    toggle(&mut app);
    fake::open_gate(&gates, "first").expect("the gate");
    app.held("the turn's end", |app| {
        !app.runs(&chat) && app.pull_place(&chat) == Some(PUSH)
    });
    app.next_minute(SHA, &hub);
    assert_eq!(hub.tip(&branch), pushed);
    let changed = |app: &mut App| {
        app.quiet();
        git(&worktree, &["status", "--porcelain"])
    };
    assert_eq!(changed(&mut app), "?? first.rs");

    git(&worktree, &["add", "-A"]);
    git(&worktree, &["commit", "-q", "-m", "By hand"]);
    app.pushes_by_hand(&chat);
    let pushed = hub.tip(&branch);
    hub.has_checks(NEXT, FAILED);
    hub.has_pull(&branch, "open", NEXT);
    toggle(&mut app);
    app.minute();
    requests(2, &mut app);
    hub.has_pull(&branch, "merged", NEXT);
    fake::open_gate(&gates, "second").expect("the gate");
    app.held("why nothing was pushed", |app| {
        let merged = "Auto-fix pushed nothing: #42 was merged.".to_owned();
        app.notes(&chat).contains(&merged)
    });
    assert_eq!(hub.tip(&branch), pushed);
    assert_eq!(changed(&mut app), "?? second.rs");
}

// ----- merging it -----

/// The merges GitHub is asked for: each by `method`, at the commit `sha`.
fn merge(method: &str, sha: &str) -> Value {
    json!({ "merge_method": method, "sha": sha })
}

/// What the chat says once #42 is in `main`.
const MERGED: &str = "Merged pull request #42 into main · 9c1d2e4";

impl App<'_> {
    /// Opens the card that merges the pull request of the chat in front, and waits until its
    /// buttons are `buttons` and Cancel.
    fn merge_pull_card(&mut self, buttons: &[&str], chat: &Chat) {
        self.run("glint.agent.mergePullRequest");
        self.merge_pull_offers(buttons, chat);
    }

    fn merge_pull_offers(&mut self, buttons: &[&str], chat: &Chat) {
        let buttons = [buttons, &["Cancel"]].concat();
        self.held(buttons[0], |app| {
            app.card(chat).is_some_and(|card| card.buttons == buttons)
        });
    }

    /// The merge that waits for the checks.
    fn waiting_merge(&mut self, chat: &Chat) -> Option<MergeWait> {
        chat.read_with(self.cx, |chat, _| chat.auto_merge())
    }

    fn picks_method(&mut self, method: &str) {
        common::click("agent-merge-method", self.cx);
        common::choose(method, self.cx);
    }
}

/// While the checks run, #42 can be merged when they pass, in a way the repository allows. The way
/// is the one of the settings, or the one that is picked, which they keep. The chat says that the
/// merge waits, keeps it when it closes, and can cancel it.
#[gpui_kit::test]
fn merge_when_ready_waits_for_the_checks(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({}), cx);
    let mut repository: Value = serde_json::from_str(answers::REPOSITORY).expect("the repository");
    repository["allow_squash_merge"] = false.into();
    hub.answers(&answers::repository_path(), 200, &repository.to_string());
    hub.has_checks(SHA, RUNNING);
    let (chat, branch) = chat_with_pull("Merge when ready", &[], &hub, &mut app);
    hub.can_merge(&branch, SHA, true, "unstable");
    let buttons = ["Merge When Ready", "Merge Now"];
    let offers = |methods: &[MergeMethod], picked: MergeMethod, app: &mut App| {
        app.held("the methods", |app| {
            let shown = chat.read_with(app.cx, |chat, _| chat.merge_card_methods());
            shown == Some((methods.to_vec(), picked))
        });
    };
    app.merge_pull_card(&buttons, &chat);
    let allowed = [MergeMethod::Merge, MergeMethod::Rebase];
    offers(&allowed, MergeMethod::Merge, &mut app);
    let card = app.card(&chat).expect("the card");
    assert_eq!(card.title, "Merge #42 into main when its checks pass");
    let lines = [
        "glinthq/glint",
        "Checks on a1b2c3d: 1 running",
        "Method: Create a merge commit",
    ];
    assert_eq!(card.lines, lines);
    app.press("Cancel", &chat);

    hub.answers(&answers::repository_path(), 200, answers::REPOSITORY);
    let settings = json!({ "glint.agent.pullRequestMergeMethod": "rebase" });
    common::settings(&settings.to_string(), app.cx);
    app.merge_pull_card(&buttons, &chat);
    offers(&MergeMethod::ALL, MergeMethod::Rebase, &mut app);
    app.picks_method("Squash and merge");
    app.press("Merge When Ready", &chat);
    assert_eq!(app.card(&chat), None);
    let method = MergeMethod::Squash;
    let waits = Some(MergeWait { number: 42, method });
    assert_eq!(app.waiting_merge(&chat), waits);
    app.until("the kept method", |app| {
        app.settings()["glint.agent.pullRequestMergeMethod"] == "squash"
    });
    let on = "Auto-merge is on for #42.";
    assert_eq!(app.notes(&chat).last().map(String::as_str), Some(on));
    assert_eq!(app.note_opens(on, &chat).as_deref(), Some(PAGE));
    assert!(app.draws("agent-worktree-auto-merge"));
    let line = chat.read_with(app.cx, |chat, _| chat.auto_merge_line());
    let says = "Glint merges #42 into main (Squash and merge) when its checks pass, while Glint \
                is open.";
    assert_eq!(line.as_deref(), Some(says));
    let kept =
        |app: &mut App| chat.read_with(app.cx, |chat, _| chat.saved_state())["autoMerge"].clone();
    let merge = json!({ "number": 42, "method": "squash" });
    assert_eq!(kept(&mut app), merge);
    app.next_minute(SHA, &hub);
    assert!(hub.merges().is_empty());
    assert_eq!(app.waiting_merge(&chat), waits);

    app.run("glint.agent.cancelAutoMerge");
    assert_eq!(app.waiting_merge(&chat), None);
    let off = "Auto-merge of #42 is off.";
    assert_eq!(app.notes(&chat).last().map(String::as_str), Some(off));
    assert_eq!(app.note_opens(off, &chat).as_deref(), Some(PAGE));
    assert_eq!(kept(&mut app), Value::Null);
    assert!(!app.draws("agent-worktree-auto-merge"));
}

/// A merge that waits goes when the checks of the head commit pass, by its method. It outlasts
/// checks that fail, a head that moved and a chat that closed and came back. GitHub's refusal ends
/// it, in GitHub's words, and so does a pull request that was closed.
#[gpui_kit::test]
fn glint_merges_when_the_checks_pass(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({}), cx);
    hub.has_checks(SHA, RUNNING);
    let (chat, branch) = chat_with_pull("Merge it", &[], &hub, &mut app);
    let runs = || {
        hub.has_checks(SHA, RUNNING);
        hub.can_merge(&branch, SHA, true, "unstable");
    };
    let pass = || {
        hub.has_checks(SHA, PASSED);
        hub.can_merge(&branch, SHA, true, "clean");
    };
    let wait = |app: &mut App| {
        app.merge_pull_card(&["Merge When Ready", "Merge Now"], &chat);
        app.press("Merge When Ready", &chat);
        assert!(app.waiting_merge(&chat).is_some());
    };
    runs();
    wait(&mut app);
    hub.has_checks(SHA, FAILED);
    app.next_minute(SHA, &hub);
    assert!(hub.merges().is_empty() && app.waiting_merge(&chat).is_some());

    pass();
    hub.merges_with(409, answers::HEAD_CHANGED);
    app.next_minute(SHA, &hub);
    app.held("the merge", |_| hub.merges().len() == 1);
    app.quiet();
    assert_eq!(hub.merges(), [merge("squash", SHA)]);
    assert!(app.errors(&chat).is_empty() && app.waiting_merge(&chat).is_some());
    hub.merges_with(405, answers::NOT_MERGEABLE);
    app.minute();
    app.held("the refusal", |app| app.waiting_merge(&chat).is_none());
    let refusal = "Glint could not merge #42: Pull Request is not mergeable";
    assert_eq!(app.errors(&chat), [refusal]);

    runs();
    app.next_minute(SHA, &hub);
    wait(&mut app);
    let notes = app.notes(&chat);
    hub.has_pull(&branch, "closed", SHA);
    app.minute();
    app.held("the closed one", |app| app.waiting_merge(&chat).is_none());
    assert_eq!(app.notes(&chat), notes);

    hub.has_pull(&branch, "open", SHA);
    app.minute();
    app.held("#42 again", |app| app.pull_place(&chat) == Some(VIEW));
    app.merge_pull_card(&["Merge When Ready", "Merge Now"], &chat);
    app.picks_method("Rebase and merge");
    app.press("Merge When Ready", &chat);
    let chat = app.reopen(chat);
    let method = MergeMethod::Rebase;
    let waits = Some(MergeWait { number: 42, method });
    assert_eq!(app.waiting_merge(&chat), waits);
    pass();
    hub.merges_with(200, answers::MERGED);
    app.minute();
    app.held("merged", |app| {
        app.notes(&chat).iter().any(|it| it == MERGED)
    });
    assert_eq!(app.note_opens(MERGED, &chat).as_deref(), Some(PAGE));
    assert_eq!(app.waiting_merge(&chat), None);
    assert_eq!(hub.merges()[2..], [merge("rebase", SHA)]);
}

/// With checks that passed, or none at all, #42 is merged at once. While they run, Merge Now does
/// it.
#[gpui_kit::test]
fn merge_at_once(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({}), cx);
    hub.has_checks(SHA, PASSED);
    let (chat, branch) = chat_with_pull("Merge at once", &[], &hub, &mut app);
    hub.can_merge(&branch, SHA, true, "clean");
    hub.merges_with(200, answers::MERGED);
    let merged = |times: usize, app: &mut App| {
        app.held("merged", |app| {
            let notes = app.notes(&chat);
            notes.iter().filter(|note| *note == MERGED).count() == times
        });
    };
    app.merge_pull_card(&["Merge"], &chat);
    let card = app.card(&chat).expect("the card");
    assert_eq!(card.title, "Merge #42 into main");
    let lines = [
        "glinthq/glint",
        "Checks on a1b2c3d: 1 passed",
        "Method: Squash and merge",
    ];
    assert_eq!(card.lines, lines);
    app.press("Merge", &chat);
    merged(1, &mut app);
    assert_eq!(app.card(&chat), None);

    // The branch went on after GitHub's answer: #42 is open, and nothing checked its new head.
    hub.has_checks(NEXT, &[]);
    hub.has_pull(&branch, "open", NEXT);
    hub.can_merge(&branch, NEXT, true, "clean");
    app.next_minute(NEXT, &hub);
    app.merge_pull_card(&["Merge"], &chat);
    let card = app.card(&chat).expect("the card");
    assert_eq!(card.lines[1], "No checks ran on b2c3d4e.");
    hub.has_checks(NEXT, RUNNING);
    hub.can_merge(&branch, NEXT, true, "unstable");
    app.minute();
    app.merge_pull_offers(&["Merge When Ready", "Merge Now"], &chat);
    app.press("Merge Now", &chat);
    merged(2, &mut app);
    let merges = [merge("squash", SHA), merge("squash", NEXT)];
    assert_eq!(hub.merges(), merges);
}

/// The card says what stands in the way of the merge, and offers the way out. Nothing is merged
/// meanwhile.
#[gpui_kit::test]
fn what_stands_in_the_way_of_merging_a_pull_request(cx: &mut TestAppContext) {
    let project = project();
    let hub = Hub::new(&project);
    let mut app = hub.open(&project, json!({}), cx);
    hub.has_checks(SHA, PASSED);
    let (chat, branch) = chat_with_pull("In the way", &[], &hub, &mut app);
    hub.can_merge(&branch, SHA, true, "clean");
    app.merge_pull_card(&["Merge"], &chat);
    let (checks, blocker) = ("agent-merge-card-checks", "agent-merge-card-blocker");
    assert_eq!([checks, blocker].map(|it| app.draws(it)), [true, false]);
    let says = |line: &str, buttons: &[&str], app: &mut App| {
        app.held(line, |app| {
            let card = app.card(&chat).expect("the card");
            card.lines.iter().any(|it| it == line) && card.buttons == buttons
        });
        assert!(app.draws(blocker), "{line}");
    };

    app.commits_more(&chat);
    let push = "Push to #42 first: the merge takes what GitHub has.";
    says(push, &["Push to #42", "Cancel"], &mut app);
    app.press("Push to #42", &chat);
    let form = app.card_with("Push", &chat);
    assert_eq!(form.title, "Push to #42 · Keep the caret solid");
    app.press("Push", &chat);
    app.held("the push", |app| app.pull_place(&chat) == Some(VIEW));

    app.merge_pull_card(&["Merge"], &chat);
    hub.can_merge(&branch, SHA, false, "dirty");
    app.minute();
    let view = ["View on GitHub", "Cancel"];
    says("#42 has conflicts with main.", &view, &mut app);
    app.press("View on GitHub", &chat);
    assert_eq!(app.cx.opened_url().as_deref(), Some(PAGE));
    hub.can_merge(&branch, SHA, true, "clean");
    hub.has_pull(&branch, "draft", SHA);
    app.minute();
    let draft = "#42 is a draft. Mark it ready for review on GitHub first.";
    says(draft, &view, &mut app);
    hub.has_pull(&branch, "open", SHA);
    app.minute();
    app.merge_pull_offers(&["Merge"], &chat);

    hub.answers(&answers::repository_path(), 200, &read_only());
    app.press("Cancel", &chat);
    app.run("glint.agent.mergePullRequest");
    let reads = "Your account can read glinthq/glint but not write to it, so it cannot merge pull \
                 requests.";
    says(reads, &["Cancel"], &mut app);
    app.sign_out();
    let sign_in = "Sign in to GitHub to merge #42.";
    says(sign_in, &["Sign In", "Cancel"], &mut app);
    assert!(!app.draws(checks));
    app.press("Sign In", &chat);
    let asked = app.act(|ws, _, _| ws.github_sign_in().is_some());
    assert!(asked && hub.merges().is_empty());
}
