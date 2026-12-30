//! Whole conversations with a scripted ACP agent (see [`crate::fake`]): the host numbers its
//! requests from 1 (`initialize`, then the session, then settings and prompts in the order it
//! makes them), so a script answers by number.

// The stand-in agent is a shell script.
#![cfg(unix)]

use super::*;
use crate::fake::{self, Step};
use crate::mcp::handover::Given;
use crate::mcp::{McpServer, Transport};
use crate::rewind::{ForkPoint, WhyNot};
use crate::test_chat::{Chat, Folder};
use crate::thread::{EntryId, EntryKind, ToolStatus};
use crate::tools;
use crate::worktree::ChatWorktree;
use std::time::Duration;

/// The answer to a prompt whose turn ended.
const END: &str = r#"{"stopReason":"end_turn"}"#;
/// Cursor's one way to sign in, for `authMethods`.
const CURSOR_LOGIN: &str = r#"[{"id":"cursor_login","name":"Cursor"}]"#;
/// What Cursor's session lists: its modes and its models.
const CURSOR_LISTS: &str = r#""configOptions":[{"id":"mode","name":"Mode","category":"mode","type":"select","currentValue":"agent","options":[{"value":"agent","name":"Agent"},{"value":"plan","name":"Plan"},{"value":"ask","name":"Ask"}]},{"id":"model","name":"Model","category":"model","type":"select","currentValue":"auto","options":[{"value":"auto","name":"Auto"},{"value":"gpt-6","name":"GPT-6"}]}]"#;

fn gemini() -> Agent {
    Agent::added("gemini", "Gemini CLI")
}

fn answer(id: u64, result: &str) -> Step {
    Step::Say(format!(
        r#"{{"jsonrpc":"2.0","id":{id},"result":{result}}}"#
    ))
}

/// The refusal of request `id`. The code is the protocol's "sign in first".
fn refuse(id: u64, message: &str) -> Step {
    Step::Say(format!(
        r#"{{"jsonrpc":"2.0","id":{id},"error":{{"code":-32000,"message":"{message}"}}}}"#
    ))
}

fn update(json: &str) -> Step {
    Step::Say(format!(
        r#"{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"s-1","update":{json}}}}}"#
    ))
}

fn says(text: &str) -> Step {
    update(&format!(
        r#"{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"{text}"}}}}"#
    ))
}

fn ask(id: &str, method: &str, params: &str) -> Step {
    Step::Say(format!(
        r#"{{"jsonrpc":"2.0","id":"{id}","method":"{method}","params":{params}}}"#
    ))
}

