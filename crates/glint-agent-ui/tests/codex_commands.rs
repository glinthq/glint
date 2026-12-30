//! `/compact`, `/review` and `/goal` in a Codex chat: what the chat asks Codex's server for, and
//! when.
//!
//! Codex is the stand-in of `glint_agent::fake` (a shell script, so these tests run on macOS
//! and Linux).

#![cfg(unix)]

use crate::common;

use std::path::PathBuf;

use common::{open, until, with_window};
use glint_agent::fake::{self, Step, codex as server};
use glint_agent::goal::GoalState;
use glint_agent::{Agent, EntryKind, FollowUp};
use glint_agent_ui::agent::queue::{Hint, set_follow_up};
use glint_agent_ui::agent::{AgentView, Place, WorktreeOptions};
use glint_tools::test_support::{TempDir, git, git_options, init_repo, write};
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};
use serde_json::{Value, json};

/// A repository with one commit on `trunk`, and a folder for the stand-in beside it.
struct Project(TempDir);

impl Project {
    fn new() -> Self {
        let project = Self(TempDir::new("codex-commands").expect("a folder"));
        let root = project.root();
        std::fs::create_dir_all(&root).expect("the project");
        init_repo(&root).expect("a repository");
        write(&root, "lib.rs", "pub fn a() {}\n").expect("a file");
        for args in [
            &["add", "-A"][..],
            &["commit", "-q", "-m", "init"],
            &["branch", "-m", "trunk"],
        ] {
            git(&root, args).expect("git");
        }
        project
    }

    fn root(&self) -> PathBuf {
        self.0.path().join("project")
    }

    fn agent(&self) -> PathBuf {
        self.0.path().join("agent")
    }
}

/// A Codex chat in `project`, whose server does `steps` once its thread is open.
fn codex_chat(
    cx: &mut TestAppContext,
    project: &Project,
    place: Place,
    steps: Vec<Step>,
) -> (AnyWindowHandle, Entity<AgentView>) {
    cx.executor().allow_parking();
    let mut all = server::handshake(true);
    all.push(server::request_of("thread/start"));
    all.push(server::answer_last(
        r#"{"thread":{"id":"th-1"},"model":"gpt-6-luna","modelProvider":"openai"}"#,
    ));
    all.extend(steps);
    all.push(Step::Read);
    let program = fake::write(&project.agent(), &all).expect("the stand-in");
    let root = project.root();
    let (window, view) = open(cx, move |window, cx| {
        let mut view = AgentView::new(Some(root), "/nonexistent/claude", window, cx);
        let options = WorktreeOptions {
            git: git_options(),
            ..WorktreeOptions::default()
        };
        view.set_worktree_options(options, place, cx);
        view.set_codex_program(&program.display().to_string(), window, cx);
        view.set_agent(Agent::Codex, window, cx);
        view
    });
    cx.run_until_parked();
    (window, view)
}

/// Types `text` in the field and presses Enter, or the other key.
fn send(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<AgentView>,
    text: &str,
    other: bool,
) {
    let text = text.to_owned();
    with_window(cx, window, view, move |view, window, cx| {
        view.set_draft(&text, window, cx);
        if other {
            assert!(view.send_other(window, cx), "{text}: a turn runs");
        } else {
            view.submit(window, cx);
        }
    });
}

/// The conversation, a line for each entry.
fn shown(view: &AgentView) -> Vec<String> {
    let entries = view.session().thread().entries().iter();
    entries
        .map(|entry| match &entry.kind {
            EntryKind::User { text, .. } => format!("person: {text}"),
            EntryKind::Text { text, .. } => format!("agent: {text}"),
            EntryKind::Notice { text, .. } => text.clone(),
            EntryKind::Tool(tool) => format!("step: {}", tool.name),
            EntryKind::TurnEnd(_) => "end".to_owned(),
            _ => "other".to_owned(),
        })
        .collect()
}

fn ends(view: &AgentView) -> usize {
    shown(view).iter().filter(|line| *line == "end").count()
}

/// The parameters of each `method` the server was asked for.
fn asked(project: &Project, method: &str) -> Vec<Value> {
    fake::received(&project.agent())
        .iter()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| line["method"] == method)
        .map(|line| line["params"].clone())
        .collect()
}

/// A whole review by the turn `id`.
fn a_review(id: &str) -> Vec<Step> {
    let mut steps = server::takes_settings();
    steps.extend(server::review_begins(id, "changes"));
    steps.extend(server::review_ends(id, "No bugs found."));
    steps.extend(server::turn_ended(id));
    steps
}

