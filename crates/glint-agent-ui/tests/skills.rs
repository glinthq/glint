//! Skills in every agent's chat: a message that calls one goes with its text to an agent that does
//! not know the command, and the chat shows the person's words.
//!
//! The agents are the stand-ins of `glint_agent::fake` (shell scripts, so these tests run on
//! macOS and Linux). No home folder is read here: only the app says where it is.

#![cfg(unix)]

use crate::common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use common::{open, until, with_window};
use glint_agent::fake::{self, Step, codex as server};
use glint_agent::history::SessionSummary;
use glint_agent::{Agent, EntryKind};
use glint_agent_ui::agent::AgentView;
use glint_platform::timing::HANG_GUARD;
use glint_tools::agents::{self, AgentInfo, Agents};
use glint_tools::test_support::{TempDir, write};
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};
use serde_json::{Value, json};

/// A project with two skills, `implement` in `.claude/skills` and `build` in
/// `.agents/skills`, and a folder for the stand-in agent.
struct Place {
    root: PathBuf,
    bin: PathBuf,
    _dir: TempDir,
}

fn place() -> Place {
    let dir = TempDir::new("skills").expect("a folder");
    let root = dir.path().join("project");
    for (file, text) in [
        (
            ".claude/skills/implement/SKILL.md",
            "---\ndescription: Builds a spec\nargument-hint: <spec>\n---\nBuild $ARGUMENTS well.",
        ),
        (
            ".agents/skills/build/SKILL.md",
            "---\ndescription: Builds\n---\nCompile it.",
        ),
    ] {
        write(&root, file, text).expect("a skill");
    }
    Place {
        root,
        bin: dir.path().join("bin"),
        _dir: dir,
    }
}

fn open_chat(cx: &mut TestAppContext, place: &Place) -> (AnyWindowHandle, Entity<AgentView>) {
    cx.executor().allow_parking();
    let root = place.root.clone();
    let (window, view) = open(cx, move |window, cx| {
        AgentView::new(Some(root), "/nonexistent/claude", window, cx)
    });
    cx.run_until_parked();
    (window, view)
}

fn use_codex(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<AgentView>,
    program: &Path,
) {
    let program = program.display().to_string();
    with_window(cx, window, view, move |view, window, cx| {
        view.set_codex_program(&program, window, cx);
        view.set_agent(Agent::Codex, window, cx);
    });
}

/// Types `text` in the chat's field and sends it, as the person does.
fn send(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<AgentView>, text: &str) {
    let text = text.to_owned();
    with_window(cx, window, view, move |view, window, cx| {
        view.set_draft(&text, window, cx);
        view.submit(window, cx);
    });
}

