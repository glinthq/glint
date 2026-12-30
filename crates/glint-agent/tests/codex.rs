//! Codex's app server as a chat meets it, with its stand-in: MCP servers, a review and a second
//! thread beside the chat's.
//!
//! The stand-ins of `glint_agent::fake` are shell scripts, so these tests run on macOS and
//! Linux.

#![cfg(unix)]

use crate::goal::{pump_until, scripted, sent, shown, wait_for};
use glint_agent::fake::{self, Step, codex as server};
use glint_agent::mcp::{McpServer, McpSignInStep, status::Scope};
use glint_agent::{Agent, EntryKind, PermissionMode, Session};
use glint_platform::timing::HANG_GUARD;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// The chat's MCP servers for Codex: a local one with a tool off, a remote one with a
/// header, and an SSE one Codex does not take.
fn mcp_given() -> glint_agent::mcp::handover::Given {
    use glint_agent::mcp::handover::{AgentKind, hand_over};
    use glint_agent::mcp::{McpServer, Transport};
    let mut echo = McpServer::local("echo", "/usr/local/bin/mcp-echo", &["--loud"]);
    echo.env.insert("ECHO_TOKEN".into(), "t".into());
    echo.disabled_tools = vec!["shout".into()];
    let mut linear = McpServer::remote("linear", Transport::Http, "https://mcp.linear.app/mcp");
    linear
        .headers
        .insert("Authorization".into(), "Bearer x".into());
    let old = McpServer::remote("old", Transport::Sse, "https://old.example/sse");
    hand_over(&[echo, linear, old], &AgentKind::Codex, &|name: &str| {
        Some(std::path::PathBuf::from(name))
    })
}

const NO_SERVERS: &str = r#"{"data":[],"nextCursor":null}"#;