/// `initialize` (request 1) and its answer: what the agent can do beside loading a session and
/// taking pictures (`"name":{…},` each), and how it signs in.
fn handshake(more: &str, sign_in: &str) -> Vec<Step> {
    let can = format!(r#"{more}"loadSession":true,"promptCapabilities":{{"image":true}}"#);
    let result =
        format!(r#"{{"protocolVersion":1,"agentCapabilities":{{{can}}},"authMethods":{sign_in}}}"#);
    vec![Step::Read, answer(1, &result)]
}

/// The answer to request `id` for a session, with what else it lists.
fn session(id: u64, lists: &str) -> Step {
    let more = if lists.is_empty() { "" } else { "," };
    answer(id, &format!(r#"{{"sessionId":"s-1"{more}{lists}}}"#))
}

/// The handshake and a session of an agent with nothing of its own, then `steps`.
fn with_session(steps: impl IntoIterator<Item = Step>) -> Vec<Step> {
    let mut all = handshake("", "[]");
    all.extend([Step::Read, session(2, "")]);
    all.extend(steps);
    all
}

/// The same for Cursor, which lists its modes and its models.
fn with_cursors(steps: impl IntoIterator<Item = Step>) -> Vec<Step> {
    let mut all = handshake("", CURSOR_LOGIN);
    all.extend([Step::Read, session(2, CURSOR_LISTS)]);
    all.extend(steps);
    all
}

/// What the chat says of an agent that wants a sign-in, before the agent's own words.
fn not_signed_in(product: &str) -> String {
    format!(
        "{product} is not signed in, or its session has expired. Sign in below and the message \
         is sent again."
    )
}

/// The texts of the prompts the agent got.
fn prompts(chat: &Chat) -> Vec<String> {
    let read = chat.read();
    let prompts = read
        .iter()
        .filter(|line| line["method"] == "session/prompt");
    let text = |line: &Value| line["params"]["prompt"][0]["text"].as_str().map(Into::into);
    prompts.filter_map(text).collect()
}

/// A model named for a chat is found by its name. One the agent does not have ends the turn before
/// anything is sent, with what it has; one picked from a menu that lists it no more leaves the
/// agent its own, as ever.
#[test]
fn a_model_named_for_a_chat() {
    let reply = |result: &str| {
        Step::Say(format!(
            r#"{{"jsonrpc":"2.0","id":{{id}},"result":{result}}}"#
        ))
    };
    let asked = |text: &str| Step::ReadFor(text.into());
    for (name, named, runs_on) in [
        ("GPT-6", true, Some("gpt-6")),
        ("Auto", true, Some("default")),
        ("gpt-7", true, None),
        ("gpt-7", false, Some("gpt-7")),
    ] {
        let mut steps = with_cursors([]);
        // The agent says that it runs on Auto. It is told so all the same: it may be wrong.
        if named && let Some(model) = runs_on {
            let id = if model == "default" { "auto" } else { model };
            steps.extend([asked(&format!(r#""value":"{id}""#)), reply("{}")]);
        }
        steps.extend([asked(r#""method":"session/prompt""#), reply(END)]);
        let mut chat = Chat::new(Agent::Cursor, "named-model", &steps);
        match named {
            true => chat.set_named_model(name),
            false => chat.set_model(name),
        }
        chat.turn("Hi");
        if let Some(model) = runs_on {
            assert_eq!(chat.model(), model);
            assert_eq!(chat.told(), ["Hi", "end"]);
            assert_eq!(prompts(&chat), ["Hi"]);
            continue;
        }
        let has = "Cursor has no model \"gpt-7\". It has: auto, gpt-6.";
        assert_eq!(chat.told(), ["Hi", &format!("! {has}"), "end"]);
        assert_eq!(prompts(&chat), [""; 0], "nothing was sent");
        // From now on it is known before a chat starts.
        let refused = crate::choose_model(Agent::Cursor, "gpt-7");
        assert_eq!(refused.map_err(|why| why.to_string()), Err(has.to_owned()));
        let known = crate::choose_model(Agent::Cursor, "Auto");
        assert_eq!(known, Ok("auto".to_owned()));
        // The person picks one it has, and the chat goes on.
        chat.set_model("default");
        chat.turn("Hi");
        assert_eq!(prompts(&chat), ["Hi"]);
    }
}

/// A prompt goes only once the agent has answered the mode and the model it was given: Cursor
/// ran one sent right behind them as it was set before. Stop meanwhile sends nothing.
#[test]
fn a_prompt_waits_for_the_settings() {
    let steps = with_cursors([
        Step::Read,
        Step::Read,
        Step::Wait("answers".into()),
        answer(3, "{}"),
        answer(4, "{}"),
        Step::Read,
        answer(5, END),
    ]);
    let mut chat = Chat::new(Agent::Cursor, "settings-first", &steps);
    chat.set_mode(PermissionMode::Plan);
    chat.set_model("gpt-6");
    chat.say("Hi");
    chat.lines(4);
    chat.interrupt();
    chat.until("the turn's end", |chat| !chat.thread().is_running());
    chat.say("Again");
    fake::open_gate(&chat.dir, "answers").expect("the gate");
    chat.until("the turn's end", |chat| !chat.thread().is_running());
    let set = "session/set_config_option";
    let sent = ["initialize", "session/new", set, set, "session/prompt"];
    assert_eq!(chat.methods(), sent);
    assert_eq!(prompts(&chat), ["Again"]);
}

/// An agent that refuses the mode, or the model a chat was started for, gets no prompt: it
/// would run as nobody asked. The next message asks again. A model picked from the menu that
/// is refused is said, and the chat goes on.
#[test]
fn a_refused_setting() {
    type Set = fn(&mut Chat);
    for (what, agent, set, needed) in [
        (
            "Cursor's mode",
            Agent::Cursor,
            (|chat| chat.set_mode(PermissionMode::Plan)) as Set,
            true,
        ),
        (
            "a mode of the agent's own",
            gemini(),
            |chat| chat.set_agent_mode(Some("plan")),
            true,
        ),
        (
            "the model a chat was started for",
            Agent::Cursor,
            |chat| chat.set_named_model("gpt-6"),
            true,
        ),
        (
            "a model of the menu",
            Agent::Cursor,
            |chat| chat.set_model("gpt-6"),
            false,
        ),
    ] {
        let mut steps = with_cursors([Step::Read, refuse(3, "Upgrade your plan"), Step::Read]);
        steps.extend(match needed {
            true => vec![answer(4, "{}"), Step::Read, answer(5, END)],
            false => vec![answer(4, END)],
        });
        let mut chat = Chat::new(agent, "refused", &steps);
        set(&mut chat);
        chat.turn("Hi");
        assert_eq!(chat.told(), ["Hi", "! Upgrade your plan", "end"], "{what}");
        let sent: &[&str] = if needed { &[] } else { &["Hi"] };
        assert_eq!(prompts(&chat), sent, "{what}");
        if needed {
            chat.turn("Again");
            let sent = chat.read();
            assert_eq!(sent[3]["params"], sent[2]["params"], "{what}");
            assert_eq!(prompts(&chat), ["Again"], "{what}");
        }
    }
}

/// A turn of any agent: its words, a command it asks for, its slash commands and its models.
/// What the person answers goes back as one of the agent's own options.
#[test]
fn a_turn_with_a_command_that_asks() {
    let options = r#"[{"optionId":"o-1","name":"Allow","kind":"allow_once"},{"optionId":"o-2","name":"Always allow","kind":"allow_always"},{"optionId":"o-3","name":"Reject","kind":"reject_once"}]"#;
    let end: &[&str] = &["· All three pass.", "end"];
    let limit: &[&str] = &[
        "· All three pass.",
        "end: Gemini CLI reached its limit of steps for one turn.",
    ];
    for (agent, args, always, option, status, stop, ends) in [
        (
            Agent::Cursor,
            "acp\n",
            Some(false),
            "o-1",
            ToolStatus::Done,
            "end_turn",
            end,
        ),
        (
            Agent::Cursor,
            "acp\n",
            Some(true),
            "o-2",
            ToolStatus::Done,
            "end_turn",
            end,
        ),
        (
            gemini(),
            "--acp\n",
            None,
            "o-3",
            ToolStatus::Denied,
            "max_turn_requests",
            limit,
        ),
    ] {
        let row = format!("{agent:?}, always: {always:?}");
        let steps = with_cursors([
            Step::Shell("printf %s \"$AGENT_KEY\" > key".into()),
            Step::Read,
            says("I’ll run "),
            says("the tests."),
            update(
                r#"{"sessionUpdate":"tool_call","toolCallId":"t1","title":"`cargo test`","kind":"execute","status":"pending","rawInput":{"command":"cargo test"}}"#,
            ),
            ask(
                "perm-1",
                "session/request_permission",
                &format!(
                    r#"{{"sessionId":"s-1","toolCall":{{"toolCallId":"t1"}},"options":{options}}}"#
                ),
            ),
            // The person's answer.
            Step::Read,
            update(
                r#"{"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"completed","content":[{"type":"content","content":{"type":"text","text":"ok. 3 passed"}}]}"#,
            ),
            says("All three pass."),
            update(
                r#"{"sessionUpdate":"available_commands_update","availableCommands":[{"name":"summarize","description":"Summarize the chat"}]}"#,
            ),
            answer(3, &format!(r#"{{"stopReason":"{stop}"}}"#)),
        ]);
        let mut chat = Chat::new(agent, "turn", &steps);
        chat.say("Run the tests");
        chat.until("the question", |chat| {
            !chat.thread().pending_permissions().is_empty()
        });
        let tool = |chat: &Chat| chat.thread().tool("t1").cloned().expect("the command");
        assert_eq!(tool(&chat).status, ToolStatus::Running, "{row}");
        let pending = chat.thread().pending_permissions()[0].clone();
        let asks = &pending.request;
        assert_eq!(
            (asks.tool_name.as_str(), &asks.input),
            ("Bash", &json!({"command": "cargo test"})),
            "{row}"
        );
        assert_eq!(asks.tool_use_id.as_deref(), Some("t1"), "{row}");
        assert_eq!(asks.suggestions, [json!("o-2")], "{row}: what Always sends");
        let decision = match always {
            Some(always) => Decision::Allow {
                input: asks.input.clone(),
                permissions: asks
                    .suggestions
                    .iter()
                    .filter(|_| always)
                    .cloned()
                    .collect(),
            },
            None => Decision::Deny {
                message: String::new(),
                interrupt: false,
            },
        };
        chat.decide(&pending.request_id, decision);
        chat.until("the turn's end", |chat| !chat.thread().is_running());

        assert_eq!(
            chat.told(),
            [&["Run the tests", "· I’ll run the tests."], ends].concat(),
            "{row}"
        );
        assert_eq!(tool(&chat).status, status, "{row}");
        assert_eq!(
            tool(&chat).result.map(|result| result.text).as_deref(),
            Some("ok. 3 passed"),
            "{row}"
        );
        assert_eq!(
            (chat.session_id(), chat.signed_in()),
            (Some("s-1"), Some(true)),
            "{row}"
        );
        assert_eq!(chat.commands()[0].name, "summarize", "{row}");
        // The models are the agent's, its own choice first and named for it, once.
        let models: Vec<_> = chat
            .models()
            .iter()
            .map(|model| model.value.as_str())
            .collect();
        assert_eq!(models, ["default", "gpt-6"], "{row}");
        assert!(
            chat.models()[0].description.starts_with("Auto · "),
            "{row}: {:?}",
            chat.models()[0]
        );

        assert_eq!(fake::args(&chat.dir), args, "{row}");
        let key = std::fs::read_to_string(chat.dir.join("key")).expect("what the agent has");
        assert_eq!(
            key,
            if agent == Agent::Cursor { "" } else { "k-1" },
            "{row}: its launch's own"
        );
        assert_eq!(
            chat.methods(),
            ["initialize", "session/new", "session/prompt", "(answer)"],
            "{row}"
        );
        let sent = chat.read();
        assert_eq!(sent[0]["params"]["protocolVersion"], 1, "{row}");
        let can = json!({
            "fs": { "readTextFile": false, "writeTextFile": false },
            "terminal": false,
            "auth": { "terminal": true },
            "session": { "configOptions": { "boolean": {} }, "cursors": {} },
        });
        assert_eq!(sent[0]["params"]["clientCapabilities"], can, "{row}");
        assert_eq!(
            sent[1]["params"],
            json!({ "cwd": *chat.dir, "mcpServers": [] }),
            "{row}"
        );
        let prompt = json!([{ "type": "text", "text": "Run the tests" }]);
        assert_eq!(
            sent[2]["params"],
            json!({ "sessionId": "s-1", "prompt": prompt }),
            "{row}"
        );
        let picked = json!({ "outcome": { "outcome": "selected", "optionId": option } });
        assert_eq!(
            (&sent[3]["id"], &sent[3]["result"]),
            (&json!("perm-1"), &picked),
            "{row}"
        );
    }
}

/// What Grok Build 2.0.15, Cursor's CLI under its new name, answered to `initialize` as
/// `cursor-agent acp` (2026-12-12, Linux, signed out): one sign-in method, `grok.com`, which it
/// calls Cursor, and much of its own in `_meta`.
const GROK_BUILD_INITIALIZE: &str = r#"{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"promptCapabilities":{"image":true,"audio":false,"embeddedContext":true},"mcpCapabilities":{"http":true,"sse":true},"sessionCapabilities":{"list":{},"resume":{},"close":{}},"auth":{},"_meta":{"x.ai/fs_notify":true,"x.ai/capabilities":{"toolOverrides":{"x_keyword_search":false,"x_semantic_search":false,"x_user_search":false,"x_thread_fetch":false}},"x.ai/session/turns/list":true,"x.ai/hooks":{"blockingEvents":["pre_tool_use","stop","subagent_stop"],"decisions":["deny","block"],"stopSignals":["continue","stopReason","additionalContext"]}}},"authMethods":[{"id":"grok.com","name":"Cursor","description":"Sign in with Cursor"}],"_meta":{"currentWorkingDirectory":"/work","agentVersion":"2.0.15","defaultAuthMethodId":null,"availableCommands":[{"name":"compact","description":"Compress conversation history to save context window","input":null}],"modelState":{"currentModelId":"default","availableModels":[{"modelId":"default","name":"Auto","_meta":{"agentType":"grok-build-plan"}}],"_meta":{"acceptsUnlistedModelIds":true}}}}"#;

/// Refused a session, Cursor is asked once to sign in the one way it lists, with what it keeps,
/// and then for the session again. With nothing kept, the chat says why and offers a sign-in.
/// Grok Build is driven the same way: its handshake and its refusals are what it sent, the rest
/// is the stand-in's, since a signed-in run was not possible.
#[test]
fn cursor_tries_its_stored_sign_in_first() {
    let grok_build = vec![Step::Read, answer(1, GROK_BUILD_INITIALIZE)];
    for (start, method) in [
        (handshake("", CURSOR_LOGIN), "cursor_login"),
        (grok_build, "grok.com"),
    ] {
        let refused = [Step::Read, refuse(2, "Authentication required"), Step::Read];
        let kept = [
            answer(3, "{}"),
            Step::Read,
            session(4, ""),
            Step::Read,
            says("Hello."),
            answer(5, END),
        ];
        let steps = [&start[..], &refused, &kept].concat();
        let mut chat = Chat::new(Agent::Cursor, "signed-in", &steps);
        chat.turn("hi");
        assert_eq!(chat.told(), ["hi", "· Hello.", "end"], "{method}");
        assert_eq!(chat.signed_in(), Some(true), "{method}");
        assert!(!chat.thread().needs_sign_in(), "{method}");
        let sent = [
            "initialize",
            "session/new",
            "authenticate",
            "session/new",
            "session/prompt",
        ];
        assert_eq!(chat.methods(), sent);
        assert_eq!(chat.read()[2]["params"]["methodId"], method);

        // Every refusal of Grok Build says the same, and why is in its `data`.
        let why = "Sign-in failed: couldn't reach the sign-in server. Check your connection and try again.";
        let none = Step::Say(format!(
            r#"{{"jsonrpc":"2.0","id":3,"error":{{"code":-32000,"message":"Authentication required","data":"{why}"}}}}"#
        ));
        let steps = [&start[..], &refused, &[none]].concat();
        let mut chat = Chat::new(Agent::Cursor, "signed-out", &steps);
        chat.turn("hi");
        let said = format!(
            "! {}\n\nSign in to Cursor to chat. (Authentication required. {why})",
            not_signed_in("Cursor")
        );
        assert_eq!(chat.told(), ["hi", &said, "end"], "{method}");
        assert_eq!(chat.signed_in(), Some(false), "{method}");
        assert!(chat.thread().needs_sign_in(), "{method}");
        assert_eq!(chat.methods(), sent[..3]);
    }
}

/// Plan mode is the agent's own: it proposes a plan, the person approves it; Cursor keeps the
/// plan and ends the turn, and the chat has it built in its agent mode (as Cursor's own Build
/// button does).
#[test]
fn plan_mode_and_a_model_of_the_agent() {
    let plan = r#""name":"Tidy the tabs","plan":"1. Read.\n2. Fix.""#;
    let steps = with_cursors([
        // The mode and the model, then the prompt.
        Step::Read,
        Step::Read,
        answer(3, "{}"),
        answer(4, "{}"),
        Step::Read,
        update(
            r#"{"sessionUpdate":"tool_call","toolCallId":"c1","title":"Create Plan","kind":"other","status":"pending","rawInput":{"_toolName":"createPlan"}}"#,
        ),
        update(&format!(
            r#"{{"sessionUpdate":"tool_call_update","toolCallId":"c1","title":"Create Plan: Tidy the tabs","rawInput":{{"_toolName":"createPlan",{plan}}}}}"#
        )),
        ask(
            "plan-1",
            "cursor/create_plan",
            &format!(r#"{{"toolCallId":"c1",{plan},"overview":"Two steps.","todos":[]}}"#),
        ),
        // The person's answer.
        Step::Read,
        update(r#"{"sessionUpdate":"tool_call_update","toolCallId":"c1","status":"completed"}"#),
        update(
            r#"{"sessionUpdate":"plan","entries":[{"content":"Read","priority":"high","status":"completed"},{"content":"Fix","priority":"high","status":"pending"}]}"#,
        ),
        answer(5, END),
        // Agent mode, then the build.
        Step::Read,
        answer(6, "{}"),
        Step::Read,
        says("Built."),
        answer(7, END),
    ]);
    let mut chat = Chat::new(Agent::Cursor, "plan", &steps);
    chat.set_mode(PermissionMode::Plan);
    chat.set_model("gpt-6");
    chat.say("Tidy the tabs");
    chat.until("the plan", |chat| {
        !chat.thread().pending_permissions().is_empty()
    });
    // The plan is a step of its own, which the card is about.
    let step = chat.thread().tool("c1").expect("the plan's step");
    assert_eq!(step.name, "ExitPlanMode");
    assert_eq!(step.input["plan"], "1. Read.\n2. Fix.");
    let pending = chat.thread().pending_permissions()[0].clone();
    let asks = pending.request;
    assert_eq!(asks.tool_name, "ExitPlanMode");
    assert_eq!(asks.tool_use_id.as_deref(), Some("c1"));
    let card = "## Tidy the tabs\n\nTwo steps.\n\n1. Read.\n2. Fix.";
    assert_eq!(asks.input["plan"], card);
    let allow = Decision::Allow {
        input: asks.input,
        permissions: Vec::new(),
    };
    chat.decide(&pending.request_id, allow);
    let told = ["Tidy the tabs", "end", "Build the plan.", "· Built.", "end"];
    chat.until("the plan built", |chat| chat.told() == told);
    assert_eq!(chat.mode(), PermissionMode::Ask, "out of plan mode");
    let step = chat.thread().tool("c1").expect("the plan's step");
    assert_eq!(tools::describe(step, None).title, "Plan approved");
    assert!(chat.thread().tool("acp-plan-1").is_some(), "its to-do list");

    let set = |option: &str, value: &str| json!({ "sessionId": "s-1", "configId": option, "value": value });
    let sent = chat.read();
    assert_eq!(sent[2]["params"], set("mode", "plan"));
    assert_eq!(sent[3]["params"], set("model", "gpt-6"));
    let accepted = json!({ "outcome": { "outcome": "accepted" } });
    assert_eq!(sent[5]["result"], accepted);
    assert_eq!(sent[6]["params"], set("mode", "agent"));
    assert_eq!(prompts(&chat), ["Tidy the tabs", "Build the plan."]);
}

/// Stopping answers what waits for the person and cancels the prompt; the agent ends it as
/// cancelled.
#[test]
fn stopping_a_turn() {
    let steps = with_session([
        Step::Read,
        update(
            r#"{"sessionUpdate":"tool_call","toolCallId":"t1","title":"Delete build/","kind":"delete","status":"pending","locations":[{"path":"build"}]}"#,
        ),
        ask(
            "perm-1",
            "session/request_permission",
            r#"{"sessionId":"s-1","toolCall":{"toolCallId":"t1"},"options":[{"optionId":"yes","name":"Allow","kind":"allow_once"},{"optionId":"no","name":"Reject","kind":"reject_once"}]}"#,
        ),
        // The cancelled answer and `session/cancel`.
        Step::Read,
        Step::Read,
        answer(3, r#"{"stopReason":"cancelled"}"#),
    ]);
    let mut chat = Chat::new(Agent::Cursor, "stop", &steps);
    chat.say("Clean up");
    chat.until("the question", |chat| {
        !chat.thread().pending_permissions().is_empty()
    });
    let asks = &chat.thread().pending_permissions()[0].request;
    assert_eq!(asks.tool_name, "Delete");
    assert_eq!(asks.input["file_path"], json!(chat.dir.join("build")));
    chat.interrupt();
    chat.until("the turn's end", |chat| !chat.thread().is_running());
    let last = chat.thread().entries().last().map(|entry| &entry.kind);
    let Some(EntryKind::TurnEnd(end)) = last else {
        panic!("the turn ended: {last:?}");
    };
    assert_eq!((end.stopped, end.error.as_deref()), (true, None));
    let sent = chat.read();
    let cancelled = json!({ "outcome": { "outcome": "cancelled" } });
    assert_eq!(sent[3]["result"], cancelled);
    assert_eq!(sent[4]["method"], "session/cancel");
}

/// Run everything answers each request with an option that allows it, whichever the agent lists
/// first. A chat opened from the past goes on in its session (`session/load`), whose replay it
/// already shows.
#[test]
fn run_everything_answers_for_the_person() {
    let allow = r#"{"optionId":"ok","name":"Allow","kind":"allow_once"}"#;
    let reject = r#"{"optionId":"no","name":"Reject","kind":"reject_once"}"#;
    for (agent, options) in [
        (Agent::Cursor, allow.to_owned()),
        (gemini(), format!("{reject},{allow}")),
    ] {
        let mut steps = handshake("", CURSOR_LOGIN);
        steps.extend([
            Step::Read,
            update(
                r#"{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"earlier"}}"#,
            ),
            says("earlier answer"),
            answer(2, "{}"),
            Step::Read,
            update(
                r#"{"sessionUpdate":"tool_call","toolCallId":"t2","title":"`rm -rf target`","kind":"execute","status":"pending"}"#,
            ),
            ask(
                "perm-2",
                "session/request_permission",
                &format!(
                    r#"{{"sessionId":"s-1","toolCall":{{"toolCallId":"t2"}},"options":[{options}]}}"#
                ),
            ),
            Step::Read,
            update(
                r#"{"sessionUpdate":"tool_call_update","toolCallId":"t2","status":"completed"}"#,
            ),
            answer(3, END),
        ]);
        let mut chat = Chat::resumed(agent, "run-everything", &steps, "s-old");
        chat.set_mode(PermissionMode::Bypass);
        chat.turn("Clean the build");
        assert_eq!(chat.told(), ["Clean the build", "end"], "{agent:?}");
        let ran = chat.thread().tool("t2").map(|tool| tool.status);
        assert_eq!(ran, Some(ToolStatus::Done), "{agent:?}");
        assert_eq!(chat.session_id(), Some("s-old"));
        let sent = chat.read();
        let opened = (&sent[1]["method"], &sent[1]["params"]["sessionId"]);
        assert_eq!(opened, (&json!("session/load"), &json!("s-old")));
        assert_eq!(sent[2]["params"]["sessionId"], "s-old");
        let picked = json!({ "outcome": { "outcome": "selected", "optionId": "ok" } });
        assert_eq!(sent[3]["result"], picked, "{agent:?}");
    }
}

/// An agent that ended mid-chat is started again by the next message, which continues the same
/// session (the answer to `session/load` names none).
#[test]
fn the_next_message_continues_after_the_agent_ended() {
    let first = with_session([Step::Read, says("One."), answer(3, END), Step::Quit]);
    let mut chat = Chat::new(Agent::Cursor, "again", &first);
    chat.turn("one");
    // Its end arrives just after the answer. The next message goes once the chat has let it
    // go: one sent to an agent that is quitting gets lost with it.
    chat.until("its end", |chat| !chat.acp_running());
    let mut again = handshake("", "[]");
    again.extend([
        Step::Read,
        says("One."),
        answer(2, "{}"),
        Step::Read,
        says("Two."),
        answer(3, END),
    ]);
    fake::write(&chat.dir, &again).expect("the script");
    chat.turn("two");
    let told = ["one", "· One.", "end", "two", "· Two.", "end"];
    assert_eq!(chat.told(), told);
    assert_eq!(chat.session_id(), Some("s-1"));
    let sent = ["initialize", "session/load", "session/prompt"];
    assert_eq!(chat.methods(), sent);
    for line in &chat.read()[1..] {
        assert_eq!(line["params"]["sessionId"], "s-1", "{line}");
    }
}

/// Until the agent answers the handshake, the turn says that it is starting (npx and uvx fetch
/// a package the first time). One that does not answer in two minutes, or speaks another
/// version of the protocol, is given up with what it printed, and gets no session.
#[test]
fn a_start_says_what_it_waits_for_and_why_it_fails() {
    let mut steps = handshake("", "[]");
    steps.insert(1, Step::Wait("fetched".into()));
    steps.extend([
        Step::Read,
        session(2, ""),
        Step::Read,
        Step::Wait("thought".into()),
        answer(3, END),
    ]);
    let mut chat = Chat::new(gemini(), "starting", &steps);
    chat.say("hi");
    chat.lines(1);
    assert_eq!(chat.thread().status(), Some("Starting Gemini CLI"));
    fake::open_gate(&chat.dir, "fetched").expect("the gate");
    chat.lines(3);
    assert_eq!(chat.thread().status(), None, "the answer clears it");
    assert!(chat.thread().is_running());
    fake::open_gate(&chat.dir, "thought").expect("the gate");
    chat.until("the turn's end", |chat| !chat.thread().is_running());

    let another = r#"{"protocolVersion":2,"agentCapabilities":{},"authMethods":[]}"#;
    for (printed, answered, why) in [
        (
            "npm warn fetching @google/gemini-cli",
            None,
            "Gemini CLI did not answer in 2 minutes.",
        ),
        (
            "gemini 9.0 speaks ACP v2",
            Some(answer(1, another)),
            "Glint speaks ACP 1; Gemini CLI answered 2.",
        ),
    ] {
        let silent = answered.is_none();
        let mut steps = vec![Step::Warn(printed.into()), Step::Read];
        steps.extend(answered);
        let mut chat = Chat::new(gemini(), "start-fails", &steps);
        chat.say("hi");
        chat.lines(1);
        if silent {
            let start = Instant::now();
            chat.pump(start + Duration::from_secs(60));
            assert!(chat.thread().is_running(), "a minute is not yet too long");
            chat.pump(start + Duration::from_secs(121));
        }
        chat.until("the turn's end", |chat| !chat.thread().is_running());
        let said = format!("! {why}\n{printed}");
        assert_eq!(chat.told(), ["hi", &said]);
        assert_eq!(chat.methods(), ["initialize"]);
    }
}

/// An added agent signs in the way the person picks, of the protocol's ways it lists: its own
/// (no type, `agent`, and the older `env_var`, which the protocol's SDK reads as one) and a
/// terminal's, which is no request. Nothing is sent to sign in unasked. Signed in, the session
/// is asked for again and the message that waited goes.
#[test]
fn an_added_agent_signs_in_with_a_method_it_lists() {
    let lists = r#"[{"id":"google","name":"Log in with Google","description":"Opens the browser"},{"id":"login","name":"Log in from the terminal","type":"terminal","args":["--login"],"env":{"ACP_INTERACTIVE_LOGIN":"1"}},{"id":"agent","name":"Agent","type":"agent"},{"id":"key","name":"Key","type":"env_var"},{"id":"custom","name":"Custom","type":"_custom"},{"id":"future","name":"Future","type":"future"}]"#;
    let mut steps = handshake("", lists);
    steps.extend([
        Step::Read,
        refuse(2, "Authentication required"),
        Step::Read,
        refuse(3, "The browser was closed"),
        Step::Read,
        answer(4, "{}"),
        Step::Read,
        session(5, ""),
        Step::Read,
        says("Hello."),
        answer(6, END),
    ]);
    let mut chat = Chat::new(gemini(), "sign-in", &steps);
    chat.turn("hi");
    let said = format!(
        "! {}\n\nSign in to Gemini CLI to chat. (Authentication required)",
        not_signed_in("Gemini CLI")
    );
    assert_eq!(chat.told(), ["hi", &said, "end"]);
    assert!(chat.thread().needs_sign_in());
    assert_eq!(chat.signed_in(), Some(false));
    assert_eq!(chat.methods(), ["initialize", "session/new"]);
    let terminal = TerminalMethod {
        args: vec!["--login".into()],
        env: [("ACP_INTERACTIVE_LOGIN".to_owned(), "1".to_owned())].into(),
    };
    let method = |id: &str, name: &str, description: Option<&str>, terminal| AuthMethod {
        id: id.into(),
        name: name.into(),
        description: description.map(Into::into),
        terminal,
    };
    let offered = [
        method(
            "google",
            "Log in with Google",
            Some("Opens the browser"),
            None,
        ),
        method("login", "Log in from the terminal", None, Some(terminal)),
        method("agent", "Agent", None, None),
        method("key", "Key", None, None),
    ];
    assert_eq!(chat.sign_in_methods(), offered);
    for id in ["login", "custom", "unknown"] {
        assert!(!chat.authenticate(id), "{id}");
    }

    assert!(chat.authenticate("google"));
    chat.until("why it failed", |chat| chat.sign_in_failure().is_some());
    assert_eq!(chat.sign_in_failure(), Some("The browser was closed"));
    assert!(chat.authenticate("google"));
    chat.until("the reply", |chat| {
        chat.told().ends_with(&["· Hello.".into(), "end".into()])
    });
    assert_eq!(chat.told(), ["hi", "· Hello.", "end"]);
    assert_eq!(chat.signed_in(), Some(true));
    assert!(!chat.thread().needs_sign_in());
    let sent = [
        "initialize",
        "session/new",
        "authenticate",
        "authenticate",
        "session/new",
        "session/prompt",
    ];
    assert_eq!(chat.methods(), sent);
    assert_eq!(chat.read()[3]["params"]["methodId"], "google");
    assert_eq!(prompts(&chat), ["hi"]);
}

/// Cursor's own methods are Cursor's: another agent's are refused, and show nothing.
#[test]
fn cursor_methods_are_cursors_alone() {
    let steps = with_session([
        Step::Read,
        Step::Say(
            r#"{"jsonrpc":"2.0","method":"cursor/update_todos","params":{"todos":[{"id":"1","content":"A","status":"pending"}],"merge":false}}"#
                .into(),
        ),
        ask(
            "q-1",
            "cursor/ask_question",
            r#"{"title":"Which?","questions":[{"id":"q","prompt":"Which one?","options":[{"id":"a","label":"A"}]}]}"#,
        ),
        Step::Read,
        answer(3, END),
    ]);
    let mut chat = Chat::new(gemini(), "not-cursor", &steps);
    chat.turn("hi");
    let refused = &chat.read()[3];
    assert_eq!(refused["id"], "q-1");
    assert_eq!(refused["error"]["code"], -32601);
    assert!(chat.thread().pending_permissions().is_empty());
    let mut shown = chat.thread().entries().iter();
    let list = shown.any(|entry| matches!(entry.kind, EntryKind::Tool(_)));
    assert!(!list, "no to-do list of another agent");
}

/// The modes are the agent's, by its names, listed as the session's modes or as a setting of
/// that category. The one the person picks is sent at once, and the agent's own switch moves the
/// tick.
#[test]
fn an_agents_modes_in_its_own_words() {
    let modes = r#""modes":{"currentModeId":"default","availableModes":[{"id":"default","name":"Default","description":"Asks before edits"},{"id":"yolo","name":"YOLO","description":"Never asks"}]}"#;
    let setting = r#""configOptions":[{"id":"approvals","name":"Approvals","category":"mode","type":"select","currentValue":"default","options":[{"value":"default","name":"Default","description":"Asks before edits"},{"value":"yolo","name":"YOLO","description":"Never asks"}]}]"#;
    let set_mode = json!({ "sessionId": "s-1", "modeId": "yolo" });
    let set_option = json!({ "sessionId": "s-1", "configId": "approvals", "value": "yolo" });
    for (lists, method, params) in [
        (modes, "session/set_mode", set_mode),
        (setting, "session/set_config_option", set_option),
    ] {
        let mut steps = handshake("", "[]");
        steps.extend([
            Step::Read,
            session(2, lists),
            // The prompt, then the mode the person picks.
            Step::Read,
            Step::Read,
            update(r#"{"sessionUpdate":"current_mode_update","currentModeId":"default"}"#),
            answer(3, END),
        ]);
        let mut chat = Chat::new(gemini(), "modes", &steps);
        chat.say("hi");
        chat.until("the agent's modes", |chat| chat.agent_modes().is_some());
        let (listed, current) = chat.agent_modes().expect("the modes");
        let listed: Vec<_> = listed
            .iter()
            .map(|mode| [&*mode.value, &*mode.name, &*mode.description])
            .collect();
        let asks = ["default", "Default", "Asks before edits"];
        assert_eq!(listed, [asks, ["yolo", "YOLO", "Never asks"]], "{method}");
        assert_eq!(current, "default", "{method}");
        let ticked = |chat: &Chat| chat.agent_modes().map(|(_, now)| now.to_string());
        chat.set_agent_mode(Some("yolo"));
        assert_eq!(ticked(&chat).as_deref(), Some("yolo"), "{method}");
        chat.until("the turn's end", |chat| !chat.thread().is_running());
        let sent = &chat.read()[3];
        assert_eq!(
            (&sent["method"], &sent["params"]),
            (&json!(method), &params)
        );
        assert_eq!(chat.agent_mode(), Some("default"), "{method}");
        assert_eq!(ticked(&chat).as_deref(), Some("default"), "{method}");
    }
}

/// What an agent lists of its settings: the model it is on, where it lists its models, the
/// efforts with the one it runs at, and whether it runs fast, where it has Fast mode.
fn listed(model: &str, efforts: &[&str], effort: &str, fast: Option<bool>) -> String {
    let select = |id: &str, category: &str, current: &str, values: &[&str]| {
        let option = |value: &&str| json!({ "value": value, "name": value });
        let options: Vec<Value> = values.iter().map(option).collect();
        json!({ "id": id, "name": id, "category": category, "type": "select", "currentValue": current, "options": options })
    };
    let mut lists = Vec::new();
    if !model.is_empty() {
        lists.push(select("model", "model", model, &["big", "small"]));
    }
    if !efforts.is_empty() {
        lists.push(select("effort", "thought_level", effort, efforts));
    }
    lists.extend(fast.map(|on| {
        json!({ "id": "fast", "name": "Fast", "category": "speed", "type": "boolean", "currentValue": on })
    }));
    format!(r#""configOptions":{}"#, json!(lists))
}

/// What the agent was asked for, in order: its settings, as "effort=high", and the prompts.
fn asked_for(chat: &Chat) -> Vec<String> {
    let word = |value: &Value| value.as_str().map_or(value.to_string(), str::to_owned);
    let one = |line: &Value| {
        let params = &line["params"];
        Some(match line["method"].as_str()? {
            "session/set_mode" => format!("mode={}", word(&params["modeId"])),
            "session/set_config_option" => {
                format!("{}={}", word(&params["configId"]), word(&params["value"]))
            }
            "session/prompt" => word(&params["prompt"][0]["text"]),
            _ => return None,
        })
    };
    chat.read().iter().filter_map(one).collect()
}

/// The effort the agent runs at, as the menu shows it.
fn effort_of(chat: &Chat) -> Option<&str> {
    chat.agent_efforts().map(|(_, current)| current)
}

/// Effort and Fast mode are settings the agent lists (`thought_level`, a `speed` that is on or
/// off), and the menu shows what the agent says. One nobody picked stays as the agent has it,
/// one it has on by itself can be turned off, and what it switched by itself can be picked
/// again. One it refuses to switch stays, and Default is the effort that it started with.
#[test]
fn a_pick_reaches_an_agent_that_switched_by_itself() {
    let lists = |effort: &str, fast| listed("big", &["low", "medium", "high"], effort, Some(fast));
    let now = |effort: &str, fast| {
        let lists = lists(effort, fast);
        update(&format!(
            r#"{{"sessionUpdate":"config_option_update",{lists}}}"#
        ))
    };
    for agent in [Agent::Cursor, gemini()] {
        let mut steps = handshake("", "[]");
        steps.extend([Step::Read, session(2, &lists("medium", true))]);
        steps.extend([Step::Read, answer(3, END)]);
        // Fast mode off and on by the person, then off by the agent.
        steps.extend([Step::Read, answer(4, "{}"), Step::Read, answer(5, "{}")]);
        steps.extend([Step::Read, now("medium", false), answer(6, END)]);
        // On again, and high effort by the person; low by the agent.
        steps.extend([Step::Read, answer(7, "{}"), Step::Read, answer(8, "{}")]);
        steps.extend([Step::Read, now("low", true), answer(9, END)]);
        // High again, then two that the agent refuses, at low by itself again, then Default.
        steps.extend([Step::Read, answer(10, "{}")]);
        steps.extend([Step::Read, now("low", true), refuse(11, "no effort")]);
        steps.extend([Step::Read, refuse(12, "not fast")]);
        steps.extend([Step::Read, answer(13, "{}"), Step::Read, answer(14, END)]);
        let mut chat = Chat::new(agent, "own-switch", &steps);
        chat.turn("1");
        assert_eq!(chat.agent_fast(), Some(true), "as the agent has it");
        chat.set_fast(false);
        assert_eq!(chat.agent_fast(), Some(false));
        chat.set_fast(true);
        chat.turn("2");
        assert_eq!(chat.agent_fast(), Some(false), "off by itself");
        chat.set_fast(true);
        chat.set_effort(Some("high"));
        assert_eq!(chat.agent_fast(), Some(true));
        chat.turn("3");
        assert_eq!(effort_of(&chat), Some("low"), "low by itself");
        chat.set_effort(Some("high"));
        chat.set_effort(Some("medium"));
        chat.set_fast(false);
        assert_eq!(effort_of(&chat), Some("medium"));
        assert_eq!(chat.agent_fast(), Some(false));
        chat.until("both refusals", |chat| {
            chat.told()
                .ends_with(&["! no effort".into(), "! not fast".into()])
        });
        assert_eq!(effort_of(&chat), Some("low"));
        assert_eq!(chat.agent_fast(), Some(true));
        chat.set_effort(None);
        assert_eq!(effort_of(&chat), Some("medium"), "Default is its own");
        chat.turn("4");
        #[rustfmt::skip]
        assert_eq!(asked_for(&chat), [
            "1", "fast=false", "fast=true",
            "2", "fast=true", "effort=high",
            "3", "effort=high", "effort=medium", "fast=false", "effort=medium",
            "4",
        ], "{agent:?}");
    }
}

/// A chat that starts on another model than the agent does asks for the model first, and for the
/// effort that this one has: another's is not asked for, and one picked then reaches the agent.
/// A model that the agent refuses leaves it on its own, with the picked effort.
#[test]
fn a_new_chat_asks_for_its_model_first() {
    let big = listed("big", &["low", "medium", "high"], "medium", Some(false));
    let small = listed("small", &["low", "medium"], "low", None);
    let small = answer(3, &format!("{{{small}}}"));
    let (model, medium, high) = ("model=small", "effort=medium", "effort=high");
    for (said, picked, asked, runs_at) in [
        (&small, "medium", &[model, medium][..], "medium"),
        (&small, "high", &[model], "low"),
        (
            &refuse(3, "not on your plan"),
            "high",
            &[model, high],
            "high",
        ),
    ] {
        let mut steps = handshake("", CURSOR_LOGIN);
        steps.extend([Step::Read, session(2, &big), Step::Read, said.clone()]);
        // The effort where it is asked for, the prompt, the other effort.
        let more = asked[1..].iter().map(|_| "{}").chain([END, "{}"]);
        for (id, result) in (4..).zip(more) {
            steps.extend([Step::Read, answer(id, result)]);
        }
        let mut chat = Chat::new(Agent::Cursor, "model-first", &steps);
        chat.set_model("small");
        chat.set_effort(Some(picked));
        chat.turn("1");
        assert_eq!(effort_of(&chat), Some(runs_at), "{picked}");
        let (other, asks) = match runs_at {
            "low" => ("medium", medium),
            _ => ("low", "effort=low"),
        };
        chat.set_effort(Some(other));
        chat.lines(steps.len() / 2);
        assert_eq!(asked_for(&chat), [asked, &["1", asks]].concat(), "{picked}");
    }
}

/// What the person picked, also before the chat started, is asked for again after another model,
/// which has fewer efforts and no Fast mode, or none of both: the agent starts each model with
/// its own. What the model does not have leaves the menu.
#[test]
fn a_model_come_back_to_is_asked_for_the_picks_again() {
    let big = listed("big", &["low", "medium", "high"], "medium", Some(false));
    let fewer = listed("small", &["low", "medium"], "low", None);
    for (small, runs_at) in [(fewer, Some("low")), (r#""configOptions":[]"#.into(), None)] {
        let set = |id: u64| [Step::Read, answer(id, "{}")];
        let lists = |id: u64, list: &str| [Step::Read, answer(id, &format!("{{{list}}}"))];
        let ends = |id: u64| [Step::Read, answer(id, END)];
        let mut steps = handshake("", CURSOR_LOGIN);
        steps.extend([Step::Read, session(2, &big)]);
        steps.extend([set(3), set(4), ends(5)].concat());
        steps.extend([lists(6, &small), ends(7), lists(8, &big)].concat());
        steps.extend([set(9), set(10), ends(11)].concat());
        let mut chat = Chat::new(Agent::Cursor, "two-models", &steps);
        chat.set_effort(Some("high"));
        chat.set_fast(true);
        chat.turn("1");
        let (efforts, current) = chat.agent_efforts().expect("its efforts");
        let names: Vec<_> = efforts.iter().map(|effort| effort.name.as_str()).collect();
        assert_eq!((names, current), (vec!["low", "medium", "high"], "high"));
        chat.set_model("small");
        chat.until("another model", |chat| effort_of(chat) == runs_at);
        assert_eq!(chat.agent_fast(), None, "{small}");
        chat.turn("2");
        chat.set_model("big");
        chat.until("the first model", |chat| effort_of(chat) == Some("high"));
        assert_eq!(chat.agent_fast(), Some(true), "{small}");
        chat.turn("3");
        #[rustfmt::skip]
        assert_eq!(asked_for(&chat), [
            "effort=high", "fast=true", "1", "model=small",
            "2", "model=big", "effort=high", "fast=true",
            "3",
        ], "{small}");
    }
}

/// An ACP agent's chat in a worktree: the agent is started there, and its session, a new one
/// or one it loads, is of that folder.
#[test]
fn a_session_in_a_worktree() {
    let project = Folder::new("worktree");
    let path = project.join(".glint").join("worktrees").join("fix-it");
    std::fs::create_dir_all(&path).expect("the worktree");
    let written = path.join("written.txt");
    let steps = with_session([
        Step::Read,
        Step::Write {
            path: "written.txt".into(),
            text: "by the agent".into(),
        },
        answer(3, END),
    ]);
    for (mut chat, method) in [
        (Chat::new(Agent::Cursor, "new-in-it", &steps), "session/new"),
        (
            Chat::resumed(Agent::Cursor, "loaded-in-it", &steps, "s-old"),
            "session/load",
        ),
    ] {
        let worktree = ChatWorktree {
            path: path.clone(),
            branch: "glint/fix-it".into(),
        };
        chat.set_folder(&path, Some(worktree));
        chat.turn("Fix it");
        let opened = &chat.read()[1];
        assert_eq!(opened["method"], method);
        assert_eq!(opened["params"]["cwd"], json!(path), "{method}");
        std::fs::remove_file(&written).expect("written in the worktree");
    }
}

/// A chat's servers: a local one with its command found, one over HTTP whose sign-in is `token`,
/// and one over SSE.
fn servers(token: &str) -> Vec<McpServer> {
    let mut echo = McpServer::local("echo", "/opt/mcp-echo", &["--loud"]);
    echo.env.insert("ECHO_TOKEN".into(), "t".into());
    let mut linear = McpServer::remote("linear", Transport::Http, "https://mcp.linear.app/mcp");
    linear.headers.insert("Authorization".into(), token.into());
    let old = McpServer::remote("old", Transport::Sse, "https://old.example/sse");
    vec![echo, linear, old]
}

fn given(servers: Vec<McpServer>) -> Given {
    Given {
        servers,
        not_given: Vec::new(),
    }
}

/// What `session/new` and the others carry for `echo` and `linear` of [`servers`]: `env` and
/// `headers` go as pairs.
fn as_sent(token: &str) -> [Value; 2] {
    let echo = json!({ "name": "echo", "command": "/opt/mcp-echo", "args": ["--loud"], "env": [{ "name": "ECHO_TOKEN", "value": "t" }] });
    let linear = json!({ "type": "http", "name": "linear", "url": "https://mcp.linear.app/mcp", "headers": [{ "name": "Authorization", "value": token }] });
    [echo, linear]
}

/// The names of the servers the chat says its agent runs.
fn runs(chat: &Chat) -> Vec<String> {
    let statuses = chat.mcp_statuses();
    statuses.into_iter().map(|status| status.name).collect()
}

/// However the session opens, it carries the local servers, and the remote ones only where
/// `mcpCapabilities` allows their transport; the others say why.
#[test]
fn mcp_servers_follow_the_capabilities() {
    let http = r#""mcpCapabilities":{"http":true,"sse":false},"#;
    let resumes = r#""sessionCapabilities":{"resume":{}},"#;
    let no_sse = ("old", "Gemini CLI does not take SSE servers");
    let no_remote = "Gemini CLI does not take remote servers";
    let neither = [("linear", no_remote), ("old", no_remote)];
    for (more, method, taken, refused) in [
        (http, "session/new", 2, &[no_sse][..]),
        (resumes, "session/resume", 1, &neither),
        ("", "session/load", 1, &neither),
    ] {
        let mut steps = handshake(more, "[]");
        steps.extend([Step::Read, session(2, ""), Step::Read, answer(3, END)]);
        let mut chat = match method {
            "session/new" => Chat::new(gemini(), "servers", &steps),
            _ => Chat::resumed(gemini(), "servers", &steps, "s-0"),
        };
        chat.set_mcp(given(servers("Bearer x")));
        chat.turn("hi");
        let opened = &chat.read()[1];
        assert_eq!(opened["method"], method);
        let sent = &as_sent("Bearer x")[..taken];
        assert_eq!(opened["params"]["mcpServers"], json!(sent), "{method}");
        assert_eq!(runs(&chat), ["echo", "linear"][..taken], "{method}");
        let not_given = chat.mcp_not_given();
        let why = not_given.iter().map(|one| (&*one.server, &*one.reason));
        assert_eq!(why.collect::<Vec<_>>(), refused, "{method}");
    }
}

/// A changed list of servers, or a sign-in Glint renewed, resumes the session with the new list
/// before the next message. An agent that cannot, or refuses, keeps what it was given: the chat
/// goes on, says when the change applies, and knows whose old sign-in the agent still has, also
/// after it refused another one.
#[test]
fn a_switch_of_servers_reaches_the_session_or_says_when() {
    let http = r#""mcpCapabilities":{"http":true,"sse":false},"#;
    let resumes = format!(r#"{http}"sessionCapabilities":{{"resume":{{}}}},"#);
    for (what, more, resumed) in [
        ("resumes", &*resumes, Some(true)),
        ("refuses", &resumes, Some(false)),
        ("cannot", http, None),
    ] {
        let mut steps = handshake(more, "[]");
        steps.extend([Step::Read, session(2, ""), Step::Read, answer(3, END)]);
        let mut next = 4;
        for _ in ["two", "three"] {
            if let Some(takes) = resumed {
                let refusal = refuse(next, "resume is not possible now");
                let said = if takes { answer(next, "{}") } else { refusal };
                steps.extend([Step::Read, said]);
                next += 1;
            }
            steps.extend([Step::Read, answer(next, END)]);
            next += 1;
        }
        let mut chat = Chat::new(gemini(), "switch", &steps);
        chat.set_mcp(given(servers("Bearer x")));
        chat.turn("one");
        assert_eq!(chat.mcp_pending_note(), None, "{what}");
        for (message, token) in [("two", "Bearer fresh"), ("three", "Bearer newest")] {
            let mut now = servers(token);
            now.remove(0);
            chat.set_mcp(given(now));
            let old = [("linear".to_owned(), Some("Bearer x".to_owned()))];
            chat.turn(message);
            let header = chat.mcp_header_given("linear");
            if resumed == Some(true) {
                assert_eq!(
                    (&*runs(&chat), header),
                    (&["linear".into()][..], Some(token))
                );
                assert_eq!(chat.mcp_pending_note(), None);
                assert_eq!(chat.mcp_replaced_headers(), []);
                continue;
            }
            assert_eq!(runs(&chat), ["echo", "linear"], "{what}");
            assert_eq!(header, Some("Bearer x"), "{what}");
            let note = "Applies to Gemini CLI's next chat";
            assert_eq!(chat.mcp_pending_note().as_deref(), Some(note), "{what}");
            assert_eq!(chat.mcp_replaced_headers(), old, "{what}");
        }

        let told = ["one", "end", "two", "end", "three", "end"];
        assert_eq!(chat.told(), told, "{what}");
        let again = ["session/resume", "session/prompt"];
        let again = &again[usize::from(resumed.is_none())..];
        let sent = [
            &["initialize", "session/new", "session/prompt"],
            again,
            again,
        ]
        .concat();
        assert_eq!(chat.methods(), sent, "{what}");
        let read = chat.read();
        for line in &read[2..] {
            assert_eq!(line["params"]["sessionId"], "s-1", "{what}: {line}");
        }
        let lists = read[2..].iter().map(|line| &line["params"]["mcpServers"]);
        let lists: Vec<_> = lists.filter(|list| !list.is_null()).collect();
        let carried = ["Bearer fresh", "Bearer newest"].map(|token| json!([as_sent(token)[1]]));
        let carried = &carried.each_ref()[..2 * usize::from(resumed.is_some())];
        assert_eq!(lists, carried, "{what}");
    }
}

/// A session opened again for its changed servers is asked for what the chat had, when the agent
/// opens it as a new one: a plan is not carried out because a server was switched off. An effort
/// that the agent kept is not taken for its own: Default goes back to that. Stop meanwhile
/// holds, whether the agent takes the new list or refuses it.
#[test]
fn a_session_opened_again_is_asked_for_what_the_chat_had() {
    let modes = r#""modes":{"currentModeId":"agent","availableModes":[{"id":"agent","name":"Agent"},{"id":"plan","name":"Plan"}]}"#;
    let opened = |model: &str, effort: &str| {
        let lists = listed(model, &["low", "medium", "high"], effort, Some(false));
        format!(r#"{{"sessionId":"s-1",{modes},{lists}}}"#)
    };
    let (plan, small, high, fast) = ("mode=plan", "model=small", "effort=high", "fast=true");
    // An agent that lists its models and opens the session again with the effort it had, and one
    // that lists none and opens it with its own.
    #[rustfmt::skip]
    let cases = [
        ("big", &[plan, small, high, fast][..], "high", &[plan, small, fast][..]),
        ("", &[plan, high, fast], "medium", &[plan, high, fast]),
    ];
    for (model, first, runs_at, again) in cases {
        let takes = |asked: &[&str]| vec!["{}".to_owned(); asked.len()];
        let mut answers = vec![opened(model, "medium")];
        answers.extend(takes(first));
        answers.extend([END.to_owned(), opened(model, runs_at)]);
        answers.extend(takes(again));
        answers.push(END.to_owned());
        let mut steps = handshake(r#""sessionCapabilities":{"resume":{}},"#, CURSOR_LOGIN);
        for (id, result) in (2..).zip(&answers) {
            steps.push(Step::Read);
            // The second opening waits until the person has pressed Stop.
            if id == first.len() as u64 + 4 {
                steps.push(Step::Wait("opened".into()));
            }
            steps.push(answer(id, result));
        }
        let next = answers.len() as u64 + 2;
        steps.extend([Step::Read, Step::Wait("refused".into())]);
        steps.extend([refuse(next, "not now"), Step::Read, answer(next + 1, END)]);
        steps.extend([Step::Read, answer(next + 2, "{}")]);
        let mut chat = Chat::new(Agent::Cursor, "opened-again", &steps);
        chat.set_mode(PermissionMode::Plan);
        chat.set_model("small");
        chat.set_effort(Some("high"));
        chat.set_fast(true);
        chat.turn("1");
        let echo = |loud: &str| vec![McpServer::local("echo", "/opt/mcp-echo", &[loud])];
        for (gate, loud, read) in [
            ("opened", "--loud", first.len() + 4),
            ("refused", "--quiet", answers.len() + 2),
        ] {
            chat.set_mcp(given(echo(loud)));
            chat.say("stopped");
            chat.lines(read);
            chat.interrupt();
            fake::open_gate(&chat.dir, gate).expect("the gate");
            chat.until("the stop", |chat| !chat.thread().is_running());
            chat.turn(gate);
        }
        assert_eq!(chat.mode(), PermissionMode::Plan);
        chat.set_effort(None);
        chat.lines(answers.len() + 4);
        let asked = [
            first,
            &["1"],
            again,
            &["opened", "refused", "effort=medium"],
        ]
        .concat();
        assert_eq!(asked_for(&chat), asked, "{model}");
    }
}

// ----- going back and forking -----

/// What an agent that forks its sessions can do beside the rest.
const FORKS: &str = r#""sessionCapabilities":{"fork":{}},"#;

/// A point to fork from that the agent names, anchored as `anchor` says.
fn fork_cursor(id: &str, anchor: &str) -> Step {
    update(&format!(
        r#"{{"sessionUpdate":"cursor_update","cursorId":"{id}","capabilities":{{"fork":{{}}}},"anchor":{anchor}}}"#
    ))
}

/// The agent's message `id` says `text`.
fn reply(id: &str, text: &str) -> Step {
    update(&format!(
        r#"{{"sessionUpdate":"agent_message_chunk","messageId":"{id}","content":{{"type":"text","text":"{text}"}}}}"#
    ))
}

/// Two turns in the session, each answered with a reply. With `cursors`, the agent names a
/// point before each message (the first before it, the second after the reply before it) and
/// one after each reply.
fn two_turns(more: &str, cursors: bool) -> Vec<Step> {
    let before = r#"{"type":"user_message","position":"before"}"#;
    let after = |message: &str| {
        format!(r#"{{"type":"agent_message","messageId":"{message}","position":"after"}}"#)
    };
    let mut steps = handshake(more, CURSOR_LOGIN);
    steps.extend([
        Step::Read,
        session(2, ""),
        Step::Read,
        fork_cursor("c-0", before),
        reply("am-1", "One."),
        fork_cursor("c-1", &after("am-1")),
        answer(3, END),
        Step::Read,
        fork_cursor("c-2", &after("am-1")),
        reply("am-2", "Two."),
        fork_cursor("c-3", &after("am-2")),
        answer(4, END),
    ]);
    steps.retain(|step| {
        cursors || !matches!(step, Step::Say(line) if line.contains("cursor_update"))
    });
    steps
}

/// A chat with Cursor after those two turns, and the person's two messages in it.
fn after_two_turns(more: &str, cursors: bool) -> (Chat, [EntryId; 2]) {
    let mut chat = Chat::new(Agent::Cursor, "going-back", &two_turns(more, cursors));
    chat.turn("first");
    chat.turn("second");
    let entries = chat.thread().entries().iter();
    let messages = entries.filter(|entry| matches!(entry.kind, EntryKind::User { .. }));
    let messages: Vec<EntryId> = messages.map(|entry| entry.id).collect();
    let messages = messages.try_into().expect("two messages");
    (chat, messages)
}

/// An agent that forks and named a point before a message: going back there forks the session at
/// that point (`session/fork` with `cursorId`) and the chat goes on in the new session. A fork from
/// the first turn keeps it whole, from the same point.
#[test]
fn going_back_forks_at_the_cursor_before_the_message() {
    let (mut chat, [first, second]) = after_two_turns(FORKS, true);
    let whole = ["first", "· One.", "end", "second", "· Two.", "end"];
    assert_eq!(chat.told(), whole);
    assert_eq!(chat.why_not_back(first), None);
    assert_eq!(chat.why_not_back(second), None);
    let before_second = ForkPoint::From {
        session: "s-1".into(),
        at: Some("c-2".into()),
    };

    let found = chat.plan_fork(first).expect("a point").find();
    let found = found.expect("known");
    assert_eq!(found.keep_before, Some(second));
    assert_eq!(found.point, before_second);
    let fork = chat.forked(&found).expect("forked");
    let kept = fork.thread().entries().iter();
    let messages = kept.filter(|entry| matches!(entry.kind, EntryKind::User { .. }));
    assert_eq!(messages.count(), 1);
    assert!(fork.starts_anew());
    assert_eq!(fork.thread().origins(), ["s-1"]);
    assert_eq!(chat.told(), whole, "the chat it came from is as it was");

    let found = chat.plan_back(second).expect("a point").find();
    let found = found.expect("known");
    assert_eq!(found.point, before_second);
    let (text, _) = chat.go_back(&found).expect("gone back");
    assert_eq!(text, "second");
    assert_eq!(chat.told(), whole[..3]);
    assert_eq!(chat.session_id(), None);

    // The next message opens the new session there.
    let mut steps = handshake(FORKS, CURSOR_LOGIN);
    steps.extend([
        Step::Read,
        answer(2, r#"{"sessionId":"s-2"}"#),
        Step::Read,
        reply("am-3", "Two, again."),
        answer(3, END),
    ]);
    fake::write(&chat.dir, &steps).expect("the script");
    chat.turn("second, better");
    let told = ["second, better", "· Two, again.", "end"];
    assert_eq!(chat.told(), [&whole[..3], &told].concat());
    let sent = ["initialize", "session/fork", "session/prompt"];
    assert_eq!(chat.methods(), sent);
    let fork = json!({ "sessionId": "s-1", "cursorId": "c-2", "cwd": *chat.dir, "mcpServers": [] });
    assert_eq!(chat.read()[1]["params"], fork);
    assert_eq!(chat.read()[2]["params"]["sessionId"], "s-2");
    assert_eq!(chat.session_id(), Some("s-2"));
    assert!(!chat.starts_anew());
}

/// Without a point before a message, or from an agent that does not fork, the chat cannot go back
/// there and says why. Going back to the first message, a session from nothing, it always can.
#[test]
fn no_cursor_no_going_back() {
    for (more, cursors) in [(FORKS, false), ("", true)] {
        let (chat, [first, second]) = after_two_turns(more, cursors);
        let none = Some(WhyNot::NoPoint);
        assert_eq!(chat.why_not_back(second), none, "{more}");
        assert_eq!(chat.plan_back(second), Err(WhyNot::NoPoint), "{more}");
        assert_eq!(chat.why_not_fork(first), none, "{more}");
        assert_eq!(chat.why_not_back(first), None, "{more}");
        // A fork of the whole chat: where the agent chooses, if it forks.
        let whole = more.is_empty().then_some(WhyNot::NoPoint);
        assert_eq!(chat.why_not_fork(second), whole, "{more}");
    }
}
