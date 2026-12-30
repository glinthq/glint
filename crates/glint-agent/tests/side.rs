//! Questions asked beside a chat, with each agent's stand-in: what reaches the agent, what the
//! person gets, and that the chat knows nothing of it.
//!
//! The stand-ins of `glint_agent::fake` are shell scripts, so these tests run on macOS and
//! Linux.

#![cfg(unix)]

use glint_agent::fake::{self, Step, codex as server};
use glint_agent::thread::Thread;
use glint_agent::{Agent, EntryKind, NoSide, Session, SideFailure, SideState};
use glint_platform::timing::HANG_GUARD;
use serde_json::{Value, json};
use std::path::Path;
use std::time::{Duration, Instant};

fn until(session: &mut Session, what: &str, done: impl Fn(&Session) -> bool) {
    let deadline = Instant::now() + HANG_GUARD;
    while !done(session) && Instant::now() < deadline {
        session.pump(Instant::now());
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(done(session), "{what}: {:?}", session.side());
}

fn chat(agent: Agent, dir: &Path, steps: &[Step]) -> Session {
    let script = fake::write(dir, steps).unwrap();
    Session::with_agent(agent, dir, &script.display().to_string())
}

fn idle(session: &Session) -> bool {
    session.side().waiting().is_none()
}

fn over(session: &Session) -> bool {
    !session.thread().is_running()
}

fn state(session: &Session) -> &SideState {
    &session.side().items().last().expect("a question").state
}

/// What the chat has: its entries without their times, its session, title and context.
fn told(thread: &Thread) -> Vec<String> {
    let mut all: Vec<String> = thread
        .entries()
        .iter()
        .map(|entry| match &entry.kind {
            EntryKind::User { text, .. } => format!("user {text}"),
            EntryKind::Text { text, .. } => format!("text {text}"),
            EntryKind::TurnEnd(end) => format!("end {:?}", end.error),
            other => format!("{other:?}"),
        })
        .collect();
    all.push(format!("{:?}", thread.session_id()));
    all.push(format!("{:?}", thread.context()));
    all
}

/// The host's lines of this kind that a stand-in read.
fn sent(dir: &Path, method: &str) -> Vec<Value> {
    fake::received(dir)
        .iter()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|line| line["method"] == method || line["request"]["subtype"] == method)
        .collect()
}

const RESULT: &str = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#;

fn claude_says(id: &str, text: &str) -> Step {
    Step::Say(format!(
        r#"{{"type":"assistant","message":{{"id":"{id}","content":[{{"type":"text","text":"{text}"}}],"usage":{{"input_tokens":1200}}}}}}"#
    ))
}

/// Claude Code's first turn waits at the gate `turn`; `beside` comes meanwhile.
fn claude_turn(beside: Vec<Step>) -> Vec<Step> {
    let mut steps = vec![
        Step::Read,
        fake::initialized(),
        Step::Read,
        fake::session_started("s-1"),
        claude_says("m1", "I start."),
    ];
    steps.extend(beside);
    steps.extend([
        Step::Wait("turn".into()),
        claude_says("m2", "Done."),
        Step::Say(RESULT.into()),
    ]);
    steps
}

/// The same with Codex.
fn codex_turn(beside: Vec<Step>) -> Vec<Step> {
    let mut steps = server::handshake(true);
    steps.extend(server::thread("th-1"));
    steps.extend(server::turn_in("th-1", "turn-1"));
    steps.extend(server::says_in("th-1", "m1", "I start."));
    steps.push(context("th-1", 1200));
    steps.extend(beside);
    steps.push(Step::Wait("turn".into()));
    steps.extend(server::says_in("th-1", "m2", "Done."));
    steps.extend(server::turn_ended_in("th-1", "turn-1"));
    steps
}

fn context(thread: &str, tokens: u64) -> Step {
    server::notify(
        "thread/tokenUsage/updated",
        &format!(
            r#"{{"threadId":"{thread}","tokenUsage":{{"last":{{"totalTokens":{tokens}}},"modelContextWindow":1000}}}}"#
        ),
    )
}

