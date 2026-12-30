//! The chat's goal over the field: the line, its buttons and keys, and what the agents are told.
//!
//! The agents are stand-ins of `glint_agent::fake` (shell scripts, so these tests run on macOS
//! and Linux).

#![cfg(unix)]

use crate::common;

use std::path::{Path, PathBuf};
use std::time::Instant;

use common::{frame, open, press, setup, type_text, with_window};
use glint_agent::fake::{self, Step, codex as server};
use glint_agent::{Agent, Decision, EntryKind, FollowUp, Profile};
use glint_agent_ui::agent::goal;
use glint_agent_ui::agent::queue::set_follow_up;
use glint_agent_ui::agent::{Activity, AgentView, GoalText};
use glint_tools::agents::{self, Agents};
use glint_tools::test_support::TempDir;
use gpui_kit::{
    AnyWindowHandle, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext, px, size,
};
use serde_json::{Value, json};

const RESULT: &str = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#;
const NEXT: &str = "Goes on with your next message";

struct Chat {
    window: AnyWindowHandle,
    view: Entity<AgentView>,
    dir: TempDir,
}

// ----- Claude Code's lines -----

fn told(text: &str) -> Step {
    Step::Say(
        json!({
            "type": "assistant",
            "local_command_run": { "command": "goal", "args": "" },
            "message": { "id": "local", "content": [{ "type": "text", "text": text }] },
        })
        .to_string(),
    )
}

fn not_yet(goal: &str, reason: &str) -> Step {
    Step::Say(
        json!({
            "type": "user", "isSynthetic": true, "goal_not_met": true,
            "message": { "role": "user", "content": [
                { "type": "text", "text": format!("Stop hook feedback:\n[{goal}]: {reason}") }
            ] },
        })
        .to_string(),
    )
}