#[gpui_kit::test]
fn review_targets(cx: &mut TestAppContext) {
    let cases = [
        ("/review", json!({"type": "uncommittedChanges"})),
        (
            "/review trunk",
            json!({"type": "baseBranch", "branch": "trunk"}),
        ),
        (
            "/review gone",
            json!({"type": "custom", "instructions": "gone"}),
        ),
        (
            "/review trunk is what to compare with",
            json!({"type": "custom", "instructions": "trunk is what to compare with"}),
        ),
    ];
    let here = Project::new();
    let steps = (0..cases.len()).flat_map(|at| a_review(&format!("turn-{at}")));
    let (window, view) = codex_chat(cx, &here, Place::Local, steps.collect());
    for (at, (text, target)) in cases.iter().enumerate() {
        send(cx, window, &view, text, false);
        until(cx, window, &view, text, |view, _| ends(view) == at + 1);
        let reviews = asked(&here, "review/start");
        assert_eq!(reviews.len(), at + 1, "{text}");
        assert_eq!(&reviews[at]["target"], target, "{text}");
    }
    assert!(
        asked(&here, "turn/start").is_empty(),
        "no review is a message"
    );
}

/// In a worktree: against the branch it was made from, as a chat's first message.
#[gpui_kit::test]
fn review_targets_in_a_worktree(cx: &mut TestAppContext) {
    let project = Project::new();
    let mut steps = a_review("turn-1");
    steps.extend(a_review("turn-2"));
    let (window, view) = codex_chat(cx, &project, Place::Worktree, steps);
    send(cx, window, &view, "/review", false);
    until(cx, window, &view, "the first review", |view, _| {
        ends(view) == 1
    });
    // Codex compares with the branch by a diff that has no file git does not track: with one
    // there, the reviewer is told of both.
    let worktree = cx.update(|cx| view.read(cx).chat_worktree().cloned());
    let worktree = worktree.expect("the chat has a worktree");
    std::fs::write(worktree.path.join("new.rs"), "pub fn b() {}\n").expect("a file");
    send(cx, window, &view, "/review", false);
    until(cx, window, &view, "the second", |view, _| ends(view) == 2);
    let reviews = asked(&project, "review/start");
    assert_eq!(
        reviews[0]["target"],
        json!({"type": "baseBranch", "branch": "trunk"})
    );
    assert_eq!(reviews[1]["target"]["type"], "custom");
    let told = reviews[1]["target"]["instructions"]
        .as_str()
        .expect("words");
    assert!(
        told.contains("trunk") && told.contains("does not track"),
        "{told}"
    );
}

/// Codex would interrupt the turn for either.
#[gpui_kit::test]
fn commands_wait_for_the_turn(cx: &mut TestAppContext) {
    let project = Project::new();
    let mut steps = server::next_turn("turn-1");
    steps.push(Step::Wait("turn-1".into()));
    steps.extend(server::turn_ended("turn-1"));
    steps.extend(a_review("turn-2"));
    steps.extend(server::compacts("turn-3"));
    let (window, view) = codex_chat(cx, &project, Place::Local, steps);
    // Enter steers here, the other key queues: a command waits whichever is pressed.
    cx.update(|cx| set_follow_up(FollowUp::Steer, cx));
    send(cx, window, &view, "hello", false);
    until(cx, window, &view, "the turn", |view, _| {
        view.session().thread().is_running()
    });
    with_window(cx, window, &view, |view, window, cx| {
        view.set_draft("/review", window, cx);
        assert_eq!(view.hint(cx), Some(Hint::Waits));
    });
    send(cx, window, &view, "/review", false);
    send(cx, window, &view, "/compact", true);
    cx.update(|cx| {
        let waiting: Vec<_> = view.read(cx).queued().iter().map(|q| &q.text).collect();
        assert_eq!(waiting, ["/review", "/compact"]);
    });
    fake::open_gate(&project.agent(), "turn-1").expect("the gate");
    until(cx, window, &view, "all three turns", |view, _| {
        ends(view) == 3
    });
    cx.update(|cx| {
        assert_eq!(
            shown(view.read(cx)),
            [
                "person: hello",
                "end",
                "person: /review",
                "step: Review",
                "agent: No bugs found.",
                "end",
                "person: /compact",
                "Compacted on request",
                "end"
            ]
        );
    });
    for (method, times) in [
        ("turn/interrupt", 0),
        ("turn/steer", 0),
        ("turn/start", 1),
        ("review/start", 1),
        ("thread/compact/start", 1),
    ] {
        assert_eq!(asked(&project, method).len(), times, "{method}");
    }
}

/// Text after `/compact` is not Codex's, and a chat with nothing said has nothing to compact:
/// each says so.
#[gpui_kit::test]
fn compact_that_cannot_run_says_so(cx: &mut TestAppContext) {
    let project = Project::new();
    let (window, view) = codex_chat(cx, &project, Place::Worktree, Vec::new());
    send(cx, window, &view, "/compact keep the names", false);
    send(cx, window, &view, "/compact", false);
    cx.run_until_parked();
    cx.update(|cx| {
        let view = view.read(cx);
        assert_eq!(
            shown(view),
            ["/compact takes no text in Codex", "Nothing to compact yet"]
        );
        assert!(!view.session().thread().is_running());
        assert!(
            view.chat_worktree().is_none() && !view.messages_wait(),
            "no worktree is made for nothing"
        );
    });
}