/// A question answered in the side thread `thread`.
fn beside(thread: &str, answer: &str) -> Vec<Step> {
    let turn = format!("{thread}-turn");
    let mut steps = server::turn_in(thread, &turn);
    steps.extend(server::says_in(thread, &format!("{turn}-m"), answer));
    steps.push(context(thread, 99_000));
    steps.extend(server::turn_ended_in(thread, &turn));
    steps
}

fn forked(thread: &str, answer: &str) -> Vec<Step> {
    let mut steps = server::forks(thread);
    steps.extend(beside(thread, answer));
    steps
}

/// Questions asked while a turn runs are answered one at a time, the turn goes on and ends by
/// itself, and the chat has what it would have had. Claude Code answers each question alone, so the
/// second one carries the first and its answer.
#[test]
fn the_chat_is_untouched() {
    for agent in [Agent::Claude, Agent::Codex] {
        let run = |asks: bool| {
            let dir = glint_platform::temp::run_dir("glint-side-untouched");
            let steps = match (agent, asks) {
                (Agent::Claude, true) => claude_turn(vec![
                    fake::asked_beside(),
                    fake::answers_beside("To fix **it**.", false),
                    fake::asked_beside(),
                    fake::answers_beside("Yes.", false),
                ]),
                (Agent::Claude, false) => claude_turn(Vec::new()),
                (_, true) => {
                    let mut asked = forked("side-1", "To fix **it**.");
                    asked.extend(beside("side-1", "Yes."));
                    codex_turn(asked)
                }
                (_, false) => codex_turn(Vec::new()),
            };
            let mut session = chat(agent, &dir, &steps);
            assert_eq!(session.no_side(), Some(NoSide::NothingSaid));
            assert!(!session.ask_beside("Too early?"));
            session.send("Fix it", &[], Instant::now());
            until(&mut session, "the turn's beginning", |session| {
                told(session.thread()).iter().any(|e| e == "text I start.")
            });
            if asks {
                assert!(session.ask_beside(" Why this file? "));
                assert!(!session.ask_beside("Another?"), "one at a time");
                until(&mut session, "the answer", idle);
                assert!(session.ask_beside("Sure?"));
                until(&mut session, "the second answer", idle);
                let items = session.side().items().iter();
                let items: Vec<_> = items
                    .map(|item| (item.question.as_str(), item.answer.as_str(), &item.state))
                    .collect();
                let answered = &SideState::Answered;
                assert_eq!(
                    items,
                    [
                        ("Why this file?", "To fix **it**.", answered),
                        ("Sure?", "Yes.", answered),
                    ]
                );
                assert!(!over(&session), "the turn goes on");
            }
            if asks && agent == Agent::Claude {
                let asked = sent(&dir, "side_question");
                let question = |nth: usize| asked[nth]["request"]["question"].as_str().unwrap();
                assert_eq!(question(0), "Why this file?");
                let earlier = "[Question]\nWhy this file?\n[Answer]\nTo fix **it**.";
                let second = question(1);
                assert!(
                    second.contains(earlier) && second.ends_with("Sure?"),
                    "{second}"
                );
            }
            fake::open_gate(&dir, "turn").unwrap();
            until(&mut session, "the turn's end", over);
            let told = told(session.thread());
            drop(session);
            std::fs::remove_dir_all(&dir).ok();
            told
        };
        assert_eq!(run(true), run(false), "{agent:?}");
    }
}