/// The person's message is read, and its turn begins.
fn claude_reads() -> [Step; 2] {
    [
        Step::ReadFor(r#""type":"user""#.into()),
        fake::session_started("s-1"),
    ]
}

/// Claude Code takes `/goal <goal>`, and its turn begins.
fn claude_takes(goal: &str) -> Vec<Step> {
    let mut steps = vec![Step::Read, fake::initialized()];
    steps.extend(claude_reads());
    steps.push(told(&format!("Goal set: {goal}")));
    steps
}

/// The `nth` message with a name is `/goal clear`, and is done.
fn claude_clears(nth: usize, goal: &str) -> Vec<Step> {
    vec![
        Step::ReadFor("/goal clear".into()),
        Step::Say(format!(
            r#"{{"type":"command_lifecycle","command_uuid":"{{uuid:{nth}}}","state":"started"}}"#
        )),
        told(&format!("Goal cleared: {goal}")),
        Step::Say(format!(
            r#"{{"type":"result","subtype":"success","is_error":false,"num_turns":0,"local_command":"goal","user_message_uuids":["{{uuid:{nth}}}"]}}"#
        )),
    ]
}

/// A line of Claude Code's record.
fn status(goal: &str, fields: Value) -> String {
    let mut attachment = json!({ "type": "goal_status", "condition": goal });
    for (key, value) in fields.as_object().expect("fields") {
        attachment[key] = value.clone();
    }
    json!({
        "type": "attachment", "isSidechain": false, "timestamp": "2026-12-26T18:00:00.000Z",
        "attachment": attachment,
    })
    .to_string()
}

fn set(goal: &str) -> String {
    status(goal, json!({ "met": false, "sentinel": true }))
}

fn reached(goal: &str) -> String {
    status(
        goal,
        json!({ "met": true, "reason": "all pass", "iterations": 3, "durationMs": 724_000 }),
    )
}

// ----- Codex's -----

/// Codex takes the goal, and starts its first turn by itself.
fn codex_takes(goal: &str) -> Vec<Step> {
    let mut steps = server::handshake(true);
    steps.push(server::request_of("thread/start"));
    steps.push(server::answer_last(
        r#"{"thread":{"id":"th-1"},"model":"gpt-6-luna","modelProvider":"openai"}"#,
    ));
    steps.extend(server::takes_settings());
    steps.extend(server::takes_goal(goal, "active"));
    steps.push(server::own_turn("turn-1"));
    steps
}

fn takes(agent: Agent, goal: &str) -> Vec<Step> {
    if agent == Agent::Codex {
        codex_takes(goal)
    } else {
        claude_takes(goal)
    }
}

// ----- the chat -----

/// An account of Claude Code's with its records in `dir`.
fn profile(dir: &Path) -> Profile {
    Profile {
        id: "p".into(),
        name: "p".into(),
        agent: Agent::Claude,
        folder: dir.join("config"),
        model: None,
    }
}

/// A chat in the project `dir/project`, whose agent is `program`.
fn chat_with(cx: &mut TestAppContext, agent: Agent, dir: TempDir, program: PathBuf) -> Chat {
    setup(cx);
    cx.executor().allow_parking();
    cx.update(|cx| set_follow_up(FollowUp::Queue, cx));
    let program = program.display().to_string();
    let root = dir.path().join("project");
    let account = profile(dir.path());
    let (window, view) = open(cx, move |window, cx| {
        let agents = Agents {
            added: Vec::new(),
            folders: None,
            registry: String::new(),
            profiles: vec![account],
        };
        agents::set_agents(agents, cx);
        let mut view = AgentView::new(Some(root), &program, window, cx);
        if agent == Agent::Codex {
            view.set_codex_program(&program, window, cx);
            view.set_agent(agent, window, cx);
        } else {
            let pick = agents::find_pick("p", cx).expect("the account");
            view.set_pick(pick, window, cx);
        }
        view
    });
    let chat = Chat { window, view, dir };
    chat.focus(cx);
    chat
}

fn folder(name: &str) -> TempDir {
    let dir = TempDir::new(&format!("goal-{name}")).expect("a folder");
    std::fs::create_dir_all(dir.path().join("project")).expect("the project");
    dir
}

fn chat(cx: &mut TestAppContext, name: &str, agent: Agent, mut steps: Vec<Step>) -> Chat {
    let dir = folder(&format!("{name}-{}", agent.as_str()));
    steps.push(Step::Read);
    let program = fake::write(&dir.path().join("bin"), &steps).expect("the stand-in");
    chat_with(cx, agent, dir, program)
}

/// A chat whose agent is at work on `goal`.
fn working(
    cx: &mut TestAppContext,
    name: &str,
    agent: Agent,
    goal: &str,
    steps: Vec<Step>,
) -> Chat {
    let mut all = takes(agent, goal);
    all.extend(steps);
    let chat = chat(cx, name, agent, all);
    if agent == Agent::Claude {
        chat.record(&[set(goal)]);
    }
    let text = format!("/goal {goal}");
    with_window(cx, chat.window, &chat.view, move |view, window, cx| {
        view.set_draft(&text, window, cx);
        view.submit(window, cx);
    });
    chat.until(cx, "the goal", |view| {
        view.session().open_goal().is_some() && view.session().thread().is_running()
    });
    chat
}

impl Chat {
    fn until(&self, cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&AgentView) -> bool) {
        common::until(cx, self.window, &self.view, what, |view, _| done(view));
    }

    fn focus(&self, cx: &mut TestAppContext) {
        with_window(cx, self.window, &self.view, |view, window, cx| {
            view.focus_prompt(window, cx)
        });
        frame(cx, self.window);
    }

    fn line(&self, cx: &mut TestAppContext) -> Option<GoalText> {
        frame(cx, self.window);
        with_window(cx, self.window, &self.view, |view, window, cx| {
            view.goal_line(window, cx)
        })
    }

    /// How the goal goes, as the line says it.
    fn goes(&self, cx: &mut TestAppContext) -> String {
        let line = self.line(cx).expect("the line");
        line.goes.expect("there is room for it")
    }

    fn bounds(&self, cx: &mut TestAppContext, name: &'static str) -> Option<Bounds<Pixels>> {
        frame(cx, self.window);
        VisualTestContext::from_window(self.window, cx).debug_bounds(name)
    }

    fn click(&self, cx: &mut TestAppContext, name: &'static str) {
        let bounds = self.bounds(cx, name).expect(name);
        VisualTestContext::from_window(self.window, cx)
            .simulate_click(bounds.center(), Modifiers::none());
        frame(cx, self.window);
    }

    fn enter(&self, cx: &mut TestAppContext, text: &str) {
        self.focus(cx);
        type_text(cx, self.window, text);
        press(cx, self.window, "enter");
        frame(cx, self.window);
    }

    fn received(&self) -> Vec<String> {
        fake::received(&self.dir.path().join("bin"))
    }

    /// Where among the lines the agent was sent the first with `part` in it is.
    fn sent(&self, part: &str) -> Option<usize> {
        self.received().iter().position(|line| line.contains(part))
    }

    fn open_gate(&self, gate: &str) {
        fake::open_gate(&self.dir.path().join("bin"), gate).expect("the gate");
    }

    /// Claude Code's record of the chat is these lines.
    fn record(&self, lines: &[String]) {
        record(self.dir.path(), lines);
    }
}

