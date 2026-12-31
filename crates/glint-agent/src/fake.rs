//! A scripted stand-in for the CLI, for tests and screenshots: a shell script
//! that speaks the same line protocol from a list of steps, so a chat can be
//! driven end to end without an account or a network.

use std::io;
use std::path::{Path, PathBuf};

/// The shell the stand-in scripts are written for: `/bin/sh`, or the one named by
/// `GLINT_FAKE_SHELL`. A test run on macOS, whose `sh` is bash, can ask for
/// `/bin/dash`, the `sh` of Debian and Ubuntu, where a script that leans on bash
/// fails.
#[cfg(unix)]
fn shell() -> String {
    std::env::var("GLINT_FAKE_SHELL")
        .ok()
        .filter(|shell| !shell.is_empty())
        .unwrap_or_else(|| "/bin/sh".to_string())
}

/// One step of the script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Wait for a line from the host (a message, an answer).
    Read,
    /// Read the host's lines until one has this text in it (a JSON-RPC request's
    /// `"method":"turn/start"`, say): the host may ask other things first, at moments no
    /// script can know (the MCP servers' state).
    ReadFor(String),
    /// Print a line (a JSON message). `{uuid:K}` in it stands for the uuid of the K-th
    /// line read that carried one (`"uuid":"…"`, as Claude Code's messages do), counted
    /// from 1: a line can name the message it answers. `{request_id}` stands for the
    /// `request_id` of the last line read that carried one: a control response answers
    /// the host's request by its own number, however many the host asked before. `{id}`
    /// stands for the JSON-RPC number (`"id":N`) of the last line read that carried one,
    /// as `{request_id}` does for Claude Code.
    Say(String),
    /// Print a line to its stderr: an npx that warns, an agent that says why it quits.
    Warn(String),
    /// From here on the script answers each `get_settings` the host asks with this `applied` (a
    /// JSON object, [`ultracode`] writes one), at once and without counting it as a line read: the
    /// host asks at moments no script can know. Before the first such step it refuses, as a Claude
    /// Code too old for the request does.
    Settings(String),
    /// From here on the script answers what Glint asks of a reopened Codex thread's goal by itself
    /// with this goal (a JSON object, [`codex::goal`] writes one), without counting it as a line
    /// read. Before the first such step there is no goal.
    Goal(String),
    /// Pause, in milliseconds. A test that asserts something while the script waits
    /// holds it at a gate ([`Step::Wait`]) instead: a busy machine lets any pause pass
    /// before the test looks.
    Sleep(u64),
    /// Wait until the test opens the gate of this name ([`open_gate`]): a turn, or a
    /// start, held open for as long as the test needs it.
    Wait(String),
    /// Run a shell command in the script's working directory (the chat's folder), its
    /// output thrown away: an agent running git where it works.
    Shell(String),
    /// Read the host's input to its end, each line kept as a [`Step::Read`] keeps it: a one-shot
    /// CLI that takes its whole prompt on stdin.
    ReadAll,
    /// Write `text` and a newline into the file `path`, relative to the script's working
    /// directory (the chat's folder): an agent changing a file where it works.
    Write {
        /// The file, relative to the working directory.
        path: String,
        /// Its new contents (one line).
        text: String,
    },
    /// Quit, as after a turn that was its last. Without it the script waits, once its steps
    /// are done, until the host closes its input.
    Quit,
    /// Quit with this exit code: an agent that failed, a link's helper that could not go on.
    Fail(i32),
}

/// The answer to the host's `initialize` request (its first line).
pub fn initialized() -> Step {
    Step::Say(
        r#"{"type":"control_response","response":{"subtype":"success","request_id":"glint_1","response":{"commands":[{"name":"compact","description":"Compact the conversation","argumentHint":""}],"models":[{"value":"default","displayName":"Default","description":"Opus"},{"value":"sonnet","displayName":"Sonnet","description":"Everyday work"},{"value":"haiku","displayName":"Haiku","description":"Quick answers"}]}}}"#
            .to_string(),
    )
}

/// The `system`/`init` line of a session.
pub fn session_started(session_id: &str) -> Step {
    Step::Say(format!(
        r#"{{"type":"system","subtype":"init","session_id":"{session_id}","model":"claude-opus","permissionMode":"default","claude_code_version":"2.1.183"}}"#
    ))
}

/// What a `get_settings` answer says of ultracode ([`Step::Settings`]): in effect, asked for,
/// available, with the model `model`.
pub fn ultracode(on: bool, requested: bool, available: bool, model: &str) -> Step {
    Step::Settings(format!(
        r#"{{"model":"{model}","effort":"high","ultracode":{on},"ultracodeRequested":{requested},"ultracodeAvailable":{available}}}"#
    ))
}

/// The answer that takes the host's last control request, with nothing more to say.
pub fn done() -> Step {
    Step::Say(
        r#"{"type":"control_response","response":{"subtype":"success","request_id":"{request_id}"}}"#
            .to_string(),
    )
}