/// A follow-up goes on in the side thread; once the chat has had a turn, the next question goes to
/// a new fork, with the earlier ones before it, and the old one is let go of.
#[test]
fn the_fork_follows_the_chat() {
    let dir = glint_platform::temp::run_dir("glint-side-follows");
    let mut steps = codex_turn(Vec::new());
    steps.extend(forked("side-1", "One."));
    steps.extend(beside("side-1", "Two."));
    steps.extend(server::turn_in("th-1", "turn-2"));
    steps.extend(server::says_in("th-1", "m3", "More."));
    steps.extend(server::turn_ended_in("th-1", "turn-2"));
    steps.extend(forked("side-2", "Three."));
    let mut session = chat(Agent::Codex, &dir, &steps);
    fake::open_gate(&dir, "turn").unwrap();
    session.send("Fix it", &[], Instant::now());
    until(&mut session, "the first turn", over);
    for question in ["First?", "Second?"] {
        assert!(session.ask_beside(question));
        until(&mut session, question, idle);
    }
    assert_eq!(sent(&dir, "thread/fork").len(), 1);
    session.send("Go on", &[], Instant::now());
    until(&mut session, "the second turn", over);
    assert!(session.ask_beside("Third?"));
    until(&mut session, "the third answer", idle);

    let answers: Vec<&str> = session
        .side()
        .items()
        .iter()
        .map(|item| item.answer.as_str())
        .collect();
    assert_eq!(answers, ["One.", "Two.", "Three."]);
    let forks = sent(&dir, "thread/fork");
    assert_eq!(forks.len(), 2);
    assert!(
        forks
            .iter()
            .all(|fork| fork["params"]["threadId"] == "th-1")
    );
    let left = sent(&dir, "thread/unsubscribe");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["params"]["threadId"], "side-1");
    let beside: Vec<(String, String)> = sent(&dir, "turn/start")
        .iter()
        .map(|turn| {
            let text = |value: &Value| value.as_str().unwrap().to_string();
            let params = &turn["params"];
            (text(&params["threadId"]), text(&params["input"][0]["text"]))
        })
        .filter(|(thread, _)| thread != "th-1")
        .collect();
    assert_eq!(beside[0], ("side-1".into(), "First?".into()));
    // The side thread remembers the first one.
    assert_eq!(beside[1], ("side-1".into(), "Second?".into()));
    assert_eq!(beside[2].0, "side-2");
    for part in ["First?", "One.", "Second?", "Two.", "Third?"] {
        assert!(beside[2].1.contains(part), "{part}: {}", beside[2].1);
    }
    drop(session);
    std::fs::remove_dir_all(&dir).ok();
}

/// A question taken back is withdrawn from the agent, its late answer goes nowhere, and
/// the next one is answered.
#[test]
fn a_question_taken_back() {
    let dir = glint_platform::temp::run_dir("glint-side-back");
    let steps = claude_turn(vec![
        fake::asked_beside(),
        Step::ReadFor("control_cancel_request".into()),
        fake::answers_beside("Too late.", false),
        fake::asked_beside(),
        fake::answers_beside("In time.", false),
    ]);
    let mut session = chat(Agent::Claude, &dir, &steps);
    session.send("Fix it", &[], Instant::now());
    assert!(session.ask_beside("Why?"));
    assert_eq!(session.cancel_beside().as_deref(), Some("Why?"));
    assert_eq!(session.cancel_beside(), None);
    assert!(session.side().items().is_empty());
    assert!(session.ask_beside("How?"));
    until(&mut session, "the second answer", idle);
    assert_eq!(session.side().items()[0].answer, "In time.");
    drop(session);

    // Codex's fork may still be on its way: it is let go of once it is there.
    let mut lines = server::forks("side-1");
    lines.insert(3, Step::Wait("fork".into()));
    lines.extend(forked("side-2", "In time."));
    // Or the fork's turn has no name yet: it is stopped once it has one.
    let mut nameless = server::turn_in("side-2", "st-1");
    nameless.insert(1, Step::Wait("named".into()));
    lines.extend(nameless);
    lines.extend(forked("side-3", "At last."));
    let mut session = chat(Agent::Codex, &dir, &codex_turn(lines));
    session.send("Fix it", &[], Instant::now());
    until(&mut session, "the turn's beginning", |session| {
        told(session.thread()).iter().any(|e| e == "text I start.")
    });
    assert!(session.ask_beside("Why?"));
    until(&mut session, "the fork's request", |_| {
        !sent(&dir, "thread/fork").is_empty()
    });
    assert_eq!(session.cancel_beside().as_deref(), Some("Why?"));
    fake::open_gate(&dir, "fork").unwrap();
    assert!(session.ask_beside("How?"));
    until(&mut session, "the second answer", idle);
    assert_eq!(session.side().items()[0].answer, "In time.");

    assert!(session.ask_beside("Where?"));
    // The chat's own turn, the second question's and this one's.
    until(&mut session, "the side turn's request", |_| {
        sent(&dir, "turn/start").len() == 3
    });
    assert_eq!(session.cancel_beside().as_deref(), Some("Where?"));
    assert!(sent(&dir, "turn/interrupt").is_empty());
    fake::open_gate(&dir, "named").unwrap();
    let let_go = |dir: &Path| {
        let left = sent(dir, "thread/unsubscribe").into_iter();
        left.map(|line| line["params"]["threadId"].clone())
            .collect::<Vec<_>>()
    };
    until(&mut session, "the thread is let go of", |_| {
        let_go(&dir).len() == 2
    });
    assert_eq!(let_go(&dir), ["side-1", "side-2"]);
    let stopped: Vec<Value> = sent(&dir, "turn/interrupt")
        .iter()
        .map(|line| line["params"].clone())
        .collect();
    assert_eq!(stopped, [json!({"threadId": "side-2", "turnId": "st-1"})]);
    assert!(session.ask_beside("When?"));
    until(&mut session, "the last answer", idle);
    let last = session.side().items().last().expect("a question");
    assert_eq!(last.answer, "At last.");
    drop(session);
    std::fs::remove_dir_all(&dir).ok();
}