fn record(dir: &Path, lines: &[String]) -> PathBuf {
    let project = dir.join("project");
    let folder = glint_agent::history::project_dir_of(Some(&profile(dir)), &project);
    let folder = folder.expect("the records' folder");
    std::fs::create_dir_all(&folder).expect("the records' folder");
    let path = folder.join("s-1.jsonl");
    std::fs::write(&path, lines.join("\n")).expect("the record");
    path
}

/// The conversation, a line for each entry.
fn shown(view: &AgentView) -> Vec<String> {
    let entries = view.session().thread().entries().iter();
    entries
        .map(|entry| match &entry.kind {
            EntryKind::User { text, .. } => format!("person: {text}"),
            EntryKind::Text { text, .. } => format!("agent: {text}"),
            EntryKind::Notice { text, .. } => text.clone(),
            EntryKind::TurnEnd(_) => "end".to_owned(),
            _ => "other".to_owned(),
        })
        .collect()
}

fn quiet(view: &AgentView) -> bool {
    !view.is_working()
}

fn both(mut test: impl FnMut(Agent)) {
    for agent in [Agent::Claude, Agent::Codex] {
        test(agent);
    }
}

#[gpui_kit::test]
fn the_line_for_both_agents(cx: &mut TestAppContext) {
    let goal = "green tests\nand the docs";
    both(|agent| {
        let end = if agent == Agent::Codex {
            let mut end = vec![server::goal_told(goal, "complete")];
            end.extend(server::turn_ended("turn-1"));
            end
        } else {
            vec![Step::Say(RESULT.into())]
        };
        let mut steps = vec![Step::Wait("turn".into())];
        steps.extend(end);
        let chat = working(cx, "line", agent, goal, steps);
        let line = chat.line(cx).expect("the line");
        assert_eq!(line.goal, "green tests", "{agent:?}: its first line");
        assert!(line.word);
        assert_eq!(line.opened, None);
        assert_eq!(line.tip[0], goal);
        // The stand-in Codex set its goal long ago.
        let time = line.goes.expect("the time");
        assert!(
            time == "1 min" || (agent == Agent::Codex && time.contains('h')),
            "{agent:?}: {time}"
        );
        for part in [
            "agent-goal",
            "agent-goal-word",
            "agent-goal-goes",
            "agent-goal-clear",
        ] {
            assert!(chat.bounds(cx, part).is_some(), "{agent:?}: {part}");
        }
        for part in ["agent-goal-undo", "agent-goal-resume", "agent-goal-text"] {
            assert!(chat.bounds(cx, part).is_none(), "{agent:?}: {part}");
        }
        // A click on the goal opens it in full, a second one folds it.
        chat.click(cx, "agent-goal-words");
        assert_eq!(
            chat.line(cx).expect("the line").opened.as_deref(),
            Some(goal)
        );
        chat.click(cx, "agent-goal-words");
        assert_eq!(chat.line(cx).expect("the line").opened, None);

        if agent == Agent::Claude {
            chat.record(&[set(goal), reached(goal)]);
        }
        chat.open_gate("turn");
        chat.until(cx, "the goal's end", |view| {
            quiet(view) && view.session().open_goal().is_none()
        });
        assert_eq!(chat.line(cx), None, "{agent:?}");
        assert!(chat.bounds(cx, "agent-goal").is_none());
        let said = cx.update(|cx| shown(chat.view.read(cx)));
        assert!(
            said.iter()
                .any(|line| line.starts_with(&format!("Goal reached: {goal}"))),
            "{agent:?}: {said:?}"
        );
    });
}

