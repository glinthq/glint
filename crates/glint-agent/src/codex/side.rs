//! Side questions to Codex: a fork of the chat's thread that is written nowhere, on the chat's own
//! server. Both threads' lines come over one pipe, sorted here by `threadId`: what is said of a
//! side thread never reaches the chat, and the reverse.

use serde_json::{Value, json};

use super::{Client, Request, Settings, error_text};
use crate::protocol::Refusal;
use crate::side::SideFailure;

/// What the side thread is told in place of Glint's other instructions.
const INSTRUCTIONS: &str = "The person asks about the conversation above, beside it, while the \
    work in it may still go on. Answer from what the conversation already says, briefly. Do not \
    run commands, do not change files, and do not go on with the work. If the conversation does \
    not say, say that you do not know.";

/// News of the question of this number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SideEvent {
    /// Its answer as far as it is written.
    Writes(u64, String),
    /// Its answer is whole.
    Answered(u64),
    /// There will be none.
    Failed(u64, SideFailure),
    /// The server ended, with this code and these words.
    Ended(u64, Option<i32>, String),
}

/// The thread beside the chat's, and what is asked in it.
#[derive(Default)]
pub(super) struct SideThreads {
    /// The side thread, and the chat's age when it was forked.
    open: Option<(String, u64)>,
    /// Side threads let go of: what is still said of them is nobody's.
    left: Vec<String>,
    /// Those of them whose turn the server has yet to name: it is stopped once it has a name.
    nameless: Vec<String>,
    /// How often the chat's conversation moved on.
    chat_age: u64,
    /// The server has written something of a chat it began: before that there is nothing to fork
    /// ("no rollout found").
    written: bool,
    asked: Option<Asked>,
    /// Forks the server has yet to answer.
    forking: usize,
    /// What was said meanwhile of threads that are not the chat's: one may be the fork.
    held: Vec<Value>,
    events: Vec<SideEvent>,
}

/// The question on its way.
struct Asked {
    number: u64,
    /// The person's words.
    question: String,
    /// The same with the earlier questions and answers before them, for a new fork.
    with_earlier: String,
    /// It waits for the chat's thread, whose fork answers it.
    waits: bool,
    /// The person's MCP servers, all switched off, as the fork's `config` names them.
    servers: Servers,
    /// Its turn was asked for, and the server has not named it yet.
    starting: bool,
    turn: Option<String>,
    /// The answer's messages by their ids.
    messages: Vec<(String, String)>,
}

/// What is known of the person's MCP servers.
enum Servers {
    Unasked,
    Asked,
    Off(Value),
}

impl SideThreads {
    /// The chat's conversation moved on: the next question goes to a new fork.
    pub fn chat_moved(&mut self) {
        self.chat_age += 1;
    }

    /// The server recorded something of the chat.
    pub fn chat_written(&mut self) {
        self.written = true;
        self.chat_moved();
    }

    /// Whether a question is on its way.
    pub fn waits(&self) -> bool {
        self.asked.is_some()
    }

    /// The server is gone.
    pub fn ended(&mut self, code: Option<i32>, why: &str) {
        if let Some(asked) = self.asked.take() {
            self.events
                .push(SideEvent::Ended(asked.number, code, why.to_string()));
        }
    }

    /// The held lines, once no fork is under way.
    pub fn released(&mut self) -> Vec<Value> {
        if self.forking > 0 {
            return Vec::new();
        }
        std::mem::take(&mut self.held)
    }

    /// Whether `thread` is one beside the chat.
    fn is_beside(&self, thread: &str) -> bool {
        self.open.as_ref().is_some_and(|(id, _)| id == thread)
            || self.left.iter().any(|id| id == thread)
    }

    /// News since the last call.
    pub fn take_events(&mut self) -> Vec<SideEvent> {
        std::mem::take(&mut self.events)
    }
}

/// The thread a line of the server's is about.
fn thread_of(message: &Value) -> Option<&str> {
    let params = message.get("params")?;
    params
        .get("threadId")
        .or_else(|| params.pointer("/thread/id"))
        .and_then(Value::as_str)
}