/// The host's next side question is read, past what it asks before.
pub fn asked_beside() -> Step {
    Step::ReadFor(r#""subtype":"side_question""#.into())
}

/// The answer to the side question read last. `synthetic`: Claude Code wrote it itself.
pub fn answers_beside(text: &str, synthetic: bool) -> Step {
    Step::Say(format!(
        r#"{{"type":"control_response","response":{{"subtype":"success","request_id":"{{request_id}}","response":{{"response":{},"synthetic":{synthetic}}}}}}}"#,
        serde_json::Value::from(text)
    ))
}

/// The messages of a Workflow run, in the order Claude Code sends them.
pub mod workflow {
    use super::Step;
    use serde_json::{Value, json};

    /// The `Workflow` call `tool` with the script of the workflow `name`, the run it starts
    /// (the task `task-<tool>`), and the call's result, which comes at once.
    pub fn launched(tool: &str, name: &str) -> Vec<Step> {
        let script = format!(
            "export const meta = {{\n  name: '{name}',\n  description: 'Say hello twice',\n  \
             phases: [{{ title: 'Greet' }}, {{ title: 'Check' }}],\n}}\nphase('Greet')\nawait \
             agent('Say hello')"
        );
        [
            json!({"type": "assistant", "message": {"id": format!("m-{tool}"), "role": "assistant",
                "content": [{"type": "tool_use", "id": tool, "name": "Workflow", "input": {"script": script}}]}}),
            json!({"type": "system", "subtype": "task_started", "task_id": format!("task-{tool}"),
                "tool_use_id": tool, "description": "Say hello twice", "task_type": "local_workflow",
                "workflow_name": name}),
            json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result",
                "tool_use_id": tool, "content": format!("Workflow launched in background. Task ID: task-{tool}")}]},
                "tool_use_result": {"status": "async_launched", "taskId": format!("task-{tool}"),
                "taskType": "local_workflow", "workflowName": name}}),
        ]
        .map(|line| Step::Say(line.to_string()))
        .to_vec()
    }

    /// The run's phases and agents as they stand: `items` as `workflow_progress` has them.
    pub fn progress(tool: &str, items: Value) -> Step {
        Step::Say(
            json!({"type": "system", "subtype": "task_progress", "task_id": format!("task-{tool}"),
                "tool_use_id": tool, "description": "Greet", "workflow_progress": items})
            .to_string(),
        )
    }

    /// A phase, for [`progress`].
    pub fn phase(index: u64, title: &str) -> Value {
        json!({"type": "workflow_phase", "index": index, "title": title})
    }

    /// An agent of the phase `phase` in `state` (`start`, `done`, `error`), for [`progress`].
    pub fn agent(label: &str, phase: u64, state: &str) -> Value {
        let mut agent = json!({"type": "workflow_agent", "label": label, "phaseIndex": phase,
            "model": "claude-haiku-5-5", "state": state, "startedAt": 1798191199699u64});
        match state {
            "done" => {
                agent["durationMs"] = 4200.into();
                agent["resultPreview"] = "Hello from the agent".into();
            }
            "error" => {
                agent["durationMs"] = 1100.into();
                agent["error"] = "API Error: 400".into();
            }
            _ => {}
        }
        agent
    }

    /// The run's end: `status` is `completed`, `failed` or `stopped`.
    pub fn ended(tool: &str, status: &str) -> Step {
        Step::Say(
            json!({"type": "system", "subtype": "task_notification", "task_id": format!("task-{tool}"),
                "tool_use_id": tool, "status": status,
                "summary": format!("Dynamic workflow \"Say hello twice\" {status}")})
            .to_string(),
        )
    }

    /// The turn Claude Code starts by itself once a run ended, up to before its result.
    pub fn own_turn(session_id: &str, reply: &str) -> Vec<Step> {
        vec![
            super::session_started(session_id),
            Step::Say(
                json!({"type": "assistant", "message": {"id": "m-own", "role": "assistant",
                    "content": [{"type": "text", "text": reply}]}})
                .to_string(),
            ),
        ]
    }

    /// That turn's result.
    pub fn own_turn_result() -> Step {
        Step::Say(
            r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5,"total_cost_usd":0.02,"origin":{"kind":"task-notification"}}"#
                .into(),
        )
    }
}

/// A scripted `codex app-server`: the steps of its JSON-RPC conversation. The
/// host numbers its requests from 1 in the order it makes them — `initialize`,
/// `model/list`, `account/read`, then the thread and the turns — so a script
/// can answer by number.
pub mod codex {
    use super::Step;

    /// A model of the scripted list.
    fn model(id: &str, name: &str, recommended: bool) -> String {
        format!(
            r#"{{"id":"{id}","model":"{id}","displayName":"{name}","description":"","isDefault":{recommended},"hidden":false,"supportedReasoningEfforts":[{{"reasoningEffort":"low","description":""}},{{"reasoningEffort":"medium","description":""}},{{"reasoningEffort":"high","description":""}}],"defaultReasoningEffort":"medium"}}"#
        )
    }

