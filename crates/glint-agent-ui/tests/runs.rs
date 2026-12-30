//! One request to several agents, in the chat view: the place menu's third row, the runs line under
//! the field, the runs strip and the runs kept for next time.
//!
//! The projects are throwaway git repositories; the agents are the stand-in CLIs of
//! `glint_agent::fake`.

use crate::common;

use std::path::Path;
use std::time::Duration;

#[cfg(unix)]
use common::with_window;
use common::{frame, open, record, until};
use glint_agent::Agent;
// The stand-in CLI is a shell script: the tests that start an agent run on Unix only.
#[cfg(unix)]
use glint_agent::EntryKind;
#[cfg(unix)]
use glint_agent::fake::{self, Step};
use glint_agent_ui::agent::{
    AgentEvent, AgentView, Place, RunPick, WorktreeOptions, set_kept_runs,
};
#[cfg(unix)]
use glint_agent_ui::agent::{RunState, RunsRequest};
use glint_tools::test_support::{TempDir, git, git_options, init_repo, write};
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};

fn folder() -> TempDir {
    TempDir::new("runs").expect("a folder")
}

/// A repository with one commit on main.
fn repository() -> TempDir {
    let folder = folder();
    let root = folder.path();
    init_repo(root).expect("a repository");
    write(root, "src/lib.rs", "pub fn a() {}\n").expect("a file");
    git(root, &["add", "-A"]).expect("git add");
    git(root, &["commit", "-q", "-m", "init"]).expect("git commit");
    folder
}

/// The start of the commit `root` stands on.
fn head(root: &Path) -> String {
    let head = git(root, &["rev-parse", "--short=7", "HEAD"]);
    head.expect("a commit").trim().to_owned()
}

fn options() -> WorktreeOptions {
    WorktreeOptions {
        git: git_options(),
        ..Default::default()
    }
}

/// A blank chat in `root`, with `kept` as `glint.agent.worktree` says.
fn open_chat(
    cx: &mut TestAppContext,
    root: &Path,
    kept: Place,
) -> (AnyWindowHandle, Entity<AgentView>) {
    cx.executor().allow_parking();
    let root = root.to_path_buf();
    let (window, view) = open(cx, move |window, cx| {
        let mut view = AgentView::new(Some(root), "/nonexistent/claude", window, cx);
        view.set_worktree_options(options(), kept, cx);
        view
    });
    settle_chat(cx, window, &view);
    (window, view)
}