#[gpui_kit::test]
fn clear_in_codex(cx: &mut TestAppContext) {
    let mut steps = vec![
        server::request_of("thread/goal/clear"),
        server::answer_last(r#"{"cleared":true}"#),
        server::notify("thread/goal/cleared", r#"{"threadId":"th-1"}"#),
        Step::Wait("turn".into()),
    ];
    steps.extend(server::turn_ended("turn-1"));
    let chat = working(cx, "clear", Agent::Codex, "green tests", steps);
    chat.click(cx, "agent-goal-clear");
    chat.until(cx, "the goal is cleared", |view| {
        view.session().open_goal().is_none()
    });
    assert_eq!(chat.line(cx), None);
    cx.update(|cx| {
        assert!(
            chat.view.read(cx).session().thread().is_running(),
            "the turn goes on"
        )
    });
    chat.open_gate("turn");
    chat.until(cx, "the turn's end", quiet);
    for never in ["turn/interrupt", "turn/start\""] {
        assert_eq!(chat.sent(never), None, "{never}");
    }
    cx.update(|cx| {
        let said = shown(chat.view.read(cx));
        assert!(said.contains(&"Goal cleared: green tests".into()));
        assert!(!said.iter().any(|line| line.contains("/goal clear")));
    });
}

/// By the button, by the words and by the command.
#[gpui_kit::test]
fn clear_in_claude_code(cx: &mut TestAppContext) {
    let mut steps = vec![Step::Wait("turn".into()), Step::Say(RESULT.into())];
    steps.extend(claude_clears(2, "green tests"));
    steps.extend(claude_reads());
    steps.push(Step::Say(RESULT.into()));
    let chat = working(cx, "clear", Agent::Claude, "green tests", steps);
    chat.enter(cx, "and the docs");
    chat.click(cx, "agent-goal-clear");
    assert_eq!(chat.goes(cx), "Clears when this turn ends");
    assert!(chat.bounds(cx, "agent-goal-clear").is_none());
    chat.click(cx, "agent-goal-undo");
    assert_eq!(chat.goes(cx), "1 min");
    chat.enter(cx, "/goal clear");
    assert_eq!(chat.goes(cx), "Clears when this turn ends");
    chat.click(cx, "agent-goal-undo");
    cx.update(|cx| chat.view.update(cx, |view, cx| view.clear_goal(cx)));
    assert_eq!(chat.goes(cx), "Clears when this turn ends");
    cx.update(|cx| {
        let queued = chat.view.read(cx).queued();
        assert_eq!(queued.len(), 1, "the queue is as it was");
    });
    assert_eq!(chat.sent("/goal clear"), None, "the turn runs");

    chat.open_gate("turn");
    chat.until(cx, "the queued message's turn", |view| {
        quiet(view)
            && shown(view)
                .iter()
                .filter(|line| line.as_str() == "end")
                .count()
                == 2
    });
    assert!(chat.sent("/goal clear").expect("cleared") < chat.sent("and the docs").expect("sent"));
    assert_eq!(chat.line(cx), None);
    cx.update(|cx| {
        assert_eq!(
            shown(chat.view.read(cx)),
            [
                "person: /goal green tests",
                "Goal set: green tests",
                "end",
                "Goal cleared: green tests",
                "person: and the docs",
                "end"
            ]
        )
    });
}

/// With no turn running `/goal clear` is no message either, so no turn starts for it; and
/// without a goal the command says so, and starts no agent.
#[gpui_kit::test]
fn clear_between_turns(cx: &mut TestAppContext) {
    both(|agent| {
        let chat = chat(cx, "none", agent, Vec::new());
        cx.update(|cx| chat.view.update(cx, |view, cx| view.clear_goal(cx)));
        cx.update(|cx| assert_eq!(shown(chat.view.read(cx)), ["No goal set"]));
        assert_eq!(chat.line(cx), None);
        assert!(!chat.received().iter().any(|line| line.contains("goal")));
    });

    let mut steps = vec![Step::Wait("turn".into()), Step::Say(RESULT.into())];
    steps.extend(claude_clears(2, "green tests"));
    let chat = working(cx, "words", Agent::Claude, "green tests", steps);
    chat.open_gate("turn");
    chat.until(cx, "the turn's end", quiet);
    chat.enter(cx, "/goal clear");
    chat.until(cx, "the goal is cleared", |view| {
        quiet(view) && view.session().open_goal().is_none()
    });
    cx.update(|cx| {
        assert_eq!(
            shown(chat.view.read(cx)),
            [
                "person: /goal green tests",
                "Goal set: green tests",
                "end",
                "Goal cleared: green tests"
            ]
        )
    });
}

#[gpui_kit::test]
fn stop_keeps_the_goal(cx: &mut TestAppContext) {
    both(|agent| {
        let steps = if agent == Agent::Codex {
            vec![
                server::request_of("turn/interrupt"),
                server::answer_last("{}"),
                server::notify(
                    "turn/completed",
                    r#"{"turn":{"id":"turn-1","status":"interrupted","error":null}}"#,
                ),
            ]
        } else {
            vec![
                Step::ReadFor(r#""subtype":"interrupt""#.into()),
                Step::Say(
                    r#"{"type":"result","subtype":"error_during_execution","is_error":true,"duration_ms":5}"#
                        .into(),
                ),
            ]
        };
        let chat = working(cx, "stop", agent, "green tests", steps);
        press(cx, chat.window, "escape");
        chat.until(cx, "the turn stops", quiet);
        assert_eq!(chat.goes(cx), NEXT, "{agent:?}");
        assert!(chat.bounds(cx, "agent-goal-clear").is_some());
        cx.update(|cx| {
            let said = shown(chat.view.read(cx));
            assert!(!said.iter().any(|line| line.starts_with("Goal reached")));
        });
    });
}

/// Claude Code goes on by itself when its background subagents end: until then the line says
/// that the goal is worked on, and the chat has not finished.
#[gpui_kit::test]
fn a_background_subagent_works_on(cx: &mut TestAppContext) {
    let background = |tasks: Value| {
        Step::Say(
            json!({"type": "system", "subtype": "background_tasks_changed", "tasks": tasks})
                .to_string(),
        )
    };
    let steps = vec![
        Step::Wait("turn".into()),
        background(json!([{ "task_id": "b1", "task_type": "local_agent" }])),
        Step::Say(RESULT.into()),
        Step::Wait("ended".into()),
        background(json!([])),
    ];
    let chat = working(cx, "background", Agent::Claude, "green tests", steps);
    chat.open_gate("turn");
    chat.until(cx, "the turn's end", |view| {
        let thread = view.session().thread();
        !thread.is_running() && !thread.is_working(Instant::now())
    });
    assert_eq!(chat.goes(cx), "1 min");
    cx.update(|cx| assert_eq!(chat.view.read(cx).activity(), Activity::Working));
    chat.open_gate("ended");
    chat.until(cx, "the subagent's end", quiet);
    assert_eq!(chat.goes(cx), NEXT);
}

#[gpui_kit::test]
fn resume(cx: &mut TestAppContext) {
    let mut steps = vec![Step::Wait("turn".into())];
    steps.push(server::goal_told("green tests", "paused"));
    steps.extend(server::turn_ended("turn-1"));
    steps.push(Step::Wait("paused".into()));
    steps.extend(server::takes_settings());
    steps.extend(server::takes_goal("green tests", "active"));
    steps.push(server::own_turn("turn-2"));
    let chat = working(cx, "resume", Agent::Codex, "green tests", steps);
    chat.open_gate("turn");
    chat.until(cx, "the pause", quiet);
    assert_eq!(chat.goes(cx), "Paused");
    let offered = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let view = chat.view.read(cx);
            goal::COMMANDS.map(|id| view.offers_goal_command(id))
        })
    };
    // Clear, Undo, Resume, and the goal in full.
    assert_eq!(offered(cx), [true, false, true, true]);
    assert!(chat.bounds(cx, "agent-goal-clear").is_some());
    let before = chat.received().len();
    chat.open_gate("paused");
    chat.click(cx, "agent-goal-resume");
    chat.until(cx, "the next turn", |view| {
        view.session().thread().is_running()
    });
    let asked: Vec<Value> = chat.received()[before..]
        .iter()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let at = |method: &str| asked.iter().position(|line| line["method"] == method);
    let resumed = at("thread/goal/set").expect("the goal is set going");
    assert_eq!(asked[resumed]["params"]["status"], "active");
    assert!(at("thread/settings/update").expect("the chat's mode") < resumed);
    assert_eq!(at("turn/start"), None, "Codex starts it by itself");
    assert!(chat.bounds(cx, "agent-goal-resume").is_none());
    assert_eq!(offered(cx), [true, false, false, true]);
}