/// Asked again, a question ends no Claude Code whose subagents work in the background.
#[test]
fn background_agents_go_on() {
    let dir = glint_platform::temp::run_dir("glint-side-background");
    let out = "(API error: Not logged in · Please run /login)";
    let mut steps = claude_turn(Vec::new());
    steps.push(Step::Say(
        r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"b1","task_type":"local_agent"}]}"#.into(),
    ));
    steps.extend([fake::asked_beside(), fake::answers_beside(out, true)]);
    steps.extend([fake::asked_beside(), fake::answers_beside("Here.", false)]);
    let mut session = chat(Agent::Claude, &dir, &steps);
    fake::open_gate(&dir, "turn").unwrap();
    session.send("Fix it", &[], Instant::now());
    until(&mut session, "the subagent", |session| {
        over(session) && session.has_background_agents()
    });
    assert!(session.ask_beside("Why?"));
    until(&mut session, "signed out", idle);
    assert_eq!(state(&session), &SideState::Failed(SideFailure::SignedOut));
    let id = session.side().items()[0].id;
    assert!(session.ask_beside_again(id));
    assert!(session.has_background_agents());
    until(&mut session, "the same one's answer", idle);
    assert_eq!(session.side().items()[0].answer, "Here.");
    drop(session);
    std::fs::remove_dir_all(&dir).ok();
}