fn settle_chat(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<AgentView>) {
    for _ in 0..5 {
        cx.run_until_parked();
        cx.update(|cx| view.update(cx, |view, cx| view.pump(cx)));
        frame(cx, window);
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A stand-in Claude Code that answers one message with `steps`, then a result.
#[cfg(unix)]
fn stand_in(dir: &Path, reply: &[Step], finish: bool) -> String {
    let mut steps = vec![
        Step::Read,
        fake::initialized(),
        fake::session_started("wt-chat"),
        Step::Read,
    ];
    steps.extend_from_slice(reply);
    if finish {
        steps.push(Step::Say(
            r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#.into(),
        ));
    }
    fake::write(dir, &steps)
        .expect("the stand-in")
        .display()
        .to_string()
}

/// Sends `text` from the chat's field.
#[cfg(unix)]
fn send(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<AgentView>,
    program: &str,
    text: &str,
) {
    let program = program.to_string();
    let text = text.to_string();
    with_window(cx, window, view, move |view, window, cx| {
        view.set_program(&program, window, cx);
        view.insert_into_prompt(&text, window, cx);
        view.submit(window, cx);
    });
}

fn pick(agent: Agent, model: &str) -> RunPick {
    RunPick {
        agent,
        model: model.to_owned(),
    }
}

fn line(cx: &mut TestAppContext, view: &Entity<AgentView>) -> glint_agent_ui::agent::RunsLineText {
    cx.update(|cx| view.read(cx).runs_line(cx))
        .expect("the runs line")
}

fn chips(cx: &mut TestAppContext, view: &Entity<AgentView>) -> Vec<String> {
    line(cx, view)
        .chips
        .into_iter()
        .map(|(label, _)| label)
        .collect()
}

#[gpui_kit::test]
fn the_runs_line(cx: &mut TestAppContext) {
    let project = repository();
    let (window, view) = open_chat(cx, project.path(), Place::Local);
    let rows = cx.update(|cx| view.read(cx).where_rows());
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[2].label, "Several Agents");
    assert!(rows[2].dimmed.is_none());
    assert_eq!(cx.update(|cx| view.read(cx).runs_line(cx)), None);

    cx.update(|cx| view.update(cx, |view, cx| view.pick_runs(cx)));
    frame(cx, window);
    let rows = cx.update(|cx| view.read(cx).where_rows());
    assert!(rows[2].ticked && !rows[1].ticked && !rows[0].ticked);
    assert_eq!(
        cx.update(|cx| view.read(cx).where_label()),
        "Several Agents"
    );
    // The chat's own agent first, then the next agent of the list (nothing kept yet).
    assert_eq!(
        chips(cx, &view),
        ["Claude Code · Default", "Codex · Default"]
    );
    let first = line(cx, &view);
    assert!(
        first.chips.iter().all(|(_, removable)| !removable),
        "two at least"
    );
    assert_eq!(first.add_dimmed, None);
    // + Add lists the agents with their models.
    assert!(
        first
            .add_rows
            .iter()
            .any(|row| row.starts_with("Claude Code · "))
    );
    assert!(first.add_rows.iter().any(|row| row.starts_with("Codex · ")));
    // An agent that cannot start is listed once, marked as the agent cards mark it (the
    // owner's decision, 2026-12-14): this chat's Claude Code is not installed.
    cx.update(|cx| view.read(cx).check_installed());
    until(cx, window, &view, "Claude Code looked for", |view, _| {
        view.is_missing(Agent::Claude)
    });
    let rows = cx.update(|cx| view.read(cx).add_rows(cx));
    let claude: Vec<&String> = rows
        .iter()
        .filter(|row| row.starts_with("Claude Code · "))
        .collect();
    assert_eq!(claude, ["Claude Code · Not installed"]);
    let starts = format!("Starts 2 worktrees from main at {}", head(project.path()));
    assert_eq!(
        cx.update(|cx| view.read(cx).start_note_text(cx)),
        Some(starts)
    );

    for _ in 0..3 {
        cx.update(|cx| view.update(cx, |view, cx| view.add_run(pick(Agent::Claude, "opus"), cx)));
    }
    let full = line(cx, &view);
    assert_eq!(full.chips.len(), 4, "four at most");
    assert_eq!(full.add_dimmed.as_deref(), Some("Four runs at most."));
    assert_eq!(
        full.chips
            .iter()
            .map(|(_, removable)| *removable)
            .collect::<Vec<_>>(),
        [false, true, true, true],
        "the chat's own run has no ×"
    );
    cx.update(|cx| view.update(cx, |view, cx| view.drop_run(1, cx)));
    assert_eq!(line(cx, &view).chips.len(), 3);
    assert_eq!(line(cx, &view).add_dimmed, None);
    // What is not committed stays in the project, as Worktree's note says it.
    write(project.path(), "notes.md", "draft\n").expect("a file");
    cx.update(|cx| view.update(cx, |view, cx| view.git_changed(cx)));
    until(cx, window, &view, "the note read again", |view, cx| {
        view.start_note_text(cx)
            .is_some_and(|note| note.ends_with(" · 1 uncommitted change stays in the project"))
    });

    // Local leaves several agents.
    cx.update(|cx| view.update(cx, |view, cx| view.pick_place(Place::Local, cx)));
    assert_eq!(cx.update(|cx| view.read(cx).runs_line(cx)), None);

    // Outside a repository the row is dimmed, with Worktree's reason.
    let plain = folder();
    let (_, view) = open_chat(cx, plain.path(), Place::Local);
    let rows = cx.update(|cx| view.read(cx).where_rows());
    assert_eq!(
        rows[2].dimmed.as_deref(),
        Some("The project is not a git repository.")
    );
    cx.update(|cx| view.update(cx, |view, cx| view.pick_runs(cx)));
    assert_eq!(cx.update(|cx| view.read(cx).runs_line(cx)), None);
}

#[gpui_kit::test]
fn the_runs_are_kept(cx: &mut TestAppContext) {
    let project = repository();
    let (_, view) = open_chat(cx, project.path(), Place::Local);
    let events = record::<AgentView, AgentEvent>(cx, &view);
    cx.update(|cx| view.update(cx, |view, cx| view.pick_runs(cx)));
    cx.update(|cx| view.update(cx, |view, cx| view.add_run(pick(Agent::Cursor, ""), cx)));
    let picked = events
        .borrow()
        .iter()
        .rev()
        .find_map(|event| match event {
            AgentEvent::RunsPicked(runs) => Some(runs.clone()),
            _ => None,
        })
        .expect("the host is told");
    assert_eq!(
        picked.iter().map(|run| run.agent).collect::<Vec<_>>(),
        [Agent::Claude, Agent::Codex, Agent::Cursor]
    );
    // The host keeps them; the next chat starts with them after its own.
    cx.update(|cx| set_kept_runs(picked, cx));
    let (_, next) = open_chat(cx, project.path(), Place::Local);
    cx.update(|cx| next.update(cx, |view, cx| view.pick_runs(cx)));
    assert_eq!(
        chips(cx, &next),
        [
            "Claude Code · Default",
            "Codex · Default",
            "Cursor · Default"
        ]
    );
    // From a Codex chat the kept Codex run is its own; the others keep their order.
    let (codex_window, codex) = open_chat(cx, project.path(), Place::Local);
    gpui_kit::AppContext::update_window(cx, codex_window, |_, window, cx| {
        codex.update(cx, |view, cx| view.set_agent(Agent::Codex, window, cx))
    })
    .expect("the window");
    cx.update(|cx| codex.update(cx, |view, cx| view.pick_runs(cx)));
    assert_eq!(
        chips(cx, &codex),
        [
            "Codex · Default",
            "Claude Code · Default",
            "Cursor · Default"
        ]
    );
}

/// Run 1 sends, the host opens run 2 with what it asked; both work, each in its own worktree, and
/// the strip follows them.
#[cfg(unix)]
#[gpui_kit::test]
fn the_runs_strip(cx: &mut TestAppContext) {
    let project = repository();
    let one = folder();
    let two = folder();
    let (window, first) = open_chat(cx, project.path(), Place::Local);
    let events = record::<AgentView, AgentEvent>(cx, &first);
    cx.update(|cx| first.update(cx, |view, cx| view.pick_runs(cx)));
    // The same agent twice.
    cx.update(|cx| first.update(cx, |view, cx| view.add_run(pick(Agent::Claude, ""), cx)));
    cx.update(|cx| first.update(cx, |view, cx| view.drop_run(1, cx)));
    let program = stand_in(one.path(), &[], true);
    send(cx, window, &first, &program, "Fix the caret blink");
    let request: RunsRequest = events
        .borrow()
        .iter()
        .find_map(|event| match event {
            AgentEvent::StartRuns(request) => Some(request.clone()),
            _ => None,
        })
        .expect("the host is asked to open the other runs");
    assert_eq!(request.picks.len(), 2);
    assert_eq!(request.message, "Fix the caret blink");

    // The host's part: a chat for run 2.
    let (window_two, second) = open_chat(cx, project.path(), Place::Local);
    let program_two = stand_in(two.path(), &[], true);
    with_window(cx, window_two, &second, move |view, window, cx| {
        view.set_program(&program_two, window, cx);
        view.start_run(&request, 1, cx);
    });
    let second_events = record::<AgentView, AgentEvent>(cx, &second);
    for (view, win) in [(&first, window), (&second, window_two)] {
        until(cx, win, view, "the run's turn", |view, _| {
            view.run_state() == RunState::Done
        });
    }
    for name in ["fix-the-caret-blink-claude", "fix-the-caret-blink-claude-2"] {
        let worktree = project.path().join(".glint/worktrees").join(name);
        assert!(worktree.is_dir(), "{name}");
    }

    let strip = cx
        .update(|cx| first.read(cx).runs_strip(cx))
        .expect("the strip");
    assert_eq!(strip.label, "Run 1 of 2");
    assert_eq!(
        strip
            .chips
            .iter()
            .map(|(_, state, current)| (*state, *current))
            .collect::<Vec<_>>(),
        [(RunState::Done, true), (RunState::Done, false)]
    );
    let strip = cx
        .update(|cx| second.read(cx).runs_strip(cx))
        .expect("the strip");
    assert_eq!(strip.label, "Run 2 of 2");
    // A chip brings that run's chat to the front.
    cx.update(|cx| first.update(cx, |view, cx| view.show_run(1, cx)));
    assert!(second_events.borrow().contains(&AgentEvent::BringToFront));
    // Compare asks the host for the group's tab.
    cx.update(|cx| first.update(cx, |view, cx| view.compare_runs(cx)));
    assert!(
        events
            .borrow()
            .iter()
            .any(|event| matches!(event, AgentEvent::CompareRuns { .. }))
    );
}

/// Sent as the chat opens, before the background read of where the runs start has ended, a
/// request waits for it: every run starts from that commit, and the Compare tab names it. Where
/// no worktree can be made (not a repository) it goes to no agent, not to one in the folder: the
/// chat says why and the field gets the text back.
#[cfg(unix)]
#[gpui_kit::test]
fn a_request_sent_before_the_start_point_is_read(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (project, plain) = (repository(), folder());
    let named = format!("2 runs from main at {}", head(project.path()));
    let asked = "Fix the caret blink";
    let refused = "Not sent to several agents: The project is not a git repository.";
    for (place, runs, says, draft) in [
        (&project, Some(named), asked, ""),
        (&plain, None, refused, asked),
    ] {
        let agent = folder();
        let program = stand_in(agent.path(), &[], true);
        let root = place.path().to_path_buf();
        let (window, chat) = open(cx, move |window, cx| {
            let mut view = AgentView::new(Some(root), &program, window, cx);
            view.set_worktree_options(options(), Place::Local, cx);
            view.pick_runs(cx);
            view.send(asked, cx);
            view
        });
        let said = |view: &AgentView| {
            let entries = view.session().thread().entries().iter();
            let words = entries.filter_map(|entry| match &entry.kind {
                EntryKind::Notice { text, .. } | EntryKind::User { text, .. } => Some(text.clone()),
                _ => None,
            });
            words.collect::<Vec<_>>()
        };
        until(cx, window, &chat, "what came of it", |view, _| {
            !said(view).is_empty()
        });
        cx.read(|cx| {
            let view = chat.read(cx);
            let group = view.run_member().map(|member| member.group.clone());
            let header = group.and_then(|group| AgentView::compare_header(&group, cx));
            assert_eq!(header, runs);
            assert_eq!(said(view)[0], says);
            assert_eq!(view.draft(cx), draft);
        });
        if runs.is_none() {
            assert_eq!(fake::received(agent.path()).len(), 0, "no agent started");
        }
    }
}