impl Client {
    /// Asks `question` beside the chat; `with_earlier` is the same with the earlier questions
    /// and answers before it.
    pub fn ask_beside(
        &mut self,
        number: u64,
        question: &str,
        with_earlier: String,
        settings: &Settings,
    ) {
        self.side.asked = Some(Asked {
            number,
            question: question.to_string(),
            with_earlier,
            waits: true,
            servers: Servers::Unasked,
            starting: false,
            turn: None,
            messages: Vec::new(),
        });
        self.side_goes(settings);
    }

    /// News of the side questions since the last call.
    pub fn take_side_events(&mut self) -> Vec<SideEvent> {
        self.side.take_events()
    }

    /// Lets go of the side thread and of the question in it.
    pub fn drop_side(&mut self) {
        let asked = self.side.asked.take();
        let Some((thread, _)) = self.side.open.take() else {
            return;
        };
        match asked {
            Some(Asked {
                turn: Some(turn), ..
            }) => self.stop_turn(&thread, &turn),
            Some(Asked { starting: true, .. }) => {
                self.side.nameless.push(thread.clone());
                self.side.left.push(thread);
                return;
            }
            _ => {}
        }
        self.leave(thread);
    }

    fn stop_turn(&mut self, thread: &str, turn: &str) {
        self.request(
            Request::Other,
            "turn/interrupt",
            json!({ "threadId": thread, "turnId": turn }),
        );
    }

    fn leave(&mut self, thread: String) {
        self.unsubscribe(&thread);
        self.side.left.push(thread);
    }

    fn unsubscribe(&mut self, thread: &str) {
        self.request(
            Request::Other,
            "thread/unsubscribe",
            json!({ "threadId": thread }),
        );
    }

    /// Sends the question that waits, once there is a thread to fork.
    pub(super) fn side_goes(&mut self, settings: &Settings) {
        let Some(asked) = self.side.asked.as_mut().filter(|asked| asked.waits) else {
            return;
        };
        if let Some((thread, age)) = &self.side.open
            && *age == self.side.chat_age
        {
            let (thread, question) = (thread.clone(), asked.question.clone());
            asked.waits = false;
            self.side_turn(&thread, &question, settings);
            return;
        }
        if self.opening || !(self.side.written || self.reopened || self.thread_id.is_none()) {
            return;
        }
        // The chat's thread as it is now, or what it will go on from.
        let (source, last_turn, path) = match (&self.thread_id, settings.fork, settings.resume) {
            (Some(id), ..) => (id.as_str(), None, None),
            (None, Some((id, turn)), _) => (id, turn, None),
            (None, None, Some(id)) => (id, None, settings.resume_path),
            (None, None, None) => {
                self.side_fails(SideFailure::Said("Codex did not start a thread.".into()));
                return;
            }
        };
        let number = asked.number;
        // Their tools may change things, and one the person allowed for good asks nobody. An
        // empty table takes none away, for Codex adds tables up: each is switched off by name.
        let servers = match &asked.servers {
            Servers::Off(servers) => servers.clone(),
            Servers::Asked => return,
            Servers::Unasked => {
                asked.servers = Servers::Asked;
                self.request(
                    Request::SideConfig(number),
                    "config/read",
                    json!({ "cwd": settings.cwd }),
                );
                return;
            }
        };
        asked.waits = false;
        let mut params = json!({
            "threadId": source,
            // Written nowhere, and in no list. A server that keeps threads in pages wants the
            // second with the first.
            "ephemeral": true,
            "excludeTurns": true,
            "cwd": settings.cwd,
            "approvalPolicy": "never",
            "sandbox": "read-only",
            "developerInstructions": INSTRUCTIONS,
            // Apps and plugins bring servers of their own.
            "config": {
                "mcp_servers": servers,
                "features": { "apps": false, "plugins": false },
            },
        });
        if let Some(turn) = last_turn {
            params["lastTurnId"] = json!(turn);
        }
        if let Some(path) = path {
            params["path"] = json!(path);
        }
        if let Some(model) = self.model(settings.model) {
            params["model"] = json!(model);
        }
        if let Some((old, _)) = self.side.open.take() {
            self.leave(old);
        }
        self.side.forking += 1;
        let age = self.side.chat_age;
        self.request(Request::SideFork(number, age), "thread/fork", params);
    }