/// A chat's MCP servers in Codex. `thread/start` names each server in a key of its own, since a
/// whole table would replace the person's; one Codex does not take is not given and says why. Their
/// states come while they start and when asked. Sign In opens Codex's page once and asks for the
/// states again when the person is done. A server switched off is gone before the next message.
#[test]
fn a_chats_mcp_servers_in_codex() {
    let started = |json: &str| server::notify("mcpServer/startupStatus/updated", json);
    let mut steps = server::handshake(true);
    steps.extend(server::thread("th-1"));
    steps.push(started(
        r#"{"name":"linear","status":"failed","failureReason":"reauthenticationRequired","error":"401"}"#,
    ));
    steps.push(Step::Read);
    steps.push(server::answer(
        5,
        r#"{"data":[{"name":"echo","runtimeStatus":"connected","authStatus":"unsupported","tools":{"echo":{"name":"echo","description":"Says it back","inputSchema":{}}}},{"name":"figma","runtimeStatus":"connected","authStatus":"oAuth","tools":{}}],"nextCursor":null}"#,
    ));
    steps.push(started(r#"{"name":"echo","status":"ready"}"#));
    steps.extend(server::turn(6, "turn-1"));
    steps.extend(server::turn_ended("turn-1"));
    // Sign In (7), and the states once the person is done (8).
    let page = "https://mcp.linear.app/authorize?c=1";
    let login = json!({"authorizationUrl": page, "loginId": "l-1"}).to_string();
    steps.extend([Step::Read, server::answer(7, &login)]);
    steps.push(Step::Wait("done".into()));
    steps.push(server::notify(
        "mcpServer/oauthLogin/completed",
        r#"{"name":"linear","success":true,"threadId":"th-1","loginId":"l-1"}"#,
    ));
    steps.extend([Step::Read, server::answer(8, NO_SERVERS)]);
    // The thread with the new servers (9), their states (10) and the second turn (11).
    let resumed = r#"{"thread":{"id":"th-1"},"model":"gpt-6-luna","modelProvider":"openai"}"#;
    steps.extend([Step::Read, server::answer(9, resumed)]);
    steps.extend([Step::Read, server::answer(10, NO_SERVERS)]);
    steps.extend(server::turn(11, "turn-2"));
    steps.extend(server::turn_ended("turn-2"));
    let (dir, mut session) = scripted("glint-codex-mcp", &steps);

    let mut given = mcp_given();
    assert_eq!(given.not_given.len(), 1);
    assert_eq!(given.not_given[0].reason, "Codex does not take SSE servers");
    session.set_mcp(given.clone());
    session.send("hi", &[], Instant::now());
    pump_until(&mut session, |session| !session.thread().is_running());
    let start = wait_for(&mut session, &dir, "thread/start", 0);
    let echo = json!({ "command": "/usr/local/bin/mcp-echo", "args": ["--loud"], "env": { "ECHO_TOKEN": "t" }, "disabled_tools": ["shout"] });
    let linear = json!({ "url": "https://mcp.linear.app/mcp", "http_headers": { "Authorization": "Bearer x" } });
    let both = json!({ "mcp_servers.echo": echo, "mcp_servers.linear": linear });
    assert_eq!(start["params"]["config"], both);
    assert!(start["params"].get("mcp_servers").is_none());
    // Codex tells of the servers' start only to who has not opted out of it.
    let unheard = &sent(&dir)[0]["params"]["capabilities"]["optOutNotificationMethods"];
    let unheard = unheard.as_array().expect("what Glint does not hear");
    assert!(!unheard.contains(&json!("mcpServer/startupStatus/updated")));
    let mut states: Vec<_> = session
        .mcp_statuses()
        .iter()
        .map(|status| {
            (
                status.name.clone(),
                status.label("Codex"),
                status.scope.clone(),
            )
        })
        .collect();
    states.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        states,
        [
            ("echo".into(), "Connected · 1 tool".into(), Scope::Glint),
            ("figma".into(), "Connected".into(), Scope::Own(None)),
            ("linear".into(), "Needs sign-in".into(), Scope::Glint),
        ]
    );

    let step = |session: &Session| session.mcp_sign_in_state().map(|state| state.step.clone());
    session.mcp_sign_in("linear");
    let login = wait_for(&mut session, &dir, "mcpServer/oauth/login", 0);
    let asked = json!({ "name": "linear", "threadId": "th-1" });
    assert_eq!(login["params"], asked);
    pump_until(&mut session, |session| {
        step(session) == Some(McpSignInStep::Waiting)
    });
    assert_eq!(session.take_mcp_pages(), [page]);
    fake::open_gate(&dir, "done").unwrap();
    pump_until(&mut session, |session| step(session).is_none());
    wait_for(&mut session, &dir, "mcpServerStatus/list", 1);

    given.servers.retain(|server| server.name != "linear");
    session.set_mcp(given);
    session.send("again", &[], Instant::now());
    let resume = wait_for(&mut session, &dir, "thread/resume", 0);
    assert_eq!(resume["params"]["threadId"], "th-1");
    assert_eq!(
        resume["params"]["config"],
        json!({ "mcp_servers.echo": echo })
    );
    let turn = wait_for(&mut session, &dir, "turn/start", 1);
    assert_eq!(turn["params"]["threadId"], "th-1");
    pump_until(&mut session, |session| !session.thread().is_running());
    drop(session);
    std::fs::remove_dir_all(&dir).ok();
}

/// `mcpServer/elicitation/request` is a pending question with the server's name, message and
/// fields, answered as MCP says; it is no longer declined unseen.
#[test]
fn elicitation_is_asked() {
    use glint_agent::mcp::question::{Answer, QuestionKind};
    let dir = glint_platform::temp::run_dir("glint-codex-mcp-elicit");
    let mut steps = server::handshake(true);
    steps.extend(server::thread("th-1"));
    steps.extend(server::turn(5, "turn-1"));
    steps.push(Step::Say(
        r#"{"id":99,"method":"mcpServer/elicitation/request","params":{"serverName":"linear","threadId":"th-1","turnId":"turn-1","message":"Which team?","mode":"form","requestedSchema":{"type":"object","properties":{"team":{"type":"string","enum":["eng","ops"]}},"required":["team"]}}}"#
            .into(),
    ));
    steps.push(Step::Read);
    steps.extend(server::turn_ended("turn-1"));
    let script = fake::write(&dir, &steps).unwrap();
    let mut session = Session::with_agent(Agent::Codex, &dir, &script.display().to_string());
    session.send("file it", &[], Instant::now());
    pump_until(&mut session, |session| {
        !session.thread().pending_mcp_questions().is_empty()
    });
    let question = session.thread().pending_mcp_questions()[0].clone();
    assert_eq!(question.server, "linear");
    assert_eq!(question.message, "Which team?");
    let QuestionKind::Form(fields) = &question.kind else {
        panic!("a form")
    };
    assert_eq!(fields[0].name, "team");
    assert!(fields[0].required);
    assert!(
        !sent(&dir).iter().any(|message| message["id"] == 99),
        "not declined unseen"
    );
    session.answer_mcp_question(&question.request_id, &Answer::Decline);
    let deadline = Instant::now() + HANG_GUARD;
    let answer = loop {
        session.pump(Instant::now());
        if let Some(answer) = sent(&dir).into_iter().find(|message| message["id"] == 99) {
            break answer;
        }
        assert!(Instant::now() < deadline, "no answer");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(answer["result"], json!({ "action": "decline" }));
    pump_until(&mut session, |session| !session.thread().is_running());
    drop(session);
    std::fs::remove_dir_all(&dir).ok();
}

/// The review shows once, though Codex sends it twice, and what Codex wrote to its reviewer is not
/// the person's message; what the reviewer writes meanwhile is not shown. A message with other
/// words after a review is.
#[test]
fn a_review_shows_once() {
    for (name, after, last) in [
        ("same", "No bugs found.", None),
        (
            "other",
            "No bugs left either.",
            Some("agent: No bugs left either."),
        ),
    ] {
        let mut steps = server::handshake(true);
        steps.extend(server::thread("th-1"));
        steps.extend(server::takes_settings());
        steps.extend(server::review_begins("turn-1", "current changes"));
        steps.push(server::notify(
            "item/agentMessage/delta",
            r#"{"itemId":"draft","delta":"{\"findings\":"}"#,
        ));
        steps.push(Step::Wait("reviewed".into()));
        steps.push(server::item(
            "completed",
            r#"{"type":"exitedReviewMode","id":"out","review":"No bugs found."}"#,
        ));
        for piece in after.split_inclusive(' ') {
            steps.push(server::notify(
                "item/agentMessage/delta",
                &json!({"itemId": "again", "delta": piece}).to_string(),
            ));
        }
        steps.push(server::item(
            "completed",
            &json!({"type": "agentMessage", "id": "again", "text": after}).to_string(),
        ));
        steps.extend(server::turn_ended("turn-1"));
        let (dir, mut session) = scripted(&format!("glint-codex-review-{name}"), &steps);
        session.send("/review", &[], Instant::now());
        assert!(session.thread().is_running(), "{name}: it works at once");
        pump_until(&mut session, |session| shown(session).len() == 2);
        assert_eq!(
            shown(&session),
            ["person: /review", "step: Reviewing: current changes"],
            "{name}"
        );
        fake::open_gate(&dir, "reviewed").unwrap();
        pump_until(&mut session, |session| !session.thread().is_running());
        let mut expected = vec![
            "person: /review",
            "step: Reviewed: current changes",
            "agent: No bugs found.",
        ];
        expected.extend(last);
        expected.push("end");
        assert_eq!(shown(&session), expected, "{name}");
        drop(session);
        std::fs::remove_dir_all(&dir).ok();
    }
}

// ----- questions beside the chat -----

/// The side thread is a fork written nowhere that may only read and asks nobody, with no MCP
/// servers; what it asks all the same is refused unseen.
#[test]
fn a_side_thread_changes_nothing() {
    let dir = glint_platform::temp::run_dir("glint-codex-side");
    let mut steps = server::handshake(true);
    steps.extend(server::thread("th-1"));
    steps.extend(server::turn_in("th-1", "turn-1"));
    steps.extend(server::turn_ended_in("th-1", "turn-1"));
    steps.extend(server::forks("side-1"));
    steps.extend(server::turn_in("side-1", "st-1"));
    let asks = [
        (
            "item/commandExecution/requestApproval",
            r#""itemId":"x","command":"rm -rf .""#,
        ),
        (
            "item/commandExecution/requestApproval",
            r#""itemId":"x","command":"rm","availableDecisions":["accept","cancel"]"#,
        ),
        ("item/fileChange/requestApproval", r#""itemId":"y""#),
        (
            "item/permissions/requestApproval",
            r#""permissions":{"network":true}"#,
        ),
        ("item/tool/requestUserInput", r#""questions":[]"#),
        (
            "mcpServer/elicitation/request",
            r#""serverName":"s","message":"?""#,
        ),
        ("item/tool/call", r#""tool":"x""#),
    ];
    for (number, (method, params)) in asks.iter().enumerate() {
        steps.push(Step::Say(format!(
            r#"{{"method":"{method}","id":{},"params":{{"threadId":"side-1",{params}}}}}"#,
            100 + number
        )));
        steps.push(Step::Read);
    }
    steps.extend(server::says_in("side-1", "a", "No."));
    steps.extend(server::turn_ended_in("side-1", "st-1"));
    let script = fake::write(&dir, &steps).unwrap();

    let mut session = Session::with_agent(Agent::Codex, &dir, &script.display().to_string());
    session.set_mode(PermissionMode::Bypass);
    session.set_effort(Some("high"));
    session.set_mcp(glint_agent::mcp::handover::Given {
        servers: vec![McpServer::local("db", "db-server", &[])],
        ..Default::default()
    });
    session.send("Hi", &[], Instant::now());
    pump_until(&mut session, |session| !session.thread().is_running());
    assert!(session.ask_beside("Would you delete it?"));
    let deadline = Instant::now() + HANG_GUARD;
    while session.side().waiting().is_some() && Instant::now() < deadline {
        session.pump(Instant::now());
        assert!(session.thread().pending_permissions().is_empty());
        assert!(session.thread().pending_mcp_questions().is_empty());
        std::thread::sleep(Duration::from_millis(3));
    }
    assert_eq!(session.side().items()[0].answer, "No.");
    assert_eq!(session.mode(), PermissionMode::Bypass);

    let sent: Vec<Value> = fake::received(&dir)
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let of = |method: &str| {
        let of: Vec<&Value> = sent.iter().filter(|l| l["method"] == method).collect();
        of.last().copied().cloned().unwrap_or_default()
    };
    let fork = of("thread/fork");
    let fork = &fork["params"];
    assert_eq!(fork["threadId"], "th-1");
    assert_eq!(fork["ephemeral"], true);
    assert_eq!(fork["excludeTurns"], true);
    assert_eq!(fork["sandbox"], "read-only");
    assert_eq!(fork["approvalPolicy"], "never");
    // Codex adds tables up, so each of the person's servers is switched off by name.
    let config = json!({
        "mcp_servers": { "tracker": { "enabled": false }, "a.b": { "enabled": false } },
        "features": { "apps": false, "plugins": false },
    });
    assert_eq!(fork["config"], config);
    let told = fork["developerInstructions"].as_str().unwrap();
    assert!(told.contains("do not change files"), "{told}");
    let turn = of("turn/start");
    let turn = &turn["params"];
    assert_eq!(turn["threadId"], "side-1");
    assert_eq!(turn["sandboxPolicy"], json!({ "type": "readOnly" }));
    assert_eq!(turn["approvalPolicy"], "never");
    assert_eq!(turn["effort"], "high");
    let answer = |id: u64| {
        sent.iter()
            .find(|line| line["id"] == id && line["method"].is_null())
    };
    let result = |id: u64| answer(id).map(|line| line["result"].clone());
    assert_eq!(result(100), Some(json!({ "decision": "decline" })));
    assert_eq!(result(101), Some(json!({ "decision": "cancel" })));
    assert_eq!(result(102), Some(json!({ "decision": "decline" })));
    assert_eq!(result(103).unwrap()["permissions"], json!({}));
    assert_eq!(result(104), Some(json!({ "answers": {} })));
    assert_eq!(result(105).unwrap()["action"], "decline");
    assert_eq!(answer(106).unwrap()["error"]["code"], -32601);
    drop(session);
    std::fs::remove_dir_all(&dir).ok();
}

/// The lines of a turn of the chat and of one beside it come over one pipe in any order, also
/// before the fork is answered, and each gets only its own. Replay a failure with
/// `SEED=<seed> cargo test -p glint-agent random_two_threads`.
#[test]
fn random_two_threads_on_one_connection() {
    glint_platform::seeds::run("glint-agent", "random_two_threads", 20, |rng| {
        let dir = glint_platform::temp::run_dir("glint-codex-two");
        // Each thread's lines in their order, and the messages they say.
        let mut lines = |thread: &str, turn: &str| {
            let (mut steps, mut said) = (Vec::new(), Vec::new());
            for number in 0..1 + rng.below(4) {
                match rng.below(4) {
                    0 => steps.push(server::notify(
                        "thread/tokenUsage/updated",
                        &format!(
                            r#"{{"threadId":"{thread}","tokenUsage":{{"last":{{"totalTokens":{}}}}}}}"#,
                            if thread == "th-1" { 7 } else { 99_000 }
                        ),
                    )),
                    1 => steps.push(server::notify(
                        "mcpServer/startupStatus/updated",
                        &format!(
                            r#"{{"threadId":"{thread}","name":"of-{thread}","status":"ready"}}"#
                        ),
                    )),
                    _ => {
                        // The same item ids in both: only the thread tells them apart.
                        let text = format!("{thread} says {number}");
                        steps.extend(server::says_in(thread, &format!("m{number}"), &text));
                        said.push(text);
                    }
                }
            }
            let last = format!("{thread} ends");
            steps.extend(server::says_in(thread, "last", &last));
            said.push(last);
            steps.extend(server::turn_ended_in(thread, turn));
            (steps, said)
        };
        let (chat, chat_said) = lines("th-1", "turn-1");
        let (beside, beside_said) = lines("side-1", "st-1");
        let (mut chat, mut beside) = (chat.into_iter(), beside.into_iter());

        let mut steps = server::handshake(true);
        steps.extend(server::thread("th-1"));
        steps.extend(server::turn_in("th-1", "turn-1"));
        // Its first line on disk: only then is there a thread to fork.
        steps.push(server::notify(
            "item/completed",
            r#"{"threadId":"th-1","item":{"type":"userMessage","id":"u","content":[]}}"#,
        ));
        // The person's servers are asked for, and then the fork.
        steps.push(server::request_of("config/read"));
        steps.push(server::answer_last(r#"{"config":{},"origins":{}}"#));
        steps.push(server::request_of("thread/fork"));
        // What the server says of the fork before it answers, and of the chat meanwhile.
        steps.push(server::notify(
            "thread/status/changed",
            r#"{"threadId":"side-1","status":{"type":"idle"}}"#,
        ));
        steps.extend(chat.by_ref().take(rng.below(4)));
        steps.push(server::answer_last(r#"{"thread":{"id":"side-1"}}"#));
        steps.extend(chat.by_ref().take(rng.below(4)));
        steps.extend(server::turn_in("side-1", "st-1"));
        loop {
            let next = if rng.chance(50) {
                chat.next().or_else(|| beside.next())
            } else {
                beside.next().or_else(|| chat.next())
            };
            match next {
                Some(step) => steps.push(step),
                None => break,
            }
        }
        steps.push(Step::Read);
        let script = fake::write(&dir, &steps).unwrap();
        let mut session = Session::with_agent(Agent::Codex, &dir, &script.display().to_string());
        session.send("Go", &[], Instant::now());
        pump_until(&mut session, |session| session.session_id().is_some());
        assert!(session.ask_beside("Why?"));
        pump_until(&mut session, |session| {
            !session.thread().is_running() && session.side().waiting().is_none()
        });
        let texts: Vec<String> = session
            .thread()
            .entries()
            .iter()
            .filter_map(|entry| match &entry.kind {
                EntryKind::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, chat_said);
        assert_eq!(
            shown(&session).iter().filter(|line| *line == "end").count(),
            1
        );
        assert_eq!(session.side().items()[0].answer, beside_said.join("\n\n"));
        assert!(
            session
                .thread()
                .context()
                .is_none_or(|fill| fill.tokens == 7)
        );
        assert!(
            session.mcp_statuses().iter().all(|s| s.name != "of-side-1"),
            "{:?}",
            session.mcp_statuses()
        );
        drop(session);
        std::fs::remove_dir_all(&dir).ok();
    });
}