    /// The answer to the host's request number `id`.
    pub fn answer(id: u64, result: &str) -> Step {
        Step::Say(format!(r#"{{"id":{id},"result":{result}}}"#))
    }

    /// The host's next request of `method`, read past any it makes before it.
    pub fn request_of(method: &str) -> Step {
        Step::ReadFor(format!(r#""method":"{method}""#))
    }

    /// The answer to the last request read, by its own number.
    pub fn answer_last(result: &str) -> Step {
        Step::Say(format!(r#"{{"id":{{id}},"result":{result}}}"#))
    }

    /// A turn starts, whatever the host asked between the turns (the MCP servers' state,
    /// at moments of its own): its next `turn/start` is read and answered by its number.
    pub fn next_turn(id: &str) -> Vec<Step> {
        vec![
            request_of("turn/start"),
            answer_last(&format!(
                r#"{{"turn":{{"id":"{id}","status":"inProgress","items":[]}}}}"#
            )),
            notify(
                "turn/started",
                &format!(r#"{{"threadId":"t","turn":{{"id":"{id}"}}}}"#),
            ),
        ]
    }

    /// A notification.
    pub fn notify(method: &str, params: &str) -> Step {
        Step::Say(format!(r#"{{"method":"{method}","params":{params}}}"#))
    }

    /// The start of every conversation: the handshake (request 1), the model
    /// list (2) and the account (3). `signed_in`: whether an account is.
    pub fn handshake(signed_in: bool) -> Vec<Step> {
        let account = if signed_in {
            r#"{"account":{"type":"chatgpt","planType":"plus"},"requiresOpenaiAuth":true}"#
        } else {
            r#"{"account":null,"requiresOpenaiAuth":true}"#
        };
        vec![
            Step::Read,
            answer(1, r#"{"userAgent":"glint/0.155.0","platformOs":"macos"}"#),
            // `initialized`, then `model/list`.
            Step::Read,
            Step::Read,
            answer(
                2,
                &format!(
                    r#"{{"data":[{},{}]}}"#,
                    model("gpt-6-luna", "GPT-6-Luna", true),
                    model("gpt-5.6-terra", "GPT-5.6-Terra", false)
                ),
            ),
            // `account/read`.
            Step::Read,
            answer(3, account),
        ]
    }

    /// The thread opens (request 4): `thread/start` or `thread/resume`.
    pub fn thread(id: &str) -> Vec<Step> {
        vec![
            Step::Read,
            answer(
                4,
                &format!(
                    r#"{{"thread":{{"id":"{id}"}},"model":"gpt-6-luna","modelProvider":"openai"}}"#
                ),
            ),
        ]
    }

    /// A turn starts: the host's request number `request` (`turn/start`) is
    /// read and answered.
    pub fn turn(request: u64, id: &str) -> Vec<Step> {
        vec![
            Step::Read,
            answer(
                request,
                &format!(r#"{{"turn":{{"id":"{id}","status":"inProgress","items":[]}}}}"#),
            ),
            notify(
                "turn/started",
                &format!(r#"{{"threadId":"t","turn":{{"id":"{id}"}}}}"#),
            ),
        ]
    }

    /// The agent says `text` (a whole message, streamed in one piece).
    pub fn says(id: &str, text: &str) -> Vec<Step> {
        let text = serde_json::Value::String(text.to_string());
        vec![
            notify(
                "item/agentMessage/delta",
                &format!(r#"{{"itemId":"{id}","delta":{text}}}"#),
            ),
            notify(
                "item/completed",
                &format!(r#"{{"item":{{"type":"agentMessage","id":"{id}","text":{text}}}}}"#),
            ),
        ]
    }

    /// An item starts or completes (`event` is `started` or `completed`).
    pub fn item(event: &str, item: &str) -> Step {
        notify(&format!("item/{event}"), &format!(r#"{{"item":{item}}}"#))
    }

    /// A stand-in server that answers by method instead of by script: for the
    /// short conversations of the history (`thread/list`, `thread/read`, …),
    /// each a new process. `answers` pairs a method with the `result` it gets;
    /// the handshake is answered by itself, anything else with an error. A `*`
    /// in a method stands for any text, so a case can name a parameter however
    /// the request orders them (`thread/read"*"threadId":"t1`). What it read is
    /// kept as [`super::received`] has it. Returns the script.
    #[cfg(unix)]
    pub fn responder(
        dir: &std::path::Path,
        answers: &[(&str, &str)],
    ) -> std::io::Result<std::path::PathBuf> {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(dir)?;
        std::fs::remove_file(dir.join(super::RECEIVED)).ok();
        let mut cases = String::new();
        for (index, (method, result)) in answers.iter().enumerate() {
            // Out of the case's quotes, a `*` is the shell's.
            let method = method.replace('*', "'*'");
            let file = dir.join(format!("answer-{index}.json"));
            std::fs::write(&file, result.replace('\n', " "))?;
            cases.push_str(&format!(
                "    *'\"method\":\"{method}\"'*) printf '{{\"id\":%s,\"result\":' \"$id\"; cat '{}'; printf '}}\\n' ;;\n",
                file.display()
            ));
        }
        let shell = super::shell();
        let script = format!(
            "#!{shell}\nwhile IFS= read -r line; do\n  printf '%s\\n' \"$line\" >> '{received}'\n  id=$(printf '%s' \"$line\" | sed -n 's/^{{\"id\":\\([0-9][0-9]*\\),.*/\\1/p')\n  [ -z \"$id\" ] && continue\n  case \"$line\" in\n    *'\"method\":\"initialize\"'*) printf '{{\"id\":%s,\"result\":{{}}}}\\n' \"$id\" ;;\n{cases}    *) printf '{{\"id\":%s,\"error\":{{\"code\":-32601,\"message\":\"not scripted\"}}}}\\n' \"$id\" ;;\n  esac\ndone\n",
            received = dir.join(super::RECEIVED).display(),
        );
        let path = dir.join("fake-codex");
        std::fs::write(&path, script)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
        Ok(path)
    }

    /// Not available here: the stand-in is a shell script.
    #[cfg(not(unix))]
    pub fn responder(
        _dir: &std::path::Path,
        _answers: &[(&str, &str)],
    ) -> std::io::Result<std::path::PathBuf> {
        Err(std::io::Error::other("the stand-in CLI needs a Unix shell"))
    }

    /// A goal as the server describes one: `status` is `active`, `paused`, `blocked`,
    /// `usageLimited`, `budgetLimited` or `complete`.
    pub fn goal(text: &str, status: &str) -> String {
        serde_json::json!({
            "threadId": "t", "objective": text, "status": status, "tokenBudget": null,
            "tokensUsed": 12_400, "timeUsedSeconds": 192, "createdAt": 1_798_191_199u64,
            "updatedAt": 1_798_191_391u64,
        })
        .to_string()
    }

    /// The host's next `thread/settings/update` is taken.
    pub fn takes_settings() -> Vec<Step> {
        vec![request_of("thread/settings/update"), answer_last("{}")]
    }

    /// The host's next `thread/goal/set` is answered with the goal `text` in `status`, and told.
    pub fn takes_goal(text: &str, status: &str) -> Vec<Step> {
        vec![
            request_of("thread/goal/set"),
            answer_last(&format!(r#"{{"goal":{}}}"#, goal(text, status))),
            goal_told(text, status),
        ]
    }

    /// The server tells how the goal stands.
    pub fn goal_told(text: &str, status: &str) -> Step {
        notify(
            "thread/goal/updated",
            &format!(r#"{{"goal":{}}}"#, goal(text, status)),
        )
    }

    /// The server starts the turn `id` by itself, with no request of the host's.
    pub fn own_turn(id: &str) -> Step {
        notify("turn/started", &format!(r#"{{"turn":{{"id":"{id}"}}}}"#))
    }

    /// The host's next `review/start` is answered with the turn `id`, which reviews `target`
    /// up to before its result: Codex's own request goes as a message of the person's.
    pub fn review_begins(id: &str, target: &str) -> Vec<Step> {
        let target = serde_json::Value::String(target.to_string());
        vec![
            request_of("review/start"),
            answer_last(&format!(
                r#"{{"turn":{{"id":"{id}","status":"inProgress","items":[]}},"reviewThreadId":"t"}}"#
            )),
            notify("turn/started", &format!(r#"{{"turn":{{"id":"{id}"}}}}"#)),
            item(
                "started",
                &format!(r#"{{"type":"enteredReviewMode","id":"{id}-in","review":{target}}}"#),
            ),
            item(
                "completed",
                &format!(r#"{{"type":"enteredReviewMode","id":"{id}-in","review":{target}}}"#),
            ),
            item("completed", &review_request(id)),
        ]
    }

    /// What Codex writes to its reviewer, as the item it tells of it.
    pub fn review_request(id: &str) -> String {
        format!(
            r#"{{"type":"userMessage","id":"{id}-asks","content":[{{"type":"text","text":"Review the current code changes (staged, unstaged, and untracked files)."}}]}}"#
        )
    }

    /// The review of the turn `id` ends with `text`, which Codex says twice.
    pub fn review_ends(id: &str, text: &str) -> Vec<Step> {
        let said = serde_json::Value::String(text.to_string());
        let mut steps = vec![item(
            "completed",
            &format!(r#"{{"type":"exitedReviewMode","id":"{id}-out","review":{said}}}"#),
        )];
        steps.extend(says(&format!("{id}-again"), text));
        steps
    }

    /// The host's next `thread/compact/start` is answered, and the turn `id` compacts.
    pub fn compacts(id: &str) -> Vec<Step> {
        let compaction = format!(r#"{{"type":"contextCompaction","id":"{id}-item"}}"#);
        let mut steps = vec![
            request_of("thread/compact/start"),
            answer_last("{}"),
            own_turn(id),
            item("started", &compaction),
            item("completed", &compaction),
            notify(
                "thread/compacted",
                &format!(r#"{{"threadId":"t","turnId":"{id}"}}"#),
            ),
        ];
        steps.extend(turn_ended(id));
        steps
    }

    /// The host asks for the person's servers, and its `thread/fork` for a side question is
    /// answered with the thread `id`.
    pub fn forks(id: &str) -> Vec<Step> {
        vec![
            request_of("config/read"),
            answer_last(
                r#"{"config":{"model":null,"mcp_servers":{"tracker":{"command":"t"},"a.b":{"command":"b"}}},"origins":{}}"#,
            ),
            request_of("thread/fork"),
            answer_last(&format!(
                r#"{{"thread":{{"id":"{id}"}},"model":"gpt-6-luna","modelProvider":"openai"}}"#
            )),
        ]
    }

    /// The host's next turn starts in the thread `thread`, which each line names as the server
    /// does.
    pub fn turn_in(thread: &str, id: &str) -> Vec<Step> {
        vec![
            request_of("turn/start"),
            answer_last(&format!(
                r#"{{"turn":{{"id":"{id}","status":"inProgress","items":[]}}}}"#
            )),
            notify(
                "turn/started",
                &format!(r#"{{"threadId":"{thread}","turn":{{"id":"{id}"}}}}"#),
            ),
        ]
    }

    /// The agent says `text` in the thread `thread`, in two pieces and then whole.
    pub fn says_in(thread: &str, id: &str, text: &str) -> Vec<Step> {
        let half = text.chars().count() / 2;
        let piece = |text: String| {
            notify(
                "item/agentMessage/delta",
                &format!(
                    r#"{{"threadId":"{thread}","itemId":"{id}","delta":{}}}"#,
                    serde_json::Value::from(text)
                ),
            )
        };
        vec![
            piece(text.chars().take(half).collect()),
            piece(text.chars().skip(half).collect()),
            notify(
                "item/completed",
                &format!(
                    r#"{{"threadId":"{thread}","item":{{"type":"agentMessage","id":"{id}","text":{}}}}}"#,
                    serde_json::Value::from(text)
                ),
            ),
        ]
    }

    /// The turn `id` of the thread `thread` ends.
    pub fn turn_ended_in(thread: &str, id: &str) -> Vec<Step> {
        vec![
            notify(
                "thread/status/changed",
                &format!(r#"{{"threadId":"{thread}","status":{{"type":"idle"}}}}"#),
            ),
            notify(
                "turn/completed",
                &format!(
                    r#"{{"threadId":"{thread}","turn":{{"id":"{id}","status":"completed","error":null,"durationMs":1200}}}}"#
                ),
            ),
        ]
    }

    /// The turn ends.
    pub fn turn_ended(id: &str) -> Vec<Step> {
        vec![
            notify(
                "thread/status/changed",
                r#"{"threadId":"t","status":{"type":"idle"}}"#,
            ),
            notify(
                "turn/completed",
                &format!(
                    r#"{{"threadId":"t","turn":{{"id":"{id}","status":"completed","error":null,"durationMs":1200}}}}"#
                ),
            ),
        ]
    }
}

/// A scripted ACP agent (`cursor-agent acp`) that answers by method, for the
/// short conversations of the history (`session/list`, `session/load`), each
/// a new process.
pub mod acp {
    /// `initialize`'s answer: sessions listed and loaded, a sign-in method.
    pub const INITIALIZED: &str = r#"{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"promptCapabilities":{"image":true},"sessionCapabilities":{"list":{}}},"authMethods":[{"id":"cursor_login","name":"Cursor Login"}]}"#;

    /// A stand-in agent: `answers` pairs a method with the `session/update`s
    /// it sends first (a session's replay) and the `result` it answers with
    /// (or, written `{"error": …}`, the error); `initialize` is answered with
    /// `initialize`, anything else with an error. A `*` in a method stands for any text, so
    /// a case can name a parameter however the request orders them
    /// (`session/list"*"cursor":"c2`). What it read is kept as [`super::received`] has it.
    /// Returns the script.
    #[cfg(unix)]
    pub fn responder(
        dir: &std::path::Path,
        initialize: &str,
        answers: &[(&str, &[&str], &str)],
    ) -> std::io::Result<std::path::PathBuf> {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(dir)?;
        std::fs::remove_file(dir.join(super::RECEIVED)).ok();
        let init = dir.join("initialize.json");
        std::fs::write(&init, initialize.replace('\n', " "))?;
        let mut cases = String::new();
        for (index, (method, updates, result)) in answers.iter().enumerate() {
            let replay = dir.join(format!("updates-{index}.jsonl"));
            let lines: String = updates
                .iter()
                .map(|update| {
                    format!(
                        "{{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{{\"sessionId\":\"s\",\"update\":{}}}}}\n",
                        update.replace('\n', " ")
                    )
                })
                .collect();
            std::fs::write(&replay, lines)?;
            let file = dir.join(format!("answer-{index}.json"));
            let result = result.replace('\n', " ");
            // An error goes as it is written, a result inside `result`.
            let (opening, body) = match result.trim_start().strip_prefix('{') {
                Some(rest) if result.trim_start().starts_with(r#"{"error""#) => {
                    ("", rest.to_string())
                }
                // Inside the single quotes of a `printf` format: a backslash before
                // the quote would be printed by `dash` (Linux's `/bin/sh`) and
                // dropped by `bash` (macOS's).
                _ => ("\"result\":", format!("{result}}}")),
            };
            std::fs::write(&file, body)?;
            // Out of the case's quotes, a `*` is the shell's.
            let method = method.replace('*', "'*'");
            cases.push_str(&format!(
                "    *'\"method\":\"{method}\"'*) cat '{}'; printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,{opening}' \"$id\"; cat '{}'; printf '\\n' ;;\n",
                replay.display(),
                file.display()
            ));
        }
        let shell = super::shell();
        let script = format!(
            "#!{shell}\nwhile IFS= read -r line; do\n  printf '%s\\n' \"$line\" >> '{received}'\n  id=$(printf '%s' \"$line\" | sed -n 's/.*\"id\":\\([0-9][0-9]*\\).*/\\1/p')\n  [ -z \"$id\" ] && continue\n  case \"$line\" in\n    *'\"method\":\"initialize\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":' \"$id\"; cat '{init}'; printf '}}\\n' ;;\n{cases}    *) printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"error\":{{\"code\":-32601,\"message\":\"not scripted\"}}}}\\n' \"$id\" ;;\n  esac\ndone\n",
            received = dir.join(super::RECEIVED).display(),
            init = init.display(),
        );
        let path = dir.join("fake-cursor");
        std::fs::write(&path, script)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
        Ok(path)
    }

    /// Not available here: the stand-in is a shell script.
    #[cfg(not(unix))]
    pub fn responder(
        _dir: &std::path::Path,
        _initialize: &str,
        _answers: &[(&str, &[&str], &str)],
    ) -> std::io::Result<std::path::PathBuf> {
        Err(std::io::Error::other("the stand-in CLI needs a Unix shell"))
    }
}

/// The file, next to the script, that collects the lines the script read.
const RECEIVED: &str = "fake-claude.received";

/// The file, next to the script, that keeps the arguments it was started with.
const ARGS: &str = "fake-claude.args";

/// The file, next to the script, whose existence opens the gate `name`.
fn gate(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("fake-claude.gate-{name}"))
}

/// Opens the gate `name` of the script in `dir`, for good: its [`Step::Wait`]s on that
/// gate go on, now and later.
pub fn open_gate(dir: &Path, name: &str) -> io::Result<()> {
    std::fs::write(gate(dir, name), "")
}

/// The arguments the script in `dir` was last started with, `auth status` aside, one per line (an
/// argument with a newline in it spans several).
pub fn args(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(ARGS)).unwrap_or_default()
}

/// The lines the script in `dir` read and set aside without counting them as a
/// `Step::Read` (Codex's `account/rateLimits/read`, Claude Code's `get_settings`), oldest
/// first.
pub fn set_aside(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join(format!("{RECEIVED}.aside")))
        .map(|text| text.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

/// The lines the script in `dir` has read from the host so far (its
/// `Step::Read`s), oldest first.
pub fn received(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join(RECEIVED))
        .map(|text| text.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

/// Sets aside what a script does not count as a line of the conversation it was written for
/// ([`set_aside`] lists it): Codex's plan windows, asked once at the start under a number of their
/// own, unanswered; and Claude Code's `get_settings`, answered as the last [`Step::Settings`] says,
/// or refused; and the goal of a reopened Codex thread, answered as the last [`Step::Goal`] says.
#[cfg(unix)]
const ASIDE: &str = concat!(
    "_st=\n_gl=\naside() {\ncase \"$_line\" in\n",
    "*'\"method\":\"account/rateLimits/read\"'*) printf '%s\\n' \"$_line\" >> \"$RECEIVED.aside\"; return 0 ;;\n",
    "*'\"id\":\"glint-goal\"'*) printf '%s\\n' \"$_line\" >> \"$RECEIVED.aside\"\n",
    "if [ -n \"$_gl\" ]; then emit \"$_gl\"; else printf '{\"id\":\"glint-goal\",\"result\":{\"goal\":null}}\\n'; fi\n",
    "return 0 ;;\n",
    "*'\"subtype\":\"get_settings\"'*) printf '%s\\n' \"$_line\" >> \"$RECEIVED.aside\"\n",
    "text_of request_id; _sq=$_f\n",
    "if [ -n \"$_st\" ]; then emit \"$_st\" | sed -e \"s/{request_id}/$_sq/g\"\n",
    "else printf '{\"type\":\"control_response\",\"response\":{\"subtype\":\"error\",\"request_id\":\"%s\",\"error\":\"Unsupported control request subtype: get_settings\",\"error_code\":\"unsupported_request\"}}\\n' \"$_sq\"\nfi\n",
    "return 0 ;;\nesac\nreturn 1\n}\n",
);

/// Two functions that leave in `_f` what the line `_line` carries last under a name, or nothing:
/// `text_of` a text, `number_of` a number.
///
/// The shell cuts it out itself: a program started for each name of each line was most of what a
/// stand-in did, and a random test starts thousands of them. A long line goes to sed all the
/// same: the shell takes time that grows with the square of the length.
#[cfg(unix)]
const FIELDS: &str = r#"text_of() {
_f=
case "$_line" in *"\"$1\":\""*) ;; *) return 0 ;; esac
if [ ${#_line} -gt 4096 ]; then
_f=$(printf '%s' "$_line" | sed -n "s/.*\"$1\":\"\([^\"]*\)\".*/\1/p")
else
_f=${_line##*"\"$1\":\""}
_f=${_f%%\"*}
fi
}
number_of() {
_f=
case "$_line" in *"\"$1\":"[0-9]*) ;; *) return 0 ;; esac
if [ ${#_line} -gt 4096 ]; then
_f=$(printf '%s' "$_line" | sed -n "s/.*\"$1\":\([0-9][0-9]*\).*/\1/p")
else
_f=${_line##*"\"$1\":"[0-9]}
_f=${_line%"$_f"}
_f=${_line#"${_f%?}"}
_f=${_f%%[!0-9]*}
fi
}
"#;

/// The script's lines for one line read from the host: kept in the received file, and what
/// the lines said after it can stand for taken from it.
#[cfg(unix)]
const READ_LINE: &str = concat!(
    "while :; do IFS= read -r _line || exit 0\naside || break\ndone\n",
    "printf '%s\\n' \"$_line\" >> \"$RECEIVED\"\n",
    // The uuid a message carries, kept as `_u1`, `_u2`… for `{uuid:K}`.
    "text_of uuid\n",
    "if [ -n \"$_f\" ]; then _n=$((_n+1)); eval \"_u$_n=\\$_f\"; fi\n",
    // The number of a control request, for `{request_id}`.
    "text_of request_id\n",
    "if [ -n \"$_f\" ]; then _rq=$_f; fi\n",
    // The number of a JSON-RPC request, for `{id}`.
    "number_of id\n",
    "if [ -n \"$_f\" ]; then _jid=$_f; fi\n",
);

/// Numbers the scripts [`write`] writes, so that each has lines of its own.
#[cfg(unix)]
static WRITTEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Writes the script (and its lines) into `dir` and returns its path. After its
/// last step the script waits for its input to close.
///
/// A test may write the next script while the last one still runs (a chat that goes
/// back starts its agent anew). The old one goes on with its own steps and lines: the
/// new script replaces it by a rename, so the shell keeps reading the file it opened,
/// and each script prints from a lines file of its own.
#[cfg(unix)]
pub fn write(dir: &Path, steps: &[Step]) -> io::Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir)?;
    let number = WRITTEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let lines_path = dir.join(format!("fake-claude.lines-{number}"));
    let mut lines = String::new();
    let received_path = dir.join(RECEIVED);
    std::fs::remove_file(&received_path).ok();
    std::fs::remove_file(dir.join(format!("{RECEIVED}.aside"))).ok();
    let shell = shell();
    let mut script = format!(
        // `claude auth status`, which a chat asks on a thread of its own as it opens, is
        // not a turn: its arguments would overwrite the turn's whenever it answers last.
        // A turn's are put in place whole: bash, macOS's sh, writes them line by line, and a
        // test that looked in between saw the first few.
        "#!{shell}\nLINES='{}'\nRECEIVED='{}'\n[ \"$1 $2\" = 'auth status' ] || {{ printf '%s\\n' \"$@\" > '{args}.new' && mv -f '{args}.new' '{args}'; }}\nemit() {{ sed -n \"${{1}}p\" \"$LINES\"; }}\n_n=0\n",
        lines_path.display(),
        received_path.display(),
        args = dir.join(ARGS).display()
    );
    script.push_str(FIELDS);
    script.push_str(ASIDE);
    let mut count = 0;
    for step in steps {
        match step {
            Step::Read => script.push_str(READ_LINE),
            Step::ReadFor(text) => {
                let quoted = text.replace('\'', "'\\''");
                script.push_str(&format!(
                    "while :; do\n{READ_LINE}case \"$_line\" in *'{quoted}'*) break ;; esac\ndone\n"
                ));
            }
            Step::Say(line) => {
                count += 1;
                lines.push_str(&line.replace('\n', " "));
                lines.push('\n');
                let names = uuid_names(line);
                // A uuid is hex and dashes, a request's number letters, digits and `_`:
                // nothing in either means anything to sed.
                let mut edits: String = names
                    .iter()
                    .map(|k| format!(" -e \"s/{{uuid:{k}}}/${{_u{k}}}/g\""))
                    .collect();
                if line.contains("{request_id}") {
                    edits.push_str(" -e \"s/{request_id}/${_rq}/g\"");
                }
                if line.contains("{id}") {
                    edits.push_str(" -e \"s/{id}/${_jid}/g\"");
                }
                if edits.is_empty() {
                    // The shell prints a line with nothing to fill in by itself: no program starts.
                    let quoted = line.replace('\n', " ").replace('\'', "'\\''");
                    script.push_str(&format!("printf '%s\\n' '{quoted}'\n"));
                } else {
                    script.push_str(&format!("emit {count} | sed{edits}\n"));
                }
            }
            Step::Settings(applied) => {
                count += 1;
                lines.push_str(&format!(
                    r#"{{"type":"control_response","response":{{"subtype":"success","request_id":"{{request_id}}","response":{{"applied":{}}}}}}}"#,
                    applied.replace('\n', " ")
                ));
                lines.push('\n');
                script.push_str(&format!("_st={count}\n"));
            }
            Step::Goal(goal) => {
                count += 1;
                lines.push_str(&format!(
                    r#"{{"id":"glint-goal","result":{{"goal":{}}}}}"#,
                    goal.replace('\n', " ")
                ));
                lines.push('\n');
                script.push_str(&format!("_gl={count}\n"));
            }
            Step::Sleep(ms) => script.push_str(&format!("sleep {}\n", *ms as f64 / 1000.)),
            Step::Wait(name) => {
                // Every gate starts closed, also in a folder an earlier run left behind.
                let path = gate(dir, name);
                std::fs::remove_file(&path).ok();
                let quoted = path.display().to_string().replace('\'', "'\\''");
                // A test that fails before it opens the gate may leave the script
                // running (GPUI's test app keeps its session until the process ends):
                // the script ends once the program that started it has gone.
                script.push_str(&format!(
                    "while [ ! -e '{quoted}' ]; do kill -0 \"$PPID\" 2>/dev/null || exit 0; sleep 0.01; done\n"
                ));
            }
            Step::ReadAll => script.push_str("cat >> \"$RECEIVED\"\n"),
            Step::Shell(command) => {
                script.push_str(&format!("( {command} ) >/dev/null 2>&1\n"));
            }
            Step::Write { path, text } => {
                count += 1;
                lines.push_str(&text.replace('\n', " "));
                lines.push('\n');
                let quoted = path.replace('\'', "'\\''");
                script.push_str(&format!("emit {count} > '{quoted}'\n"));
            }
            Step::Warn(line) => {
                let quoted = line.replace('\'', "'\\''");
                script.push_str(&format!("printf '%s\\n' '{quoted}' >&2\n"));
            }
            Step::Quit => script.push_str("exit 0\n"),
            Step::Fail(code) => script.push_str(&format!("exit {code}\n")),
        }
    }
    script.push_str("while IFS= read -r _line; do aside || :; done\n");
    std::fs::write(&lines_path, lines)?;
    let staged = dir.join(format!("fake-claude.new-{number}"));
    std::fs::write(&staged, script)?;
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
    let path = dir.join("fake-claude");
    std::fs::rename(&staged, &path)?;
    Ok(path)
}

/// The numbers K of the `{uuid:K}` a line names, each once.
#[cfg(unix)]
fn uuid_names(line: &str) -> Vec<u32> {
    let mut names = Vec::new();
    for (at, _) in line.match_indices("{uuid:") {
        let rest = &line[at + "{uuid:".len()..];
        let Some(end) = rest.find('}') else {
            continue;
        };
        if let Ok(k) = rest[..end].parse::<u32>()
            && !names.contains(&k)
        {
            names.push(k);
        }
    }
    names
}

/// Not available here: the stand-in is a shell script.
#[cfg(not(unix))]
pub fn write(_dir: &Path, _steps: &[Step]) -> io::Result<PathBuf> {
    Err(io::Error::other("the stand-in CLI needs a Unix shell"))
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::session::Session;
    use crate::thread::EntryKind;
    use glint_platform::timing::HANG_GUARD;
    use std::time::{Duration, Instant};

    /// A line names its number, its request and its uuid the same whether the shell takes them
    /// out of it or, as the line is long, sed.
    #[test]
    fn long_and_short_lines_are_read_alike() {
        use glint_platform::process::Spawn as _;
        for pad in ["", &"x".repeat(5000)] {
            let dir = glint_platform::temp::run_dir("glint-agent-fake-fields");
            let steps = [
                Step::Read,
                Step::Read,
                Step::Say("it's {id} {request_id} {uuid:1}".into()),
                Step::Say("it's $HOME \\n %s".into()),
            ];
            let script = write(&dir, &steps).unwrap();
            let host = dir.join("host");
            let lines = format!(
                "{{\"id\":7,\"uuid\":\"a\",\"pad\":\"{pad}\",\"request_id\":\"r_1\",\"uuid\":\"b-2\",\"id\":421}}\n\
                 {{\"id\":\"text\",\"pad\":\"{pad}\"}}\n"
            );
            std::fs::write(&host, lines).unwrap();
            let output = glint_platform::command(&script)
                .stdin(std::fs::File::open(&host).unwrap())
                .stdout(std::process::Stdio::piped())
                .spawn_alone()
                .unwrap()
                .wait_with_output()
                .unwrap();
            assert_eq!(
                String::from_utf8_lossy(&output.stdout),
                "it's 421 r_1 b-2\nit's $HOME \\n %s\n",
                "{} characters more",
                pad.len()
            );
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    /// A script waiting at a gate its test never opens (the test failed first, and
    /// GPUI's test app keeps the session, so nothing kills the script) ends once the
    /// program that started it has gone, rather than polling until the machine
    /// restarts.
    #[test]
    fn a_gate_ends_with_its_parent() {
        use glint_platform::process::Spawn as _;
        let dir = glint_platform::temp::run_dir("glint-agent-fake-orphan");
        let pid_file = dir.join("pid");
        let script = write(
            &dir,
            &[
                Step::Shell(format!("echo $$ > '{}'", pid_file.display())),
                Step::Wait("never".into()),
            ],
        )
        .unwrap();
        // A parent that starts the script in the background and exits at once.
        let started = glint_platform::command("/bin/sh")
            .arg("-c")
            .arg(format!(
                "'{}' </dev/null >/dev/null 2>&1 &",
                script.display()
            ))
            .status_alone()
            .unwrap();
        assert!(started.success());
        let alive = |pid: &str| {
            glint_platform::command("/bin/kill")
                .args(["-0", pid])
                .stderr(std::process::Stdio::null())
                .status_alone()
                .is_ok_and(|status| status.success())
        };
        let deadline = Instant::now() + HANG_GUARD;
        let mut pid = String::new();
        while pid.is_empty() && Instant::now() < deadline {
            pid = std::fs::read_to_string(&pid_file)
                .unwrap_or_default()
                .trim()
                .to_string();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!pid.is_empty(), "the script started");
        while alive(&pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let ended = !alive(&pid);
        if !ended {
            glint_platform::command("/bin/kill")
                .arg(&pid)
                .status_alone()
                .ok();
        }
        std::fs::remove_dir_all(&dir).ok();
        assert!(ended, "the orphaned script still waits at its gate");
    }

    /// A script written while the last one still runs (a chat that goes back starts its
    /// agent anew) leaves the running one its own steps and lines.
    #[test]
    fn a_running_script_keeps_its_lines() {
        let dir = glint_platform::temp::run_dir("glint-agent-fake-rewrite");
        let reply = |text: &str| {
            Step::Say(format!(
                r#"{{"type":"assistant","message":{{"id":"m1","content":[{{"type":"text","text":"{text}"}}]}}}}"#
            ))
        };
        let done = || {
            Step::Say(
                r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":12}"#.into(),
            )
        };
        let script = write(
            &dir,
            &[
                Step::Read,
                initialized(),
                session_started("fake-1"),
                Step::Read,
                Step::Wait("turn".into()),
                reply("From the first script."),
                done(),
            ],
        )
        .unwrap();
        let mut session = Session::new(&dir, &script.display().to_string());
        session.send("hello", &[], Instant::now());
        let deadline = Instant::now() + HANG_GUARD;
        while received(&dir).len() < 2 && Instant::now() < deadline {
            session.pump(Instant::now());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(received(&dir).len(), 2, "the first script read the message");
        // The next script, with as many lines, while the first waits at its gate.
        write(
            &dir,
            &[
                Step::Read,
                initialized(),
                session_started("fake-2"),
                Step::Read,
                reply("From the second script."),
                done(),
            ],
        )
        .unwrap();
        open_gate(&dir, "turn").unwrap();
        while session.thread().is_running() && Instant::now() < deadline {
            session.pump(Instant::now());
            std::thread::sleep(Duration::from_millis(5));
        }
        let replies: Vec<String> = session
            .thread()
            .entries()
            .iter()
            .filter_map(|entry| match &entry.kind {
                EntryKind::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(replies, ["From the first script."]);
        drop(session);
        std::fs::remove_dir_all(&dir).ok();
    }
}
