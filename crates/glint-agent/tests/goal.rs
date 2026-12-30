//! A chat's goal, with each agent's stand-in: the turns it goes on with by itself, what the chat
//! knows and says of it, and what clears it.
//!
//! The stand-ins of `glint_agent::fake` are shell scripts, so these tests run on macOS and
//! Linux.

#![cfg(unix)]

use glint_agent::fake::{self, Step, codex as server};
use glint_agent::thread::Thread;
use glint_agent::{
    Agent, CommandNote, EntryKind, FollowUp, ForkPoint, Found, GoalClearing, GoalLine, GoalState,
    Incoming, PermissionMode, Profile, Session, protocol,
};
use glint_platform::seeds::{self, Rng};
use glint_platform::timing::HANG_GUARD;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Pumps `session` until `done` says so (or a minute passes: a hang).
pub fn pump_until(session: &mut Session, done: impl Fn(&Session) -> bool) {
    let deadline = Instant::now() + HANG_GUARD;
    while !done(session) && Instant::now() < deadline {
        session.pump(Instant::now());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(done(session), "the scripted server did not get there");
}

/// A chat with a scripted server, in a folder of its own that is a repository.
pub fn scripted(name: &str, steps: &[Step]) -> (PathBuf, Session) {
    let dir = glint_platform::temp::run_dir(name);
    std::fs::create_dir_all(dir.join("repo")).unwrap();
    let script = fake::write(&dir, steps).unwrap();
    let repo = dir.join("repo");
    use glint_platform::process::Spawn as _;
    let ran = glint_platform::command("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .output_alone()
        .unwrap();
    assert!(ran.status.success());
    let session = Session::with_agent(Agent::Codex, &repo, &script.display().to_string());
    (dir, session)
}

/// What the thread shows, a line an entry: whose, or what it is, and its words.
pub fn shown(session: &Session) -> Vec<String> {
    let entries = session.thread().entries().iter();
    entries
        .map(|entry| match &entry.kind {
            EntryKind::User { text, .. } => format!("person: {text}"),
            EntryKind::Text { text, .. } => format!("agent: {text}"),
            EntryKind::Thinking { .. } => "thinking".into(),
            EntryKind::Tool(tool) => {
                format!("step: {}", glint_agent::tools::describe(tool, None).title)
            }
            EntryKind::Notice { text, .. } => format!("notice: {text}"),
            EntryKind::TurnEnd(summary) if summary.stopped => "stopped".into(),
            EntryKind::TurnEnd(_) => "end".into(),
        })
        .collect()
}

pub fn sent(dir: &Path) -> Vec<Value> {
    fake::received(dir)
        .iter()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

pub fn wait_for(session: &mut Session, dir: &Path, method: &str, nth: usize) -> Value {
    let deadline = Instant::now() + HANG_GUARD;
    loop {
        session.pump(Instant::now());
        let found: Vec<Value> = sent(dir)
            .into_iter()
            .filter(|message| message["method"] == method)
            .collect();
        if let Some(message) = found.get(nth) {
            return message.clone();
        }
        assert!(
            Instant::now() < deadline,
            "no {method} #{nth} in {:?}",
            sent(dir)
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The methods the host asked for from `first` on, in order.
fn methods_from(dir: &Path, first: &str) -> Vec<String> {
    sent(dir)
        .iter()
        .filter_map(|message| Some(message.get("method")?.as_str()?.to_string()))
        .skip_while(|method| method != first)
        .collect()
}

// ----- Codex's goals -----

/// A turn Glint did not ask for makes the chat work; Stop interrupts that very turn, and the goal
/// is still set after it. Stop between two turns stops the next one, which Codex starts all the
/// same.
#[test]
fn codex_starts_a_turn_itself() {
    let mut steps = server::handshake(true);
    steps.extend(server::thread("th-1"));
    steps.extend(server::takes_settings());
    steps.extend(server::takes_goal("green tests", "active"));
    steps.push(server::own_turn("turn-1"));
    steps.extend(server::says("m1", "One down."));
    steps.extend(server::turn_ended("turn-1"));
    let stopped = |turn: &str| {
        let ended = format!(r#"{{"turn":{{"id":"{turn}","status":"interrupted","error":null}}}}"#);
        [
            Step::Wait(turn.into()),
            server::own_turn(turn),
            server::request_of("turn/interrupt"),
            server::answer_last("{}"),
            server::notify("turn/completed", &ended),
        ]
    };
    steps.extend(stopped("turn-2"));
    steps.extend(server::next_turn("turn-3"));
    steps.extend(server::turn_ended("turn-3"));
    steps.extend(stopped("turn-4"));
    let (dir, mut session) = scripted("glint-codex-own-turn", &steps);
    let last = |session: &Session| shown(session).pop().unwrap_or_default();
    let working = |session: &Session| {
        let thread = session.thread();
        (thread.is_running(), thread.is_working(Instant::now()))
    };
    session.send("/goal green tests", &[], Instant::now());
    pump_until(&mut session, |session| last(session) == "end");
    assert_eq!(working(&session), (false, true), "the goal goes on");
    fake::open_gate(&dir, "turn-2").unwrap();
    pump_until(&mut session, |session| session.thread().is_running());
    session.interrupt();
    pump_until(&mut session, |session| last(session) == "stopped");
    assert_eq!(working(&session), (false, false), "Stop stops");
    let goal = session.thread().goal().unwrap();
    assert_eq!(goal.text, "green tests");
    assert!(goal.is_active(), "it goes on with the next message");

    session.send("go on", &[], Instant::now());
    pump_until(&mut session, |session| last(session) == "end");
    assert_eq!(working(&session), (false, true));
    session.interrupt();
    assert_eq!(working(&session), (false, false));
    fake::open_gate(&dir, "turn-4").unwrap();
    pump_until(&mut session, |session| last(session) == "stopped");
    let interrupted: Vec<Value> = sent(&dir)
        .into_iter()
        .filter(|message| message["method"] == "turn/interrupt")
        .map(|message| message["params"]["turnId"].clone())
        .collect();
    assert_eq!(interrupted, ["turn-2", "turn-4"]);
    assert_eq!(
        shown(&session),
        [
            "person: /goal green tests",
            "notice: Goal set: green tests",
            "agent: One down.",
            "end",
            "stopped",
            "person: go on",
            "end",
            "stopped",
        ]
    );
    drop(session);
    std::fs::remove_dir_all(&dir).ok();
}

/// Codex takes the chat's mode before a review and before a goal, and at once when it changes while
/// a goal is set. Changed back before Codex answered, it ends where the chat does.
#[test]
fn the_mode_holds_for_reviews_and_goals() {
    let sandbox = |told: &Value| told["params"]["sandboxPolicy"]["type"].clone();
    for (command, method) in [
        ("/review", "review/start"),
        ("/goal green tests", "thread/goal/set"),
    ] {
        let mut steps = server::handshake(true);
        steps.extend(server::thread("th-1"));
        steps.extend(server::next_turn("turn-1"));
        steps.extend(server::turn_ended("turn-1"));
        steps.extend(server::takes_settings());
        if method == "review/start" {
            steps.extend(server::review_begins("turn-2", "current changes"));
            steps.extend(server::review_ends("turn-2", "Fine."));
            steps.extend(server::turn_ended("turn-2"));
        } else {
            steps.extend(server::takes_goal("green tests", "active"));
            steps.push(server::own_turn("turn-2"));
            steps.push(server::request_of("thread/settings/update"));
            steps.push(Step::Wait("answer".into()));
            steps.push(server::answer_last("{}"));
            steps.extend(server::takes_settings());
        }
        steps.push(Step::Read);
        let (dir, mut session) = scripted("glint-codex-mode-holds", &steps);
        session.set_mode(PermissionMode::Auto);
        session.send("hi", &[], Instant::now());
        pump_until(&mut session, |session| !session.thread().is_running());
        session.set_mode(PermissionMode::Plan);
        session.send(command, &[], Instant::now());
        wait_for(&mut session, &dir, method, 0);
        assert_eq!(
            methods_from(&dir, "turn/start"),
            ["turn/start", "thread/settings/update", method],
            "{command}"
        );
        let told = wait_for(&mut session, &dir, "thread/settings/update", 0);
        assert_eq!(sandbox(&told), "readOnly");
        assert_eq!(told["params"]["approvalPolicy"], "never");
        if method == "thread/goal/set" {
            pump_until(&mut session, |session| session.thread().goal().is_some());
            session.set_mode(PermissionMode::Bypass);
            let told = wait_for(&mut session, &dir, "thread/settings/update", 1);
            assert_eq!(sandbox(&told), "dangerFullAccess");
            session.set_mode(PermissionMode::Plan);
            fake::open_gate(&dir, "answer").unwrap();
            let told = wait_for(&mut session, &dir, "thread/settings/update", 2);
            assert_eq!(sandbox(&told), "readOnly");
        }
        drop(session);
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// `/goal pause` and `/goal resume` are Codex's own words, not a new goal.
#[test]
fn a_goal_is_paused_and_resumed() {
    let mut steps = server::handshake(true);
    steps.extend(server::thread("th-1"));
    steps.extend(server::takes_settings());
    steps.extend(server::takes_goal("green tests", "active"));
    steps.push(server::own_turn("turn-1"));
    steps.extend(server::takes_goal("green tests", "paused"));
    steps.extend(server::turn_ended("turn-1"));
    steps.extend(server::takes_settings());
    steps.extend(server::takes_goal("green tests", "active"));
    steps.push(server::own_turn("turn-2"));
    steps.extend(server::turn_ended("turn-2"));
    steps.push(Step::Read);
    let (dir, mut session) = scripted("glint-codex-goal-pause", &steps);
    session.send("/goal green tests", &[], Instant::now());
    pump_until(&mut session, |session| session.thread().goal().is_some());
    session.follow_up("/goal pause", &[], FollowUp::Queue, Instant::now());
    pump_until(&mut session, |session| !session.is_working());
    assert_eq!(
        session.thread().goal().map(|goal| goal.state),
        Some(GoalState::Paused)
    );
    session.send("/goal resume", &[], Instant::now());
    pump_until(&mut session, |session| {
        shown(session).iter().filter(|line| *line == "end").count() == 2
    });
    assert_eq!(
        shown(&session),
        [
            "person: /goal green tests",
            "notice: Goal set: green tests",
            "end",
            "notice: Goal paused: green tests",
            "notice: Goal resumed: green tests",
            "end"
        ]
    );
    let asked = |at: usize| {
        let lines = fake::received(&dir);
        let sets: Vec<Value> = lines
            .iter()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|line| line["method"] == "thread/goal/set")
            .collect();
        sets[at]["params"].clone()
    };
    for (at, status) in [(1, "paused"), (2, "active")] {
        assert_eq!(asked(at)["status"], status);
        assert!(asked(at).get("objective").is_none(), "{status}");
    }
    drop(session);
    std::fs::remove_dir_all(&dir).ok();
}

/// A server that does not take the settings, and would run with other rights: no review starts, a
/// running goal is paused, and a notice says why. With the same rights both run.
#[test]
fn an_old_codex_does_not_run_with_other_rights() {
    let refuses = || {
        [
            server::request_of("thread/settings/update"),
            Step::Say(r#"{"id":{id},"error":{"code":-32600,"message":"unknown method"}}"#.into()),
        ]
    };
    let mut steps = server::handshake(true);
    steps.extend(server::thread("th-1"));
    steps.extend(server::next_turn("turn-1"));
    steps.extend(server::turn_ended("turn-1"));
    // A review with other rights, then a goal with the last message's.
    steps.extend(refuses());
    steps.extend(refuses());
    steps.extend(server::takes_goal("green tests", "active"));
    steps.push(server::own_turn("turn-2"));
    // The mode changes while the goal runs.
    steps.extend(refuses());
    steps.extend(server::takes_goal("green tests", "paused"));
    steps.extend(server::turn_ended("turn-2"));
    let (dir, mut session) = scripted("glint-codex-old", &steps);
    session.set_mode(PermissionMode::Auto);
    session.send("hi", &[], Instant::now());
    pump_until(&mut session, |session| !session.thread().is_running());
    session.set_mode(PermissionMode::Plan);
    session.send("/review", &[], Instant::now());
    pump_until(&mut session, |session| !session.thread().is_running());
    session.set_mode(PermissionMode::Auto);
    session.send("/goal green tests", &[], Instant::now());
    wait_for(&mut session, &dir, "thread/goal/set", 0);
    pump_until(&mut session, |session| session.thread().goal().is_some());
    session.set_mode(PermissionMode::Plan);
    pump_until(&mut session, |session| !session.thread().is_running());
    let pause = wait_for(&mut session, &dir, "thread/goal/set", 1);
    assert_eq!(pause["params"]["status"], "paused");
    assert_eq!(
        shown(&session),
        [
            "person: hi",
            "end",
            "notice: /review did not run: this Codex would run it with the last message's \
             rights, not the chat's mode. Update Codex.",
            "person: /goal green tests",
            "notice: Goal set: green tests",
            "notice: Goal paused: this Codex cannot take the chat's new mode while a goal is \
             set. Update Codex.",
            "end"
        ]
    );
    assert!(!methods_from(&dir, "turn/start").contains(&"review/start".to_string()));
    assert!(!session.thread().is_working(Instant::now()));
    drop(session);
    std::fs::remove_dir_all(&dir).ok();
}

/// A message queued while a goal's turn runs goes before the goal's next one: the goal is
/// paused for it, which the chat does not show, and goes on after it.
#[test]
fn a_queued_message_goes_before_the_goals_next_turn() {
    let mut steps = server::handshake(true);
    steps.extend(server::thread("th-1"));
    steps.extend(server::takes_settings());
    steps.extend(server::takes_goal("green tests", "active"));
    steps.push(server::own_turn("turn-1"));
    steps.extend(server::takes_goal("green tests", "paused"));
    steps.extend(server::turn_ended("turn-1"));
    steps.extend(server::next_turn("turn-2"));
    steps.extend(server::takes_goal("green tests", "active"));
    steps.extend(server::turn_ended("turn-2"));
    steps.push(server::own_turn("turn-3"));
    steps.push(server::goal_told("green tests", "complete"));
    steps.extend(server::turn_ended("turn-3"));
    let (dir, mut session) = scripted("glint-codex-goal-queue", &steps);
    session.send("/goal green tests", &[], Instant::now());
    pump_until(&mut session, |session| session.thread().goal().is_some());
    session.follow_up("and the docs", &[], FollowUp::Queue, Instant::now());
    let deadline = Instant::now() + HANG_GUARD;
    while shown(&session)
        .last()
        .is_none_or(|last| last != "notice: Goal reached: green tests")
    {
        assert!(Instant::now() < deadline, "{:?}", shown(&session));
        session.pump(Instant::now());
        session.send_due(Instant::now());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        shown(&session),
        [
            "person: /goal green tests",
            "notice: Goal set: green tests",
            "end",
            "person: and the docs",
            "end",
            "end",
            "notice: Goal reached: green tests"
        ]
    );
    drop(session);
    std::fs::remove_dir_all(&dir).ok();
}

/// A chat opened again whose goal is still set clears it in the recorded thread: opening that
/// would start the goal's next turn. The next message opens it, and Codex is asked for the goal
/// that the thread has by now.
#[test]
fn a_reopened_chat_knows_its_goal() {
    let mut steps = vec![Step::Goal(server::goal("the docs", "active"))];
    steps.extend(server::handshake(true));
    steps.push(server::request_of("thread/goal/clear"));
    steps.push(server::answer_last(r#"{"cleared":true}"#));
    steps.push(server::request_of("thread/resume"));
    steps.push(server::answer_last(
        r#"{"thread":{"id":"th-1"},"model":"gpt-6-luna","modelProvider":"openai"}"#,
    ));
    steps.extend(server::next_turn("turn-1"));
    steps.push(Step::Read);
    let (dir, session) = scripted("glint-codex-goal-back", &steps);
    let program = session.program().to_string();
    let mut thread = Thread::with_agent(Agent::Codex);
    thread.apply(
        Incoming::Goal(GoalLine::Set("green tests".into())),
        Instant::now(),
    );
    let mut session =
        Session::resumed_with(Agent::Codex, &dir.join("repo"), &program, "th-1", thread);
    session.clear_goal(Instant::now());
    pump_until(&mut session, |session| session.thread().goal().is_none());
    let asked = wait_for(&mut session, &dir, "thread/goal/clear", 0);
    assert_eq!(asked["params"]["threadId"], "th-1");
    let opened = methods_from(&dir, "initialize");
    assert!(!opened.contains(&"thread/resume".to_string()), "{opened:?}");

    session.send("go on", &[], Instant::now());
    pump_until(&mut session, |session| session.thread().goal().is_some());
    assert_eq!(session.open_goal().unwrap().text, "the docs");
    assert_eq!(
        shown(&session),
        [
            "notice: Goal set: green tests",
            "notice: Goal cleared: green tests",
            "person: go on",
        ],
        "nothing is said of the goal it has"
    );
    drop(session);
    std::fs::remove_dir_all(&dir).ok();
}

// ----- Claude Code's goals -----

/// A line of the kind Claude Code answers its own `/goal` with.
fn told(text: &str) -> String {
    json!({
        "type": "assistant",
        "local_command_run": { "command": "goal", "args": "" },
        "message": { "id": "local", "content": [{ "type": "text", "text": text }] },
    })
    .to_string()
}

fn not_yet(goal: &str, reason: &str) -> String {
    json!({
        "type": "user", "isSynthetic": true, "goal_not_met": true,
        "message": { "role": "user", "content": [
            { "type": "text", "text": format!("Stop hook feedback:\n[{goal}]: {reason}") }
        ] },
    })
    .to_string()
}

fn reply(text: &str) -> String {
    json!({
        "type": "assistant",
        "message": { "id": "m", "content": [{ "type": "text", "text": text }] },
    })
    .to_string()
}

fn apply(thread: &mut Thread, line: &str) {
    thread.apply(protocol::parse(line).unwrap(), Instant::now());
}

fn notices(thread: &Thread) -> Vec<String> {
    let entries = thread.entries().iter();
    entries
        .filter_map(|entry| match &entry.kind {
            EntryKind::Notice { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// Claude Code's own lines change the goal; the same words of the model do not.
#[test]
fn goal_lines() {
    let mut thread = Thread::new();
    for words in ["Goal set: tidy", "Goal cleared: tidy", "No goal set"] {
        apply(&mut thread, &reply(words));
        assert_eq!(thread.goal(), None, "{words}");
    }
    assert_eq!(notices(&thread), Vec::<String>::new());

    // Brackets of the goal's own, and a second line.
    let goal = "tidy [src]: all (2 turns)\nand quickly";
    apply(&mut thread, &told(&format!("Goal set: {goal}")));
    assert_eq!(thread.goal().unwrap().text, goal);
    assert!(thread.goal().unwrap().is_active());
    apply(&mut thread, &not_yet(goal, "two files are left"));
    apply(&mut thread, &not_yet(goal, "one is"));
    let now = thread.goal().unwrap();
    assert_eq!(now.turns, Some(2));
    assert_eq!(now.reason.as_deref(), Some("one is"));
    apply(&mut thread, &reply(&format!("Goal cleared: {goal}")));
    assert!(thread.goal().is_some());
    apply(
        &mut thread,
        &told("Goal active: tidy (once) (3 turns)\nLast check: not [all]: yet"),
    );
    let now = thread.goal().unwrap();
    assert_eq!((now.text.as_str(), now.turns), ("tidy (once)", Some(3)));
    assert_eq!(now.reason.as_deref(), Some("not [all]: yet"));
    apply(&mut thread, &told("Goal cleared: tidy (once)"));
    assert_eq!(thread.goal(), None);
    apply(
        &mut thread,
        &told("No goal set. Usage: `/goal <condition>`"),
    );
    assert_eq!(
        notices(&thread),
        [
            format!("Goal set: {goal}"),
            "Not there yet: two files are left".into(),
            "Not there yet: one is".into(),
            "Goal: tidy (once) (3 turns)".into(),
            "Goal cleared: tidy (once)".into(),
            "No goal set".into(),
        ]
    );

    // Set by nobody here: the chat was forked from one with it.
    apply(&mut thread, &not_yet("from before", "no"));
    assert_eq!(thread.goal().unwrap().text, "from before");
}

/// A line of Claude Code's record about the goal.
fn status(fields: Value) -> String {
    let mut attachment = json!({ "type": "goal_status", "condition": "tidy" });
    for (key, value) in fields.as_object().unwrap() {
        attachment[key] = value.clone();
    }
    json!({
        "type": "attachment", "isSidechain": false, "timestamp": "2026-12-26T18:00:00.000Z",
        "attachment": attachment,
    })
    .to_string()
}

fn set() -> String {
    status(json!({ "met": false, "sentinel": true }))
}

fn reached() -> String {
    status(json!({
        "met": true, "reason": "all is tidy", "iterations": 3, "durationMs": 724_000, "tokens": 40,
    }))
}

/// What the record says of the goal, in a chat read back from it.
#[test]
fn goal_status_is_read() {
    let dir = glint_platform::temp::run_dir("glint-goal-status");
    std::fs::create_dir_all(&dir).unwrap();
    let read = |lines: &[String]| {
        let path = dir.join("s.jsonl");
        std::fs::write(&path, lines.join("\n")).unwrap();
        glint_agent::history::load(&path).unwrap()
    };
    let not_yet = status(json!({ "met": false, "reason": "not all" }));

    let thread = read(&[set(), not_yet.clone()]);
    let goal = thread.goal().unwrap();
    assert_eq!((goal.text.as_str(), goal.turns), ("tidy", Some(1)));
    assert_eq!(goal.reason.as_deref(), Some("not all"));
    let since = goal.since.duration_since(std::time::UNIX_EPOCH).unwrap();
    assert_eq!(since.as_secs(), 1_798_308_000);
    assert!(!thread.is_working(Instant::now()), "nothing runs");
    assert_eq!(
        notices(&thread),
        ["Goal set: tidy", "Not there yet: not all"]
    );

    let thread = read(&[set(), not_yet, reached()]);
    assert_eq!(thread.goal(), None);
    assert_eq!(
        notices(&thread).last().unwrap(),
        "Goal reached: tidy (3 turns)\nall is tidy"
    );
    let last = thread.entries().last().unwrap().id;
    let Some(CommandNote::GoalReached(goal)) = thread.command_note(last) else {
        panic!("{:?}", thread.command_note(last));
    };
    assert_eq!(goal.used, Duration::from_secs(724));

    let failed = json!({
        "type": "assistant", "isApiErrorMessage": true,
        "message": { "content": [{ "type": "text", "text": "Credit balance is too low" }] },
    })
    .to_string();
    let typed = json!({
        "type": "user", "message": { "content": "<command-name>/goal</command-name>" },
    })
    .to_string();
    let cleared = status(json!({ "met": true, "sentinel": true }));
    let impossible = status(json!({
        "met": false, "failed": true, "reason": "there is no src", "iterations": 1,
    }));
    for (end, says) in [
        (vec![cleared.clone()], "Goal cleared: tidy"),
        (
            vec![failed.clone(), cleared.clone()],
            "Goal ended without being reached: tidy\nCredit balance is too low",
        ),
        // The person's own, after an error that left the goal.
        (vec![failed, typed, cleared], "Goal cleared: tidy"),
        (
            vec![impossible],
            "Goal ended without being reached: tidy\nthere is no src",
        ),
        (vec![status(json!({ "met": true }))], "Goal ended: tidy"),
        (vec![status(json!({ "over": 1 }))], "Goal ended: tidy"),
    ] {
        let mut lines = vec![set()];
        lines.extend(end);
        let thread = read(&lines);
        assert_eq!(thread.goal(), None, "{says}");
        assert_eq!(notices(&thread), ["Goal set: tidy", says]);
    }
    std::fs::remove_dir_all(&dir).ok();
}

const RESULT: &str = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#;
const FAILED: &str = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["overloaded"],"duration_ms":5}"#;

/// Claude Code takes a message (its uuid is `at`'s of the stand-in) and begins a turn.
fn claude_begins() -> Vec<Step> {
    vec![
        Step::Read,
        fake::initialized(),
        Step::Read,
        fake::session_started("s-1"),
    ]
}

/// A chat with a scripted Claude Code whose record is this file.
fn claude(name: &str, steps: &[Step]) -> (PathBuf, PathBuf, Session) {
    let dir = glint_platform::temp::run_dir(name);
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let script = fake::write(&dir, steps).unwrap();
    let mut session = Session::with_agent(Agent::Claude, &repo, &script.display().to_string());
    let profile = Profile {
        id: "p".into(),
        name: "p".into(),
        agent: Agent::Claude,
        folder: dir.join("config"),
        model: None,
    };
    let folder = glint_agent::history::project_dir_of(Some(&profile), &repo).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    session.set_profile(Some(profile));
    (dir, folder.join("s-1.jsonl"), session)
}

fn quiet(session: &Session) -> bool {
    !session.thread().is_working(Instant::now())
}

/// A turn that ends with the goal still set, well or with an error, says nothing of its end; the
/// record alone does.
#[test]
fn a_turns_end_is_not_the_goals() {
    let mut steps = claude_begins();
    steps.push(Step::Say(told("Goal set: tidy")));
    steps.push(Step::Say(reply("A job goes on in the background.")));
    steps.push(Step::Say(RESULT.into()));
    steps.extend([Step::Read, fake::session_started("s-1")]);
    steps.push(Step::Say(FAILED.into()));
    steps.extend([Step::Read, fake::session_started("s-1")]);
    steps.push(Step::Say(RESULT.into()));
    steps.push(Step::Read);
    let (dir, record, mut session) = claude("glint-goal-turns-end", &steps);
    std::fs::write(&record, set()).unwrap();
    session.send("/goal tidy", &[], Instant::now());
    pump_until(&mut session, |session| session.thread().is_running());
    pump_until(&mut session, quiet);
    assert!(session.thread().goal().is_some());
    session.send("go on", &[], Instant::now());
    pump_until(&mut session, quiet);
    assert_eq!(session.open_goal().unwrap().text, "tidy");
    assert_eq!(notices(session.thread()), ["Goal set: tidy"]);

    std::fs::write(&record, [set(), reached()].join("\n")).unwrap();
    session.send("go on", &[], Instant::now());
    pump_until(&mut session, quiet);
    assert_eq!(session.thread().goal(), None);
    assert_eq!(
        notices(session.thread()),
        [
            "Goal set: tidy",
            "Goal reached: tidy (3 turns)\nall is tidy"
        ]
    );
    drop(session);
    std::fs::remove_dir_all(&dir).ok();
}

/// Claude Code's whole answer to the host's next message, `/goal` or `/goal clear`, which is
/// the `nth` that has a name.
fn answers_goal(nth: usize, text: &str) -> Vec<Step> {
    let lifecycle = |state: &str| {
        Step::Say(format!(
            r#"{{"type":"command_lifecycle","command_uuid":"{{uuid:{nth}}}","state":"{state}"}}"#
        ))
    };
    vec![
        Step::Read,
        lifecycle("queued"),
        lifecycle("started"),
        fake::session_started("s-1"),
        Step::Say(told(text)),
        Step::Say(format!(
            r#"{{"type":"result","subtype":"success","is_error":false,"num_turns":0,"local_command":"goal","user_message_uuids":["{{uuid:{nth}}}"]}}"#
        )),
        lifecycle("completed"),
    ]
}

/// With no record to read, `/goal` is asked once after each turn. Neither it nor its answer is in
/// the conversation or the title, and it is no turn. After a turn that failed the chat does not
/// count as working while Glint asks: what the person writes would wait in the queue, which a
/// failed turn holds.
#[test]
fn asks_where_there_is_no_record() {
    let mut steps = claude_begins();
    steps.push(Step::Say(told("Goal set: tidy")));
    steps.push(Step::Say(RESULT.into()));
    steps.extend(answers_goal(
        2,
        "Goal active: tidy (4 turns)\nLast check: not all",
    ));
    steps.extend([Step::Read, fake::session_started("s-1")]);
    steps.push(Step::Say(FAILED.into()));
    let mut held = answers_goal(4, "Goal active: tidy (5 turns)\nLast check: not all");
    held.insert(1, Step::Wait("answer".into()));
    steps.extend(held);
    steps.extend([Step::Read, fake::session_started("s-1")]);
    steps.push(Step::Say(reply("Tidied.")));
    steps.push(Step::Say(RESULT.into()));
    steps.extend(answers_goal(6, "No goal set. Usage: `/goal <condition>`"));
    steps.push(Step::Read);
    let (dir, _, mut session) = claude("glint-goal-no-record", &steps);
    let asked = || {
        let sent = sent(&dir).into_iter();
        let sent = sent.filter_map(|line| Some(line.pointer("/message/content")?.to_string()));
        sent.collect::<Vec<_>>()
    };
    let rounds = |session: &Session| session.thread().goal().map(|goal| goal.turns);
    session.send("/goal tidy", &[], Instant::now());
    pump_until(&mut session, |session| rounds(session) == Some(Some(4)));
    assert!(quiet(&session));
    let title = session.thread().title().map(str::to_string);

    session.send("go on", &[], Instant::now());
    pump_until(&mut session, |_| asked().len() == 4);
    assert!(quiet(&session), "it waits for nothing");
    fake::open_gate(&dir, "answer").unwrap();
    pump_until(&mut session, |session| rounds(session) == Some(Some(5)));

    session.send("try again", &[], Instant::now());
    pump_until(&mut session, |session| rounds(session).is_none());
    pump_until(&mut session, quiet);
    assert_eq!(
        shown(&session),
        [
            "person: /goal tidy",
            "notice: Goal set: tidy",
            "end",
            "person: go on",
            "end",
            "person: try again",
            "agent: Tidied.",
            "end",
            "notice: Goal ended: tidy"
        ]
    );
    assert_eq!(session.thread().title().map(str::to_string), title);
    let asks = asked()
        .iter()
        .map(|sent| sent.contains(r#""/goal""#))
        .collect::<Vec<_>>();
    assert_eq!(asks, [false, true, false, true, false, true]);
    drop(session);
    std::fs::remove_dir_all(&dir).ok();
}

/// The person clears the goal in a turn: it goes when that ends, before the message that waits,
/// unless they take it back. Words do as the button does.
#[test]
fn clearing_waits_for_claudes_turn() {
    let mut steps = claude_begins();
    steps.push(Step::Say(told("Goal set: tidy")));
    steps.push(Step::Wait("turn".into()));
    steps.push(Step::Say(RESULT.into()));
    steps.extend(answers_goal(2, "Goal cleared: tidy"));
    steps.extend([Step::Read, fake::session_started("s-1")]);
    steps.push(Step::Say(reply("And the docs.")));
    steps.push(Step::Say(RESULT.into()));
    steps.push(Step::Read);
    let (dir, record, mut session) = claude("glint-goal-clear", &steps);
    std::fs::write(&record, set()).unwrap();
    session.send("/goal tidy", &[], Instant::now());
    pump_until(&mut session, |session| session.thread().goal().is_some());
    let now = Instant::now();
    session.clear_goal(now);
    assert_eq!(session.goal_clearing(), Some(GoalClearing::AfterTurn));
    assert!(session.keep_goal());
    assert_eq!(session.goal_clearing(), None);
    session.follow_up("and the docs", &[], FollowUp::Queue, now);
    session.follow_up("/goal clear", &[], FollowUp::Queue, now);
    assert_eq!(session.queued().len(), 1);
    fake::open_gate(&dir, "turn").unwrap();
    let deadline = Instant::now() + HANG_GUARD;
    while shown(&session).last().is_none_or(|last| last != "end")
        || !shown(&session).contains(&"agent: And the docs.".to_string())
    {
        assert!(Instant::now() < deadline, "{:?}", shown(&session));
        session.pump(Instant::now());
        session.send_due(Instant::now());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        shown(&session),
        [
            "person: /goal tidy",
            "notice: Goal set: tidy",
            "end",
            "notice: Goal cleared: tidy",
            "person: and the docs",
            "agent: And the docs.",
            "end"
        ]
    );
    drop(session);
    std::fs::remove_dir_all(&dir).ok();
}

/// Claude Code goes on towards a goal in the same turn, round after round. Cleared in a round,
/// the goal goes once that is over: no other round starts, the turn does not read as stopped or
/// failed, and the message that waits goes.
#[test]
fn a_clear_ends_the_turn_after_its_round() {
    // Claude Code 2.1.337 does not mark its verdicts. A hook of the person's own is none.
    let own_hook = unmarked(&not_yet("./lint.sh", "two warnings"));
    let verdict = not_yet("tidy", "one is left");
    for verdict in [unmarked(&verdict), verdict] {
        clears_after_the_round(&own_hook, &verdict);
    }
}

fn unmarked(verdict: &str) -> String {
    let mark = r#""goal_not_met":true,"#;
    assert!(verdict.contains(mark), "{verdict}");
    verdict.replace(mark, "")
}

fn clears_after_the_round(own_hook: &str, verdict: &str) {
    let mut steps = claude_begins();
    steps.push(Step::Say(told("Goal set: tidy")));
    steps.push(Step::Wait("round".into()));
    steps.push(Step::Say(own_hook.into()));
    steps.push(Step::Say(reply("No warnings.")));
    steps.push(Step::Say(verdict.into()));
    steps.push(Step::ReadFor(r#""subtype":"interrupt""#.into()));
    steps.push(Step::Say(FAILED.into()));
    steps.extend(answers_goal(2, "Goal cleared: tidy"));
    steps.extend([Step::Read, fake::session_started("s-1")]);
    steps.push(Step::Say(reply("And the docs.")));
    steps.push(Step::Say(RESULT.into()));
    steps.push(Step::Read);
    let (dir, record, mut session) = claude("glint-goal-round", &steps);
    std::fs::write(&record, set()).unwrap();
    session.send("/goal tidy", &[], Instant::now());
    pump_until(&mut session, |session| session.thread().goal().is_some());
    session.follow_up("and the docs", &[], FollowUp::Queue, Instant::now());
    session.clear_goal(Instant::now());
    fake::open_gate(&dir, "round").unwrap();
    let deadline = Instant::now() + HANG_GUARD;
    while !shown(&session).ends_with(&["agent: And the docs.".into(), "end".into()]) {
        assert!(Instant::now() < deadline, "{:?}", shown(&session));
        session.pump(Instant::now());
        session.send_due(Instant::now());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        shown(&session),
        [
            "person: /goal tidy",
            "notice: Goal set: tidy",
            "agent: No warnings.",
            "notice: Not there yet: one is left",
            "end",
            "notice: Goal cleared: tidy",
            "person: and the docs",
            "agent: And the docs.",
            "end"
        ]
    );
    drop(session);
    std::fs::remove_dir_all(&dir).ok();
}

/// An error only the person can put right clears the goal in Claude Code, which writes it as if
/// the person had: the chat says the goal was not reached, and why.
#[test]
fn an_error_ends_the_goal() {
    let mut steps = claude_begins();
    steps.push(Step::Say(told("Goal set: tidy")));
    steps.push(Step::Say(
        r#"{"type":"assistant","error":"billing_error","message":{"id":"e","content":[{"type":"text","text":"Credit balance is too low"}]}}"#.into(),
    ));
    steps.push(Step::Say(
        r#"{"type":"result","subtype":"success","is_error":true,"result":"Credit balance is too low","duration_ms":5}"#.into(),
    ));
    steps.extend(answers_goal(2, "No goal set. Usage: `/goal <condition>`"));
    steps.push(Step::Read);
    let (dir, _, mut session) = claude("glint-goal-error", &steps);
    session.send("/goal tidy", &[], Instant::now());
    pump_until(&mut session, |session| {
        shown(session)
            .last()
            .is_some_and(|last| last.starts_with("notice: Goal ended"))
    });
    assert_eq!(
        shown(&session).last().unwrap(),
        "notice: Goal ended without being reached: tidy\nCredit balance is too low"
    );
    drop(session);
    std::fs::remove_dir_all(&dir).ok();
}

/// Claude Code's own words that a goal is set, and the turn's end, after its first message.
fn a_turn_sets_it() -> Vec<Step> {
    let mut steps = claude_begins();
    steps.push(Step::Say(told("Goal set: tidy")));
    steps.push(Step::Say(RESULT.into()));
    steps
}

/// The next process of the chat runs `steps`; the one that runs keeps its own.
fn next_process(dir: &Path, steps: &[Step]) -> PathBuf {
    let other = dir.join("next");
    let script = fake::write(&other, steps).unwrap();
    std::fs::rename(&script, dir.join(script.file_name().unwrap())).unwrap();
    other
}

/// A new process of Claude Code whose first message is `/goal clear`.
fn clears_at_the_start() -> Vec<Step> {
    let mut steps = vec![Step::Read, fake::initialized()];
    steps.extend(answers_goal(1, "Goal cleared: tidy"));
    steps.push(Step::Read);
    steps
}

/// Claude Code goes on by itself when its background subagents end, so with a goal the chat
/// works until they do, and then waits for the person.
#[test]
fn background_agents_work_for_the_goal() {
    let background = |tasks: &str| {
        Step::Say(format!(
            r#"{{"type":"system","subtype":"background_tasks_changed","tasks":[{tasks}]}}"#
        ))
    };
    let mut steps = claude_begins();
    steps.push(Step::Say(told("Goal set: tidy")));
    steps.push(background(r#"{"task_id":"b1","task_type":"local_agent"}"#));
    steps.push(Step::Say(RESULT.into()));
    steps.push(Step::Wait("ended".into()));
    steps.push(background(""));
    steps.push(Step::Read);
    let (dir, record, mut session) = claude("glint-goal-background", &steps);
    std::fs::write(&record, set()).unwrap();
    session.send("/goal tidy", &[], Instant::now());
    pump_until(&mut session, |session| {
        shown(session).last().is_some_and(|last| last == "end") && quiet(session)
    });
    assert!(session.is_working(), "a subagent of it does");
    fake::open_gate(&dir, "ended").unwrap();
    pump_until(&mut session, |session| !session.has_background_agents());
    assert!(!session.is_working());
    assert!(session.open_goal().is_some());
    drop(session);
    std::fs::remove_dir_all(&dir).ok();
}

/// A fork and a chat gone back have the goal their conversation has up to there, as Claude Code
/// does; clearing it in a fork that has not begun starts the fork's session.
#[test]
fn a_fork_takes_the_goal_along() {
    let mut steps = a_turn_sets_it();
    steps.extend([Step::Read, fake::session_started("s-1")]);
    steps.push(Step::Say(not_yet("tidy", "one is left")));
    steps.push(Step::Say(RESULT.into()));
    steps.push(Step::Read);
    let (dir, record, mut session) = claude("glint-goal-fork", &steps);
    std::fs::write(&record, set()).unwrap();
    session.send("/goal tidy", &[], Instant::now());
    pump_until(&mut session, |session| session.thread().goal().is_some());
    pump_until(&mut session, quiet);
    session.send("go on", &[], Instant::now());
    pump_until(&mut session, quiet);
    let entries = session.thread().entries().iter();
    let messages: Vec<_> = entries
        .filter(|entry| matches!(entry.kind, EntryKind::User { .. }))
        .map(|entry| entry.id)
        .collect();
    let found = |keep_before| Found {
        keep_before,
        point: ForkPoint::From {
            session: "s-1".into(),
            at: None,
        },
    };
    let turns = |keep_before| {
        let fork = session.forked(&found(keep_before)).unwrap();
        fork.open_goal().map(|goal| goal.turns)
    };
    assert_eq!(turns(None), Some(Some(1)), "all of it");
    assert_eq!(turns(Some(messages[1])), Some(None), "before the verdict");
    assert_eq!(turns(Some(messages[0])), None, "before the goal");

    let mut fork = session.forked(&found(None)).unwrap();
    next_process(&dir, &clears_at_the_start());
    fork.clear_goal(Instant::now());
    pump_until(&mut fork, |fork| fork.open_goal().is_none());
    assert_eq!(fork.session_id(), Some("s-1"), "the name its process gave");
    assert_eq!(notices(fork.thread()).last().unwrap(), "Goal cleared: tidy");

    session.go_back(&found(Some(messages[1]))).unwrap();
    assert!(session.open_goal().is_some());
    session.go_back(&found(Some(messages[0]))).unwrap();
    assert!(session.open_goal().is_none());
    drop((session, fork));
    std::fs::remove_dir_all(&dir).ok();
}

/// The stand-in `script` ends once it is through, instead of waiting for more to read.
fn exits(script: &Path) {
    let text = std::fs::read_to_string(script).unwrap();
    let end = "while IFS= read -r _line; do aside || :; done\n";
    assert!(text.ends_with(end));
    std::fs::write(script, text.replace(end, "exit 0\n")).unwrap();
}

/// Claude Code ends before it answers `/goal clear`: the next process is told, once.
#[test]
fn a_clear_outlives_the_process() {
    let answers = clears_at_the_start();
    let ends = vec![Step::Read, fake::initialized(), Step::Read];
    for (next, cleared) in [(answers, true), (ends, false)] {
        let mut steps = a_turn_sets_it();
        steps.push(Step::Read);
        let (dir, record, mut session) = claude("glint-goal-clear-again", &steps);
        exits(&dir.join("fake-claude"));
        std::fs::write(&record, set()).unwrap();
        session.send("/goal tidy", &[], Instant::now());
        pump_until(&mut session, |session| session.thread().goal().is_some());
        pump_until(&mut session, quiet);
        let next = next_process(&dir, &next);
        if !cleared {
            exits(&dir.join("fake-claude"));
        }
        session.clear_goal(Instant::now());
        pump_until(&mut session, |session| {
            let told = fake::received(&next);
            told.iter().any(|line| line.contains("/goal clear"))
                && session.goal_clearing().is_none()
        });
        assert_eq!(session.open_goal().is_none(), cleared);
        drop(session);
        std::fs::remove_dir_all(&dir).ok();
    }
}

// ----- against a model -----

/// What the person, the disk and the stand-in do, a step at a time.
#[derive(Clone, Debug)]
enum Do {
    Send(&'static str),
    Clear,
    Undo,
    /// `/goal clear`, typed.
    Words,
    Stop,
    /// The record says this, and the stand-in goes on.
    Ends {
        record: Option<String>,
        gate: String,
    },
}

/// What is seen of the goal once a step is done.
#[derive(Clone, Debug, Default, PartialEq)]
struct Seen {
    /// The turns it took, while there is one.
    goal: Option<Option<u32>>,
    clearing: Option<GoalClearing>,
    notices: Vec<String>,
    /// How many messages Claude Code was sent, Glint's own among them.
    told: usize,
    runs: bool,
    works: bool,
}

impl Seen {
    fn of(session: &Session, dir: &Path) -> Self {
        let messages = sent(dir).into_iter().filter(|line| line["type"] == "user");
        Self {
            goal: session.open_goal().map(|goal| goal.turns),
            clearing: session.goal_clearing(),
            notices: notices(session.thread())
                .into_iter()
                .filter(|text| text.contains("oal") || text.starts_with("Not there"))
                .collect(),
            told: messages.count(),
            runs: session.thread().is_running(),
            works: session.is_working(),
        }
    }

    fn over(&mut self, notice: &str) {
        self.goal = None;
        self.clearing = None;
        self.notices.push(notice.into());
    }
}

/// A chat's story: the stand-in's part, and the person's with what is seen after each step. The
/// model is `Seen` itself: the goal is there from its setting to its end, and one the person
/// clears in a turn goes after it, unless it ended there or they took it back.
fn story(rng: &mut Rng) -> (Vec<Step>, Vec<(Do, Seen)>) {
    let has_record = rng.chance(50);
    let mut steps = vec![Step::Read, fake::initialized()];
    let mut played = Vec::new();
    let mut seen = Seen::default();
    for turn in 0..3 {
        // A turn, maybe with a goal set and a look at it.
        let sets = rng.chance(if seen.goal.is_none() { 85 } else { 15 });
        steps.extend([Step::Read, fake::session_started("s-1")]);
        seen.told += 1;
        (seen.runs, seen.works) = (true, true);
        if sets {
            steps.push(Step::Say(told("Goal set: tidy")));
            seen.goal = Some(None);
            seen.notices.push("Goal set: tidy".into());
        }
        if let Some(turns) = &mut seen.goal
            && rng.chance(40)
        {
            steps.push(Step::Say(not_yet("tidy", "one is left")));
            *turns = Some(turns.unwrap_or(0) + 1);
            seen.notices.push("Not there yet: one is left".into());
        }
        let text = if sets { "/goal tidy" } else { "go on" };
        played.push((Do::Send(text), seen.clone()));
        for _ in 0..rng.below(4) {
            let step = match rng.below(3) {
                0 => Do::Undo,
                1 if seen.goal.is_some() => Do::Words,
                _ => Do::Clear,
            };
            match (&step, seen.goal) {
                (Do::Undo, _) => seen.clearing = None,
                (_, Some(_)) => seen.clearing = Some(GoalClearing::AfterTurn),
                (_, None) => seen.notices.push("No goal set".into()),
            }
            played.push((step, seen.clone()));
        }

        // A look at a goal the person cleared ends the turn, though not as Stop does.
        if seen.clearing.is_some() && rng.chance(50) {
            let gate = format!("look-{turn}");
            steps.push(Step::Wait(gate.clone()));
            steps.push(Step::Say(not_yet("tidy", "one is left")));
            steps.push(Step::ReadFor(r#""subtype":"interrupt""#.into()));
            steps.push(Step::Say(FAILED.into()));
            seen.notices.push("Not there yet: one is left".into());
            (seen.runs, seen.works) = (false, false);
            seen.told += 1;
            seen.over("Goal cleared: tidy");
            steps.extend(answers_goal(seen.told, "Goal cleared: tidy"));
            let record = has_record.then(set);
            played.push((Do::Ends { record, gate }, seen.clone()));
            continue;
        }

        // Its end: stopped, failed or well, the goal reached or not.
        let gate = format!("end-{turn}");
        steps.push(Step::Wait(gate.clone()));
        let end = rng.below(4);
        let met = end >= 2 && seen.goal.is_some() && rng.chance(40);
        if end == 0 {
            steps.push(Step::ReadFor(r#""subtype":"interrupt""#.into()));
            played.push((Do::Stop, seen.clone()));
        }
        steps.push(Step::Say(if end == 1 { FAILED } else { RESULT }.into()));
        let lines = if met {
            vec![set(), reached()]
        } else {
            vec![set()]
        };
        let record = (has_record && seen.goal.is_some()).then(|| lines.join("\n"));
        (seen.runs, seen.works) = (false, false);
        let clears = seen.clearing.take().is_some();
        if seen.goal.is_some() && met && has_record {
            seen.over("Goal reached: tidy (3 turns)\nall is tidy");
        } else if seen.goal.is_some() && (clears || (!has_record && end > 0)) {
            // Claude Code is told or asked, by Glint itself.
            seen.told += 1;
            let answer = if met {
                seen.over("Goal ended: tidy");
                "No goal set. Usage: `/goal <condition>`"
            } else if clears {
                seen.over("Goal cleared: tidy");
                "Goal cleared: tidy"
            } else {
                seen.goal = Some(Some(7));
                "Goal active: tidy (7 turns)\nLast check: one is left"
            };
            steps.extend(answers_goal(seen.told, answer));
        }
        played.push((Do::Ends { record, gate }, seen.clone()));

        // Between two turns a clear goes at once.
        if rng.chance(30) {
            if seen.goal.is_some() {
                seen.told += 1;
                seen.over("Goal cleared: tidy");
                steps.extend(answers_goal(seen.told, "Goal cleared: tidy"));
            } else {
                seen.notices.push("No goal set".into());
            }
            played.push((Do::Clear, seen.clone()));
        }
    }
    steps.push(Step::Read);
    (steps, played)
}

/// Whatever order the person's clicks, the turns' ends, the record and Claude Code's answers
/// come in, the goal is seen as the model has it, and Claude Code is told no more than that.
#[test]
fn random_goals_against_a_model() {
    seeds::run(
        "glint-agent",
        "random_goals_against_a_model",
        seeds::DEFAULT_ITERATIONS,
        |rng| {
            let (steps, played) = story(rng);
            let (dir, path, mut session) = claude("glint-goal-model", &steps);
            let mut log = Vec::new();
            for (step, expected) in played {
                log.push(format!("{step:?}"));
                let now = Instant::now();
                match step {
                    Do::Send(text) => {
                        session.send(text, &[], now);
                    }
                    Do::Clear => session.clear_goal(now),
                    Do::Undo => {
                        session.keep_goal();
                    }
                    Do::Words => {
                        session.follow_up("/goal clear", &[], FollowUp::Queue, now);
                    }
                    Do::Stop => session.interrupt(),
                    Do::Ends { record, gate } => {
                        if let Some(record) = record {
                            std::fs::write(&path, record).unwrap();
                        }
                        fake::open_gate(&dir, &gate).unwrap();
                    }
                }
                while Seen::of(&session, &dir) != expected {
                    if now.elapsed() > HANG_GUARD / 4 {
                        assert_eq!(Seen::of(&session, &dir), expected, "after {log:#?}");
                    }
                    session.pump(Instant::now());
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            drop(session);
            std::fs::remove_dir_all(&dir).ok();
        },
    );
}