/// What the window notifies of: the chat stopped working, or came to wait for the person.
#[derive(Default)]
struct Watch {
    was: Option<Activity>,
    finished: usize,
    waited: usize,
}

impl Watch {
    fn look(&mut self, view: &AgentView) {
        let now = view.activity();
        if self.was != Some(now) {
            match now {
                Activity::Waiting => self.waited += 1,
                Activity::Idle | Activity::Finished if self.was.is_some() => self.finished += 1,
                _ => {}
            }
        }
        self.was = Some(now);
    }
}

/// The chat works, with Stop in its field, until the goal is reached.
#[gpui_kit::test]
fn one_notification(cx: &mut TestAppContext) {
    let goal = "green tests";
    both(|agent| {
        let mut steps = vec![Step::Wait("looked".into())];
        if agent == Agent::Codex {
            for (turn, next) in [("turn-1", "turn-2"), ("turn-2", "turn-3")] {
                steps.extend(server::turn_ended(turn));
                steps.push(Step::Wait(next.into()));
                steps.push(server::own_turn(next));
            }
            steps.push(Step::Say(
                json!({"id": 900, "method": "item/commandExecution/requestApproval", "params": {
                    "threadId": "th-1", "turnId": "turn-3", "itemId": "c1", "command": "make",
                    "cwd": "/"}})
                .to_string(),
            ));
            steps.push(Step::ReadFor(r#""id":900"#.into()));
            steps.push(server::goal_told(goal, "complete"));
            steps.extend(server::turn_ended("turn-3"));
        } else {
            for next in ["turn-2", "turn-3"] {
                steps.push(not_yet(goal, "one fails"));
                steps.push(Step::Wait(next.into()));
            }
            steps.push(Step::Say(
                r#"{"type":"control_request","request_id":"p1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"make"},"tool_use_id":"t-1"}}"#
                    .into(),
            ));
            steps.push(Step::ReadFor(r#""behavior":"allow""#.into()));
            steps.push(Step::Say(RESULT.into()));
        }
        let chat = working(cx, "notifies", agent, goal, steps);
        with_window(cx, chat.window, &chat.view, |view, _, cx| {
            view.ask_before_acting(cx)
        });
        let mut watch = Watch::default();
        chat.open_gate("looked");
        for (at, next) in ["turn-2", "turn-3"].into_iter().enumerate() {
            chat.until(cx, "another look at the goal", |view| {
                watch.look(view);
                let mark = if agent == Agent::Codex {
                    "end"
                } else {
                    "Not there yet: one fails"
                };
                let seen = shown(view).iter().filter(|line| *line == mark).count();
                seen == at + 1
            });
            assert!(!chat.goes(cx).contains("message"), "{agent:?}: it works");
            assert!(chat.bounds(cx, "agent-stop").is_some(), "{agent:?}: Stop");
            chat.open_gate(next);
        }
        chat.until(cx, "the request", |view| {
            watch.look(view);
            !view.session().thread().pending_permissions().is_empty()
        });
        assert_eq!((watch.finished, watch.waited), (0, 1), "{agent:?}");
        assert_eq!(chat.goes(cx), "Waiting for you");
        chat.record(&[set(goal), reached(goal)]);
        cx.update(|cx| {
            chat.view.update(cx, |view, cx| {
                let asked = view.session().thread().pending_permissions()[0].clone();
                let decision = Decision::Allow {
                    input: asked.request.input.clone(),
                    permissions: Vec::new(),
                };
                view.decide(&asked.request_id, decision, cx);
            })
        });
        chat.until(cx, "the end", |view| {
            watch.look(view);
            quiet(view) && view.session().open_goal().is_none()
        });
        assert_eq!((watch.finished, watch.waited), (1, 1), "{agent:?}");
        assert!(chat.bounds(cx, "agent-stop").is_none(), "{agent:?}");
    });
}

#[gpui_kit::test]
fn after_a_restart(cx: &mut TestAppContext) {
    let goal = "green tests";
    let claude = folder("restart-claude");
    let transcript = record(
        claude.path(),
        &[
            json!({
                "type": "user", "uuid": "u1", "sessionId": "s-1", "isSidechain": false,
                "timestamp": "2026-12-26T18:00:00.000Z",
                "message": { "role": "user", "content": "hello" },
            })
            .to_string(),
            set(goal),
            status(goal, json!({ "met": false, "reason": "one fails" })),
        ],
    );
    let program = fake::write(&claude.path().join("bin"), &[Step::Read]).expect("the stand-in");
    let codex = folder("restart-codex");
    let goal_answer = format!(r#"{{"goal":{}}}"#, server::goal(goal, "active"));
    let server = server::responder(
        &codex.path().join("bin"),
        &[
            (
                "thread/read",
                r#"{"thread":{"id":"s-1","turns":[{"id":"turn-1","status":"completed","items":[
                    {"type":"userMessage","id":"u1","content":[{"type":"text","text":"hello"}]},
                    {"type":"agentMessage","id":"a1","text":"Hi."}]}]}}"#,
            ),
            ("thread/goal/get", &goal_answer),
        ],
    )
    .expect("the stand-in");
    for (agent, dir, program) in [
        (Agent::Claude, claude, program),
        (Agent::Codex, codex, server),
    ] {
        let chat = chat_with(cx, agent, dir, program);
        let mut state = json!({ "agent": agent.as_str(), "session": "s-1" });
        if agent == Agent::Claude {
            state["profile"] = "p".into();
            state["transcript"] = transcript.display().to_string().into();
        }
        cx.update(|cx| {
            chat.view
                .update(cx, |view, cx| view.restore_state(&state, cx))
        });
        chat.until(cx, "the goal is known again", |view| {
            view.session().open_goal().is_some()
        });
        let line = chat.line(cx).expect("the line");
        assert_eq!(line.goal, goal);
        assert_eq!(line.goes.as_deref(), Some(NEXT), "{agent:?}");
        if agent == Agent::Claude {
            assert_eq!(line.tip, [goal, "1 turn", "Last check: one fails"]);
        }
        for never in ["thread/resume", "turn/start", r#""type":"user""#] {
            assert_eq!(chat.sent(never), None, "{agent:?}: {never}");
        }
    }
}