/// Whatever goes wrong with a question is said in its place and can be asked again; the
/// idle chat does not hear of it.
#[test]
fn a_question_without_an_answer() {
    let dir = glint_platform::temp::run_dir("glint-side-fails");
    let refused = r#"{"type":"control_response","response":{"subtype":"error","request_id":"{request_id}","error":"Unsupported control request subtype: side_question","error_code":"unsupported_request"}}"#;
    let mut steps = claude_turn(Vec::new());
    steps.extend([fake::asked_beside(), Step::Say(refused.into())]);
    let mut session = chat(Agent::Claude, &dir, &steps);
    fake::open_gate(&dir, "turn").unwrap();
    session.send("Fix it", &[], Instant::now());
    until(&mut session, "the turn", over);
    let before = told(session.thread());
    session.ask_beside("Why?");
    until(&mut session, "the refusal", idle);
    assert_eq!(
        state(&session),
        &SideState::Failed(SideFailure::Unsupported)
    );

    // Updated meanwhile: a new one is started for it, on the same session. Another refusal is
    // said in Claude Code's words.
    let other = refused
        .replace("unsupported_request", "busy")
        .replace("Unsupported control request subtype: side_question", "Busy");
    fake::write(
        &dir,
        &[
            Step::Read,
            fake::initialized(),
            fake::asked_beside(),
            Step::Say(other),
            fake::asked_beside(),
            fake::answers_beside("(API error: Not logged in · Please run /login)", true),
        ],
    )
    .unwrap();
    let id = session.side().items()[0].id;
    assert!(session.ask_beside_again(id));
    until(&mut session, "the other refusal", idle);
    let said = SideFailure::Said("Busy".into());
    assert_eq!(state(&session), &SideState::Failed(said));
    assert!(session.ask_beside_again(id));
    until(&mut session, "signed out", idle);
    assert_eq!(state(&session), &SideState::Failed(SideFailure::SignedOut));
    assert!(
        fake::args(&dir).contains("--resume\ns-1"),
        "{}",
        fake::args(&dir)
    );

    // A Claude Code that ends before it answers.
    let script = fake::write(&dir, &[]).unwrap();
    std::fs::write(&script, "#!/bin/sh\necho 'out of memory' >&2\nexit 3\n").unwrap();
    assert!(session.ask_beside_again(id));
    until(&mut session, "the end", idle);
    let SideState::Failed(SideFailure::Said(why)) = state(&session) else {
        panic!("{:?}", session.side());
    };
    assert!(
        why.contains("code 3") && why.contains("out of memory"),
        "{why}"
    );
    assert_eq!(told(session.thread()), before, "the chat is as it was");
    drop(session);

    // Codex: the turn fails, then the server ends.
    let mut steps = codex_turn(Vec::new());
    steps.extend(server::forks("side-1"));
    steps.extend(server::turn_in("side-1", "st-1"));
    steps.push(server::notify(
        "error",
        r#"{"threadId":"side-1","turnId":"st-1","willRetry":false,"error":{"message":"No.","codexErrorInfo":"unauthorized"}}"#,
    ));
    steps.extend(server::forks("side-2"));
    let script = fake::write(&dir, &steps).unwrap();
    // Its end, once it has said all.
    let text = std::fs::read_to_string(&script).unwrap();
    let end = "while IFS= read -r _line; do aside || :; done\n";
    assert!(text.ends_with(end));
    std::fs::write(&script, text.replace(end, "exit 4\n")).unwrap();
    let mut session = Session::with_agent(Agent::Codex, &dir, &script.display().to_string());
    fake::open_gate(&dir, "turn").unwrap();
    session.send("Fix it", &[], Instant::now());
    until(&mut session, "the turn", over);
    let before = told(session.thread());
    session.ask_beside("Why?");
    until(&mut session, "signed out", idle);
    assert_eq!(state(&session), &SideState::Failed(SideFailure::SignedOut));
    let id = session.side().items()[0].id;
    assert!(session.ask_beside_again(id));
    until(&mut session, "the server's end", idle);
    let SideState::Failed(SideFailure::Said(why)) = state(&session) else {
        panic!("{:?}", session.side());
    };
    assert!(why.contains("code 4"), "{why}");
    assert_eq!(told(session.thread()), before, "the chat is as it was");
    drop(session);
    std::fs::remove_dir_all(&dir).ok();
}

/// A chat read back from its record is asked without a message of its own: its agent
/// starts for the question. Ending the agent forgets the questions.
#[test]
fn a_chat_that_is_not_running() {
    let dir = glint_platform::temp::run_dir("glint-side-resumed");
    let thread = || {
        let mut thread = Thread::new();
        thread.show_user("Fix it", Vec::new());
        thread
    };
    let script = fake::write(
        &dir,
        &[
            Step::Read,
            fake::initialized(),
            fake::asked_beside(),
            fake::answers_beside("To fix it.", false),
        ],
    )
    .unwrap();
    let program = script.display().to_string();
    let mut session = Session::resumed(&dir, &program, "s-9", thread());
    assert!(session.ask_beside("Why?"));
    until(&mut session, "Claude Code's answer", idle);
    assert_eq!(state(&session), &SideState::Answered);
    assert!(fake::args(&dir).contains("s-9"));
    session.end_agent();
    assert!(session.side().items().is_empty());
    drop(session);

    let mut steps = server::handshake(true);
    steps.extend(forked("side-1", "To fix it."));
    fake::write(&dir, &steps).unwrap();
    let mut session = Session::resumed_with(Agent::Codex, &dir, &program, "th-9", thread());
    assert!(session.ask_beside("Why?"));
    until(&mut session, "Codex's answer", idle);
    assert_eq!(state(&session), &SideState::Answered);
    assert_eq!(sent(&dir, "thread/fork")[0]["params"]["threadId"], "th-9");
    assert!(
        sent(&dir, "thread/resume").is_empty(),
        "the chat stays closed"
    );
    drop(session);

    let session = Session::resumed_with(Agent::Cursor, &dir, "", "c-1", thread());
    assert_eq!(session.no_side(), Some(NoSide::Agent(Agent::Cursor)));
    std::fs::remove_dir_all(&dir).ok();
}