/// What the person said, as the chat shows it.
fn said(view: &AgentView) -> Vec<String> {
    let entries = view.session().thread().entries().iter();
    entries
        .filter_map(|entry| match &entry.kind {
            EntryKind::User { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn turns_ended(view: &AgentView) -> usize {
    let entries = view.session().thread().entries().iter();
    entries
        .filter(|entry| matches!(entry.kind, EntryKind::TurnEnd(_)))
        .count()
}

/// The texts of the messages the stand-in in `dir` read, whichever protocol it speaks.
fn sent(dir: &Path) -> Vec<String> {
    fake::received(dir)
        .iter()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|line| {
            let text = match (line["method"].as_str(), line["type"].as_str()) {
                (Some("turn/start"), _) => &line["params"]["input"][0]["text"],
                (Some("session/prompt"), _) => &line["params"]["prompt"][0]["text"],
                (_, Some("user")) => &line["message"]["content"],
                _ => return None,
            };
            text.as_str().map(str::to_owned)
        })
        .collect()
}

/// A stand-in Codex that takes `turns` messages.
fn codex(dir: &Path, turns: usize) -> PathBuf {
    let mut steps = server::handshake(true);
    steps.push(server::request_of("thread/start"));
    steps.push(server::answer_last(
        r#"{"thread":{"id":"th-1"},"model":"gpt-6-luna","modelProvider":"openai"}"#,
    ));
    for turn in 1..=turns {
        let id = format!("turn-{turn}");
        steps.extend(server::next_turn(&id));
        steps.push(Step::Wait(id.clone()));
        steps.extend(server::turn_ended(&id));
    }
    steps.push(Step::Read);
    fake::write(dir, &steps).expect("the stand-in")
}

fn rows(cx: &mut TestAppContext, view: &Entity<AgentView>) -> Vec<(String, Vec<String>)> {
    cx.update(|cx| {
        let sections = view.read(cx).slash_sections(cx);
        sections
            .into_iter()
            .map(|section| {
                let rows = section.rows.into_iter().map(|row| row.title).collect();
                (section.title, rows)
            })
            .collect()
    })
}

#[gpui_kit::test]
fn codex_gets_the_skill(cx: &mut TestAppContext) {
    let place = place();
    let program = codex(&place.bin, 1);
    fake::open_gate(&place.bin, "turn-1").expect("the gate");
    let (window, view) = open_chat(cx, &place);
    use_codex(cx, window, &view, &program);
    // The "/" list names both before one is sent.
    with_window(cx, window, &view, |view, window, cx| {
        view.set_draft("/", window, cx)
    });
    until(cx, window, &view, "the skills", |view, _| {
        view.session().skills().count() == 2
    });
    // Codex's own commands are a section before it.
    let sections = rows(cx, &view);
    let skills = sections.iter().find(|(title, _)| title == "Skills");
    assert_eq!(
        *skills.expect("the skills have a section"),
        (
            "Skills".to_owned(),
            vec!["/implement".to_owned(), "/build".to_owned()]
        )
    );
    // Edited since: what goes is the file as it is now.
    let file = place.root.join(".claude/skills/implement/SKILL.md");
    std::fs::write(file, "Make $ARGUMENTS well.").expect("SKILL.md");
    send(cx, window, &view, "/implement 12 now");
    // Shown at once, and the chat counts as busy until it goes.
    cx.update(|cx| {
        assert_eq!(said(view.read(cx)), ["/implement 12 now"]);
        assert!(view.read(cx).messages_wait());
    });
    until(cx, window, &view, "the turn", |view, _| {
        turns_ended(view) == 1
    });
    let sent = sent(&place.bin);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains("Make 12 now well."), "{sent:?}");
    assert!(sent[0].contains(".claude/skills/implement"), "{sent:?}");
    assert!(!sent[0].starts_with('/'), "{sent:?}");
    cx.update(|cx| assert_eq!(said(view.read(cx)), ["/implement 12 now"]));
}

/// A queued call carries its skill when its turn comes; while it waits for the skill's text the
/// next queued message stays queued, for it has a turn of its own.
#[gpui_kit::test]
fn the_next_queued_message_waits_for_the_skill(cx: &mut TestAppContext) {
    let place = place();
    let mut steps = server::handshake(true);
    steps.push(server::request_of("thread/start"));
    steps.push(server::answer_last(
        r#"{"thread":{"id":"th-1"},"model":"gpt-6-luna","modelProvider":"openai"}"#,
    ));
    steps.extend(server::next_turn("turn-1"));
    steps.push(Step::Wait("turn-1".into()));
    steps.extend(server::turn_ended("turn-1"));
    // News that has the chat look at its queue again.
    steps.push(Step::Wait("news".into()));
    steps.push(server::notify(
        "warning",
        r#"{"threadId":"t","message":"News"}"#,
    ));
    for turn in ["turn-2", "turn-3"] {
        steps.extend(server::next_turn(turn));
        steps.extend(server::turn_ended(turn));
    }
    steps.push(Step::Read);
    let program = fake::write(&place.bin, &steps).expect("the stand-in");
    let (window, view) = open_chat(cx, &place);
    use_codex(cx, window, &view, &program);
    send(cx, window, &view, "hello");
    until(cx, window, &view, "the first turn", |view, _| {
        view.session().thread().is_running()
    });
    send(cx, window, &view, "/build");
    send(cx, window, &view, "then test it");
    fake::open_gate(&place.bin, "turn-1").expect("the gate");
    // In one go: the skill is read only once this ends.
    let bin = place.bin.clone();
    with_window(cx, window, &view, move |view, _, cx| {
        let started = Instant::now();
        while !view.messages_wait() {
            assert!(started.elapsed() < HANG_GUARD, "the call does not wait");
            std::thread::sleep(Duration::from_millis(5));
            view.pump(cx);
        }
        fake::open_gate(&bin, "news").expect("the gate");
        for _ in 0..60 {
            std::thread::sleep(Duration::from_millis(5));
            view.pump(cx);
        }
        assert_eq!(view.queued().len(), 1, "the next one stays queued");
    });
    until(cx, window, &view, "all turns", |view, _| {
        turns_ended(view) == 3
    });
    let sent = sent(&place.bin);
    assert!(sent[1].contains("Compile it."), "{sent:?}");
    assert_eq!(sent[2], "then test it");
    let words = ["hello", "/build", "then test it"];
    cx.update(|cx| assert_eq!(said(view.read(cx)), words));
}

/// No such skill, a path, or skills turned off: as typed, with nothing waited for. Turned off,
/// a chat forgets the skills it read, so a message sent again carries none; turned on, it
/// reads them.
#[gpui_kit::test]
fn off_the_message_goes_as_typed(cx: &mut TestAppContext) {
    let place = place();
    let program = codex(&place.bin, 3);
    for turn in ["turn-1", "turn-2", "turn-3"] {
        fake::open_gate(&place.bin, turn).expect("the gate");
    }
    let (window, view) = open_chat(cx, &place);
    use_codex(cx, window, &view, &program);
    for (turn, text) in ["/nothing here", "/usr/bin is empty"]
        .into_iter()
        .enumerate()
    {
        send(cx, window, &view, text);
        until(cx, window, &view, text, |view, _| {
            turns_ended(view) == turn + 1
        });
    }
    let skills = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        cx.update(|cx| view.read(cx).session().skills().count())
    };
    assert_eq!(skills(cx), 2);
    cx.update(|cx| glint_agent_ui::agent::skills::set_skills(false, cx));
    assert_eq!(skills(cx), 0);
    with_window(cx, window, &view, |view, window, cx| {
        view.set_draft("/", window, cx)
    });
    cx.run_until_parked();
    assert!(rows(cx, &view).iter().all(|(title, _)| title != "Skills"));
    send(cx, window, &view, "/build");
    until(cx, window, &view, "the last turn", |view, _| {
        turns_ended(view) == 3
    });
    assert_eq!(
        sent(&place.bin),
        ["/nothing here", "/usr/bin is empty", "/build"]
    );
    let turn = |on: bool, cx: &mut TestAppContext| {
        cx.update(|cx| glint_agent_ui::agent::skills::set_skills(on, cx))
    };
    turn(true, cx);
    assert_eq!(skills(cx), 2);
    // Off again while they are read.
    turn(false, cx);
    turn(true, cx);
    turn(false, cx);
    assert_eq!(skills(cx), 0);
}

#[gpui_kit::test]
fn an_acp_agent_gets_the_skill_but_its_own_command_as_typed(cx: &mut TestAppContext) {
    let place = place();
    let listed = json!({
        "sessionUpdate": "available_commands_update",
        "availableCommands": [{"name": "build", "description": "Its own"}],
    })
    .to_string();
    let program = fake::acp::responder(
        &place.bin,
        fake::acp::INITIALIZED,
        &[
            ("session/new", &[], r#"{"sessionId":"s"}"#),
            ("session/prompt", &[&listed], r#"{"stopReason":"end_turn"}"#),
        ],
    )
    .expect("the stand-in");
    let (window, view) = open_chat(cx, &place);
    let added = Agent::added("stand-in", "Stand-in");
    let folders = glint_agent::acp::prepare::Folders {
        cache: place.bin.join("cache"),
        state: place.bin.join("state"),
    };
    let command = program.display().to_string();
    with_window(cx, window, &view, move |view, window, cx| {
        agents::set_agents(
            Agents {
                added: vec![AgentInfo::added(
                    added,
                    None,
                    agents::monogram("Stand-in"),
                    glint_agent::acp::launch::ServerEntry {
                        name: Some("Stand-in".into()),
                        command: Some(command),
                        ..Default::default()
                    },
                )],
                folders: Some(folders),
                registry: "http://127.0.0.1:9/registry.json".into(),
                profiles: Vec::new(),
            },
            cx,
        );
        view.set_agent(added, window, cx);
    });
    send(cx, window, &view, "/implement 12");
    until(cx, window, &view, "the first turn", |view, _| {
        turns_ended(view) == 1 && !view.session().commands().is_empty()
    });
    send(cx, window, &view, "/build");
    until(cx, window, &view, "the second turn", |view, _| {
        turns_ended(view) == 2
    });
    let sent = sent(&place.bin);
    assert!(sent[0].contains("Build 12 well."), "{sent:?}");
    assert_eq!(sent[1], "/build");
    cx.update(|cx| assert_eq!(said(view.read(cx)), ["/implement 12", "/build"]));
}

/// Claude Code reads `.claude/skills` by itself, before it has listed its commands too; one of
/// `.agents/skills`, which it does not read, goes as text.
#[gpui_kit::test]
fn claude_code_keeps_its_own_skills(cx: &mut TestAppContext) {
    let result = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#;
    for (text, whole) in [("/implement 12", true), ("/build", false)] {
        let place = place();
        let steps = [
            Step::Read,
            fake::initialized(),
            fake::session_started("s-1"),
            Step::ReadFor(r#""type":"user""#.into()),
            Step::Say(result.into()),
            Step::Read,
        ];
        let program = fake::write(&place.bin, &steps).expect("the stand-in");
        let (window, view) = open_chat(cx, &place);
        let program = program.display().to_string();
        with_window(cx, window, &view, move |view, window, cx| {
            view.set_program(&program, window, cx)
        });
        send(cx, window, &view, text);
        until(cx, window, &view, text, |view, _| turns_ended(view) == 1);
        let sent = sent(&place.bin);
        if whole {
            assert_eq!(sent, [text]);
        } else {
            assert!(sent[0].contains("Compile it."), "{sent:?}");
        }
        cx.update(|cx| assert_eq!(said(view.read(cx)), [text]));
    }
}

/// A chat with a skill, opened again from Past Chats, shows the person's words.
#[gpui_kit::test]
fn a_chat_read_back_shows_the_words(cx: &mut TestAppContext) {
    let place = place();
    let skills = glint_agent::skills::read(&place.root, None, true);
    let skill = glint_agent::skills::find(&skills, "implement").expect("the skill");
    let text = skill.message("/implement 12", "12", true);
    let thread = json!({"thread": {"id": "th-1", "turns": [{"id": "turn-1", "status": "completed",
    "items": [
        {"type": "userMessage", "id": "u1", "content": [{"type": "text", "text": text}]},
        {"type": "agentMessage", "id": "m1", "text": "Done."},
    ]}]}});
    let program = server::responder(&place.bin, &[("thread/read", &thread.to_string())])
        .expect("the stand-in");
    let (window, view) = open_chat(cx, &place);
    use_codex(cx, window, &view, &program);
    let summary = SessionSummary {
        id: "th-1".into(),
        title: "/implement 12".into(),
        modified: UNIX_EPOCH,
        path: PathBuf::new(),
        agent: Agent::Codex,
        folder: PathBuf::new(),
        branch: None,
        profile: None,
        machine: None,
    };
    cx.update(|cx| view.update(cx, |view, cx| view.open_session(&summary, cx)));
    until(cx, window, &view, "the chat", |view, _| {
        !said(view).is_empty()
    });
    cx.update(|cx| assert_eq!(said(view.read(cx)), ["/implement 12"]));
    // The + menu lists them before a "/" is typed.
    until(cx, window, &view, "the skills", |view, _| {
        view.session().skills().count() == 2
    });
}