/// A command that takes no files leaves what is attached in the field, whichever key sent it;
/// words after `/compact` stay too.
#[gpui_kit::test]
fn commands_leave_the_attachments(cx: &mut TestAppContext) {
    let project = Project::new();
    let mut steps = server::next_turn("turn-1");
    steps.push(Step::Wait("turn-1".into()));
    steps.extend(server::turn_ended("turn-1"));
    steps.extend(server::compacts("turn-2"));
    let (window, view) = codex_chat(cx, &project, Place::Local, steps);
    send(cx, window, &view, "hello", false);
    until(cx, window, &view, "the turn", |view, _| {
        view.session().thread().is_running()
    });
    let file = project.root().join("lib.rs");
    with_window(cx, window, &view, move |view, _, cx| {
        view.attach_paths([file], cx)
    });
    for (text, other, kept) in [
        ("/compact keep the names", true, "/compact keep the names"),
        ("/goal", true, ""),
        ("/goal clear", false, ""),
        ("/compact", false, ""),
    ] {
        send(cx, window, &view, text, other);
        cx.update(|cx| {
            let view = view.read(cx);
            assert_eq!(view.attachments().len(), 1, "{text}");
            assert_eq!(view.draft(cx), kept, "{text}");
        });
    }
    fake::open_gate(&project.agent(), "turn-1").expect("the gate");
    until(cx, window, &view, "the compaction", |view, _| {
        ends(view) == 2
    });
    cx.update(|cx| assert_eq!(view.read(cx).attachments().len(), 1, "after it ran"));
}

/// `/goal` sets a goal, says it and clears it, and `/goal edit` puts it back in the field. (Which
/// words clear it: `glint-agent`'s `codex/commands.rs`.)
#[gpui_kit::test]
fn goal_is_set_asked_edited_and_cleared(cx: &mut TestAppContext) {
    let project = Project::new();
    let goal = server::goal("green tests", "active");
    let steps = [
        server::takes_settings(),
        server::takes_goal("green tests", "active"),
        vec![
            server::own_turn("turn-1"),
            // `/goal` asks how it stands, in the middle of the turn.
            server::request_of("thread/goal/get"),
            server::answer_last(&format!(r#"{{"goal":{goal}}}"#)),
            server::request_of("thread/goal/clear"),
            server::answer_last(r#"{"cleared":true}"#),
            server::notify("thread/goal/cleared", r#"{"threadId":"th-1"}"#),
        ],
        server::turn_ended("turn-1"),
    ];
    let (window, view) = codex_chat(cx, &project, Place::Local, steps.concat());
    send(cx, window, &view, "/goal", false);
    cx.update(|cx| assert_eq!(shown(view.read(cx)), ["No goal set"]));
    send(cx, window, &view, "/goal green tests", false);
    until(cx, window, &view, "the goal's turn", |view, _| {
        view.session().thread().is_running() && shown(view).len() == 3
    });
    cx.update(|cx| {
        let goal = view.read(cx).session().thread().goal();
        let goal = goal.expect("the goal is set");
        let set = (goal.text.as_str(), goal.state);
        assert_eq!(set, ("green tests", GoalState::Active));
    });
    send(cx, window, &view, "/goal", false);
    until(cx, window, &view, "how it stands", |view, _| {
        shown(view).len() == 4
    });
    send(cx, window, &view, "/goal edit", false);
    cx.update(|cx| assert_eq!(view.read(cx).draft(cx), "/goal green tests"));
    send(cx, window, &view, "/goal clear", false);
    until(cx, window, &view, "the turn's end", |view, _| {
        ends(view) == 1
    });
    cx.update(|cx| {
        let view = view.read(cx);
        assert!(view.session().thread().goal().is_none());
        assert_eq!(
            shown(view),
            [
                "No goal set",
                "person: /goal green tests",
                "Goal set: green tests",
                "Goal: green tests (3m 12s, 12k tokens)",
                "Goal cleared: green tests",
                "end"
            ]
        );
    });
    let set = asked(&project, "thread/goal/set");
    assert_eq!(set.len(), 1);
    assert_eq!(set[0]["objective"], "green tests");
    for never in ["turn/start", "turn/interrupt"] {
        assert!(asked(&project, never).is_empty(), "{never}");
    }
}

/// A command written while a permission card is open runs, and answers nothing.
#[gpui_kit::test]
fn a_command_does_not_answer_the_card(cx: &mut TestAppContext) {
    let project = Project::new();
    let mut steps = server::next_turn("turn-1");
    steps.push(Step::Say(
        json!({"id": 900, "method": "item/commandExecution/requestApproval", "params": {
            "threadId": "th-1", "turnId": "turn-1", "itemId": "c1", "command": "make",
            "cwd": "/"}})
        .to_string(),
    ));
    let (window, view) = codex_chat(cx, &project, Place::Local, steps);
    with_window(cx, window, &view, |view, _, cx| view.ask_before_acting(cx));
    send(cx, window, &view, "build it", false);
    let asks = |view: &AgentView| !view.session().thread().pending_permissions().is_empty();
    until(cx, window, &view, "the card", |view, _| asks(view));
    send(cx, window, &view, "/review", false);
    cx.update(|cx| {
        assert!(asks(view.read(cx)), "the card is still open");
        assert_eq!(view.read(cx).queued().len(), 1);
    });
}