    /// The server answered `config/read` for the question `number`.
    pub(super) fn side_config(
        &mut self,
        number: u64,
        result: Result<Value, Refusal>,
        settings: &Settings,
    ) {
        let Some(asked) = self.side.asked.as_mut().filter(|a| a.number == number) else {
            return;
        };
        match result {
            Ok(result) => {
                let servers = result
                    .pointer("/config/mcp_servers")
                    .and_then(Value::as_object);
                let off = servers
                    .into_iter()
                    .flatten()
                    .map(|(name, _)| (name.clone(), json!({ "enabled": false })))
                    .collect();
                asked.servers = Servers::Off(Value::Object(off));
                self.side_goes(settings);
            }
            // Without their names the side thread could change things.
            Err(error) => self.side_fails(SideFailure::Said(error_text(&error.text))),
        }
    }

    fn side_turn(&mut self, thread: &str, text: &str, settings: &Settings) {
        let Some(asked) = self.side.asked.as_mut() else {
            return;
        };
        asked.starting = true;
        let number = asked.number;
        let mut params = json!({
            "threadId": thread,
            "input": [{ "type": "text", "text": text }],
            "cwd": settings.cwd,
            "approvalPolicy": "never",
            "sandboxPolicy": { "type": "readOnly" },
        });
        if let Some(model) = self.model(settings.model) {
            params["model"] = json!(model);
        }
        if let Some(effort) = settings.effort.filter(|effort| !effort.is_empty()) {
            params["effort"] = json!(effort);
        }
        self.request(
            Request::SideTurn(number, thread.to_string()),
            "turn/start",
            params,
        );
    }

    /// The server answered `thread/fork` for the question `number`, asked when the chat was
    /// `age` old.
    pub(super) fn side_forked(
        &mut self,
        number: u64,
        age: u64,
        result: Result<Value, Refusal>,
        settings: &Settings,
    ) {
        self.side.forking = self.side.forking.saturating_sub(1);
        let wanted = |side: &SideThreads| side.asked.as_ref().is_some_and(|a| a.number == number);
        let thread = match &result {
            Ok(result) => result.pointer("/thread/id").and_then(Value::as_str),
            Err(_) => None,
        };
        let Some(thread) = thread.map(str::to_string) else {
            if wanted(&self.side) {
                self.side_fails(match result {
                    Ok(_) => SideFailure::Said("Codex did not start a thread.".into()),
                    Err(error) => SideFailure::Said(error_text(&error.text)),
                });
            }
            return;
        };
        if !wanted(&self.side) {
            // Taken back meanwhile.
            self.leave(thread);
            return;
        }
        self.side.open = Some((thread.clone(), age));
        let text = self
            .side
            .asked
            .as_ref()
            .map(|asked| asked.with_earlier.clone())
            .unwrap_or_default();
        self.side_turn(&thread, &text, settings);
    }

    /// The server answered `turn/start` in the side thread `thread` for the question `number`.
    pub(super) fn side_turn_answered(
        &mut self,
        number: u64,
        thread: String,
        result: Result<Value, Refusal>,
    ) {
        let turn = result.as_ref().ok().and_then(|result| {
            let turn = result.pointer("/turn/id").and_then(Value::as_str);
            turn.map(str::to_string)
        });
        if let Some(at) = self.side.nameless.iter().position(|id| *id == thread) {
            // Taken back meanwhile.
            self.side.nameless.remove(at);
            if let Some(turn) = turn {
                self.stop_turn(&thread, &turn);
            }
            self.unsubscribe(&thread);
            return;
        }
        let Some(asked) = self.side.asked.as_mut().filter(|a| a.number == number) else {
            return;
        };
        asked.starting = false;
        match result {
            Ok(_) => asked.turn = turn.or(asked.turn.take()),
            Err(error) => self.side_fails(SideFailure::Said(error_text(&error.text))),
        }
    }

    /// The question has no answer. Its thread knows of a turn that went wrong: the next
    /// question gets another.
    fn side_fails(&mut self, why: SideFailure) {
        if let Some(asked) = &self.side.asked {
            let event = SideEvent::Failed(asked.number, why);
            self.side.events.push(event);
        }
        self.drop_side();
    }