#[gpui_kit::test]
fn narrow_and_escape(cx: &mut TestAppContext) {
    let goal = vec!["every test of the workspace is green on every system"; 60].join("\n");
    let steps = vec![Step::ReadFor(r#""subtype":"interrupt""#.into())];
    let chat = working(cx, "narrow", Agent::Claude, &goal, steps);
    let wide = chat.bounds(cx, "agent-goal").expect("the line").size.height;
    let whole = chat.bounds(cx, "agent-goal-clear").expect("Clear").size;
    chat.click(cx, "agent-goal-clear");
    // The longest the line can say, and the narrowest a chat gets.
    let mut said = Vec::new();
    for width in [900., 320., 280.] {
        VisualTestContext::from_window(chat.window, cx).simulate_resize(size(px(width), px(500.)));
        let row = chat.bounds(cx, "agent-goal").expect("the line");
        let button = chat.bounds(cx, "agent-goal-undo").expect("Undo");
        assert!(row.size.height <= wide, "{width}: one line, {row:?}");
        assert!(row.right() <= px(width), "{width}: {row:?}");
        assert!(button.right() <= row.right(), "{width}: {button:?}");
        let line = chat.line(cx).expect("the line");
        said.push((line.word, line.goes.is_some()));
        assert_eq!(
            line.tip.contains(&"Clears when this turn ends".to_owned()),
            line.goes.is_none(),
            "{width}: what the line has no room for is in its tooltip"
        );
    }
    assert_eq!(said, [(true, true), (true, false), (true, false)]);
    chat.click(cx, "agent-goal-undo");
    let button = chat.bounds(cx, "agent-goal-clear").expect("Clear");
    assert_eq!(button.size, whole);

    chat.click(cx, "agent-goal-words");
    let text = chat.bounds(cx, "agent-goal-text").expect("the whole goal");
    assert!(text.size.height <= px(500. * 0.4) + px(1.), "{text:?}");
    assert!(text.size.height > wide * 3.);
    chat.focus(cx);
    press(cx, chat.window, "escape");
    assert!(chat.bounds(cx, "agent-goal-text").is_none());
    // What is sent next is read after an interrupt, if there was one.
    with_window(cx, chat.window, &chat.view, |view, _, cx| {
        let (_, modes) = view.mode_menu();
        let other = modes.iter().position(|(_, _, chosen)| !chosen);
        view.pick_mode(other.expect("another mode"), cx);
    });
    chat.until(cx, "the mode", |_| {
        chat.sent("set_permission_mode").is_some()
    });
    assert_eq!(chat.sent("interrupt"), None, "Esc folded it, and no more");
    chat.focus(cx);
    press(cx, chat.window, "escape");
    chat.until(cx, "the turn is stopped", |_| {
        chat.sent("interrupt").is_some()
    });
}