    /// Takes a line about a side thread; returns any other, for the chat.
    pub(super) fn not_beside(&mut self, message: Value) -> Option<Value> {
        let Some(thread) = thread_of(&message) else {
            return Some(message);
        };
        if self.thread_id.as_deref() == Some(thread) {
            return Some(message);
        }
        if !self.side.is_beside(thread) {
            if self.side.forking == 0 {
                // A subagent's, say: the chat's as ever.
                return Some(message);
            }
            self.side.held.push(message);
            return None;
        }
        let method = message.get("method").and_then(Value::as_str);
        let params = message.get("params").unwrap_or(&Value::Null);
        match (method, message.get("id")) {
            (Some(method), Some(id)) => self.refuse(method, id, params),
            (Some(method), None) if self.side.open.as_ref().is_some_and(|(id, _)| id == thread) => {
                self.side_told(method, params);
            }
            _ => {}
        }
        None
    }

    /// Whatever a side thread asks is refused, and the person never sees it: it only answers.
    fn refuse(&mut self, method: &str, id: &Value, params: &Value) {
        let answer = match method {
            "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
                let may_decline = params
                    .get("availableDecisions")
                    .and_then(Value::as_array)
                    .is_none_or(|offered| offered.iter().any(|d| d.as_str() == Some("decline")));
                json!({ "decision": if may_decline { "decline" } else { "cancel" } })
            }
            "item/permissions/requestApproval" => json!({ "permissions": {}, "scope": "turn" }),
            "item/tool/requestUserInput" => json!({ "answers": {} }),
            "mcpServer/elicitation/request" => json!({ "action": "decline", "content": null }),
            _ => {
                self.line(
                    json!({
                        "id": id,
                        "error": { "code": -32601, "message": format!("{method} is not supported") },
                    })
                    .to_string(),
                );
                return;
            }
        };
        self.respond(id, answer);
    }

    /// The server told something of the open side thread.
    fn side_told(&mut self, method: &str, params: &Value) {
        let Some(asked) = self.side.asked.as_mut() else {
            return;
        };
        let text = |value: &Value, key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        match method {
            "turn/started" => {
                if let Some(turn) = params.pointer("/turn/id").and_then(Value::as_str) {
                    asked.turn = Some(turn.to_string());
                }
            }
            "item/agentMessage/delta" => {
                asked
                    .message(&text(params, "itemId"))
                    .push_str(&text(params, "delta"));
                let event = SideEvent::Writes(asked.number, asked.answer());
                self.side.events.push(event);
            }
            "item/completed" => {
                let item = params.get("item").unwrap_or(&Value::Null);
                if item.get("type").and_then(Value::as_str) == Some("agentMessage") {
                    *asked.message(&text(item, "id")) = text(item, "text");
                    let event = SideEvent::Writes(asked.number, asked.answer());
                    self.side.events.push(event);
                }
            }
            "error" if params.get("willRetry").and_then(Value::as_bool) != Some(true) => {
                let error = params.get("error").unwrap_or(&Value::Null);
                self.side_fails(failure(error));
            }
            "turn/completed" => {
                let turn = params.get("turn").unwrap_or(&Value::Null);
                match turn.get("status").and_then(Value::as_str) {
                    Some("failed") => {
                        self.side_fails(failure(turn.get("error").unwrap_or(&Value::Null)));
                    }
                    Some("interrupted") => self.side_fails(SideFailure::Ended),
                    _ => {
                        let event = SideEvent::Answered(asked.number);
                        self.side.asked = None;
                        self.side.events.push(event);
                    }
                }
            }
            _ => {}
        }
    }
}

impl Asked {
    /// The message `id` of the answer, begun if it is new.
    fn message(&mut self, id: &str) -> &mut String {
        let at = match self.messages.iter().position(|(known, _)| known == id) {
            Some(at) => at,
            None => {
                self.messages.push((id.to_string(), String::new()));
                self.messages.len() - 1
            }
        };
        &mut self.messages[at].1
    }

    fn answer(&self) -> String {
        let said: Vec<&str> = self
            .messages
            .iter()
            .map(|(_, text)| text.as_str())
            .filter(|text| !text.is_empty())
            .collect();
        said.join("\n\n")
    }
}

/// Why a turn of the side thread failed.
fn failure(error: &Value) -> SideFailure {
    if error.get("codexErrorInfo").and_then(Value::as_str) == Some("unauthorized") {
        return SideFailure::SignedOut;
    }
    match error.get("message").and_then(Value::as_str) {
        Some(message) if !message.is_empty() => SideFailure::Said(error_text(message)),
        _ => SideFailure::Said("Codex reported an error.".into()),
    }
}
