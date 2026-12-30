//! A CLI's events (streamed and complete text, tool steps, permission requests, compaction, the
//! turn's result, a crash) interleaved at random with the person's messages, answers and Stop.
//! After every step the thread's entries, its pending permission requests and `is_running` are a
//! plain model's: nothing is lost or doubled.
//!
//! Replay a failure with the seed it prints:
//! `SEED=<seed> cargo test -p glint-agent random_event_order`.

use std::collections::VecDeque;
use std::time::Instant;

use glint_agent::protocol::parse;
use glint_agent::{EntryKind, Level, Thread, ToolStatus};
use glint_platform::seeds::{self, Rng};
use serde_json::json;

/// What the thread should show, entry by entry.
#[derive(Clone, Debug, PartialEq)]
enum Shown {
    User(String),
    Text(String),
    Tool(String, ToolStatus),
    Notice(Level),
    End { stopped: bool, failed: bool },
}

/// One thing the stand-in CLI says next in its turn.
#[derive(Clone, Debug)]
enum Say {
    /// A text block streamed in parts, then the complete message.
    Streamed {
        message: String,
        parts: Vec<String>,
    },
    /// A complete text message, not streamed.
    Text {
        message: String,
        text: String,
    },
    /// A tool call; `ask` asks the person first.
    ToolUse {
        message: String,
        tool: String,
        ask: bool,
    },
    /// The tool's result (after the person answered, when it asked).
    ToolResult {
        tool: String,
        is_error: bool,
    },
    Compacted,
    /// The turn's end.
    Result {
        is_error: bool,
    },
}

#[derive(Default)]
struct Model {
    shown: Vec<Shown>,
    running: bool,
    stop_requested: bool,
    /// Permission requests waiting for the person: (request id, tool id).
    pending: Vec<(String, String)>,
    denied: Vec<String>,
    /// What the CLI says next in the running turn, in order.
    script: VecDeque<Say>,
    /// The block streaming now: its message, the parts still to send, and its entry.
    streaming: Option<(String, VecDeque<String>, usize)>,
}

struct Names(u64);

impl Names {
    fn next(&mut self, prefix: &str) -> String {
        self.0 += 1;
        format!("{prefix}{}", self.0)
    }
}

fn feed(thread: &mut Thread, line: serde_json::Value, now: Instant) {
    let line = line.to_string();
    match parse(&line) {
        Ok(message) => thread.apply(message, now),
        Err(error) => panic!("the stand-in's line {line} parses: {error}"),
    }
}

fn shown(thread: &Thread) -> Vec<Shown> {
    thread
        .entries()
        .iter()
        .map(|entry| match &entry.kind {
            EntryKind::User { text, .. } => Shown::User(text.clone()),
            EntryKind::Text { text, .. } => Shown::Text(text.clone()),
            EntryKind::Tool(tool) => Shown::Tool(tool.tool_use_id.clone(), tool.status),
            EntryKind::Notice { level, .. } => Shown::Notice(*level),
            EntryKind::TurnEnd(end) => Shown::End {
                stopped: end.stopped,
                failed: end.error.is_some(),
            },
            EntryKind::Thinking { .. } => panic!("the stand-in never thinks"),
        })
        .collect()
}

/// A turn of one to five things said, then its result.
fn random_turn(rng: &mut Rng, names: &mut Names) -> VecDeque<Say> {
    let mut script = VecDeque::new();
    for _ in 0..rng.in_range(1..6) {
        let message = names.next("m");
        match rng.weighted(&[3, 2, 3, 1]) {
            0 => {
                let parts = (0..rng.in_range(1..4))
                    .map(|_| names.next("part "))
                    .collect();
                script.push_back(Say::Streamed { message, parts });
            }
            1 => script.push_back(Say::Text {
                message,
                text: names.next("said "),
            }),
            2 => {
                let tool = names.next("tool-");
                script.push_back(Say::ToolUse {
                    message,
                    tool: tool.clone(),
                    ask: rng.chance(50),
                });
                script.push_back(Say::ToolResult {
                    tool,
                    is_error: rng.chance(20),
                });
            }
            _ => script.push_back(Say::Compacted),
        }
    }
    script.push_back(Say::Result {
        is_error: rng.chance(20),
    });
    script
}

impl Model {
    /// The turn's end, by its result or by the process's death: unanswered tools stop,
    /// requests are dropped.
    fn finish(&mut self) {
        for entry in &mut self.shown {
            if let Shown::Tool(_, status) = entry
                && matches!(status, ToolStatus::Running | ToolStatus::Preparing)
            {
                *status = ToolStatus::Stopped;
            }
        }
        self.running = false;
        self.stop_requested = false;
        self.pending.clear();
        self.script.clear();
        self.streaming = None;
    }

    /// Whether the CLI can say its next thing: it waits for the person's answer before
    /// a tool asked about runs.
    fn cli_can_speak(&self) -> bool {
        if self.stop_requested || self.streaming.is_some() {
            return true;
        }
        match self.script.front() {
            Some(Say::ToolResult { tool, .. }) => !self.pending.iter().any(|(_, t)| t == tool),
            Some(_) => true,
            None => false,
        }
    }
}

/// The CLI says its next line, to the thread and to the model.
fn cli_speaks(rng: &mut Rng, thread: &mut Thread, model: &mut Model, names: &mut Names) -> String {
    let now = Instant::now();
    if model.stop_requested {
        // Stopped: the CLI ends the turn at once, whatever it was doing.
        model.script.clear();
        model.streaming = None;
        model.script.push_back(Say::Result { is_error: false });
    }
    if let Some((message, parts, entry)) = &mut model.streaming {
        let entry = *entry;
        let line = match parts.pop_front() {
            Some(part) => {
                if let Some(Shown::Text(text)) = model.shown.get_mut(entry) {
                    text.push_str(&part);
                }
                json!({"type": "stream_event", "event": {"type": "content_block_delta",
                    "index": 0, "delta": {"type": "text_delta", "text": part}}})
            }
            None => {
                let text = match model.shown.get(entry) {
                    Some(Shown::Text(text)) => text.clone(),
                    _ => panic!("the streamed block's entry is text"),
                };
                let line = json!({"type": "assistant", "message": {"id": message,
                    "content": [{"type": "text", "text": text}]}});
                model.streaming = None;
                line
            }
        };
        let said = format!("{line}");
        feed(thread, line, now);
        return said;
    }
    let Some(say) = model.script.pop_front() else {
        panic!("the CLI speaks only in a turn");
    };
    let said = format!("{say:?}");
    match say {
        Say::Streamed { message, parts } => {
            feed(
                thread,
                json!({"type": "stream_event", "event": {"type": "message_start",
                    "message": {"id": message}}}),
                now,
            );
            feed(
                thread,
                json!({"type": "stream_event", "event": {"type": "content_block_start",
                    "index": 0, "content_block": {"type": "text", "text": ""}}}),
                now,
            );
            model.shown.push(Shown::Text(String::new()));
            model.streaming = Some((message, parts.into(), model.shown.len() - 1));
        }
        Say::Text { message, text } => {
            feed(
                thread,
                json!({"type": "assistant", "message": {"id": message,
                    "content": [{"type": "text", "text": text}]}}),
                now,
            );
            model.shown.push(Shown::Text(text));
        }
        Say::ToolUse { message, tool, ask } => {
            feed(
                thread,
                json!({"type": "assistant", "message": {"id": message, "content": [
                    {"type": "tool_use", "id": tool, "name": "Bash",
                     "input": {"command": "ls"}}]}}),
                now,
            );
            model
                .shown
                .push(Shown::Tool(tool.clone(), ToolStatus::Running));
            if ask {
                let request = names.next("r");
                feed(
                    thread,
                    json!({"type": "control_request", "request_id": request, "request": {
                        "subtype": "can_use_tool", "tool_name": "Bash",
                        "input": {"command": "ls"}, "tool_use_id": tool}}),
                    now,
                );
                model.pending.push((request, tool));
            }
        }
        Say::ToolResult { tool, is_error } => {
            feed(
                thread,
                json!({"type": "user", "message": {"role": "user", "content": [
                    {"type": "tool_result", "tool_use_id": tool, "content": "out",
                     "is_error": is_error}]}}),
                now,
            );
            let status = if model.denied.contains(&tool) {
                ToolStatus::Denied
            } else if is_error {
                ToolStatus::Failed
            } else {
                ToolStatus::Done
            };
            for entry in &mut model.shown {
                if let Shown::Tool(id, old) = entry
                    && *id == tool
                {
                    *old = status;
                }
            }
        }
        Say::Compacted => {
            feed(
                thread,
                json!({"type": "system", "subtype": "compact_boundary",
                    "compact_metadata": {"trigger": "auto", "pre_tokens": 1000}}),
                now,
            );
            model.shown.push(Shown::Notice(Level::Info));
        }
        Say::Result { is_error } => {
            let subtype = if is_error {
                "error_during_execution"
            } else {
                "success"
            };
            feed(
                thread,
                json!({"type": "result", "subtype": subtype, "is_error": is_error,
                    "duration_ms": 10 + rng.below(100)}),
                now,
            );
            let stopped = model.stop_requested;
            model.finish();
            model.shown.push(Shown::End {
                stopped,
                failed: is_error && !stopped,
            });
        }
    }
    said
}

#[test]
fn random_event_order_loses_and_doubles_nothing() {
    seeds::run(
        "glint-agent",
        "random_event_order",
        seeds::DEFAULT_ITERATIONS,
        |rng| {
            let mut thread = Thread::new();
            let mut model = Model::default();
            let mut names = Names(0);
            let mut log: Vec<String> = Vec::new();
            for step in 0..150 {
                let now = Instant::now();
                let speak = if model.running && model.cli_can_speak() {
                    8
                } else {
                    0
                };
                let answer = if model.pending.is_empty() { 0 } else { 3 };
                let running = usize::from(model.running);
                match rng.weighted(&[speak, 2, answer, running, running]) {
                    0 => log.push(cli_speaks(rng, &mut thread, &mut model, &mut names)),
                    1 => {
                        let text = names.next("message ");
                        log.push(format!("person sends {text:?}"));
                        thread.push_user(&text, Vec::new(), now);
                        model.shown.push(Shown::User(text));
                        if !model.running {
                            model.running = true;
                            model.script = random_turn(rng, &mut names);
                        }
                    }
                    2 => {
                        let (request, tool) = model.pending.remove(rng.below(model.pending.len()));
                        let allowed = rng.chance(60);
                        log.push(format!("person answers {request} allowed {allowed}"));
                        thread.permission_resolved(&request, allowed);
                        if !allowed {
                            model.denied.push(tool);
                        }
                    }
                    3 => {
                        log.push("person presses Stop".into());
                        thread.interrupt_requested();
                        model.stop_requested = true;
                    }
                    _ => {
                        log.push("the CLI crashes".into());
                        thread.process_exited(Some("Claude Code exited (code 1).".into()), now);
                        model.finish();
                        model.shown.push(Shown::Notice(Level::Error));
                    }
                }
                let context = || format!("step {step}; log: {log:#?}");
                assert_eq!(shown(&thread), model.shown, "{}", context());
                assert_eq!(thread.is_running(), model.running, "{}", context());
                let pending: Vec<&str> = thread
                    .pending_permissions()
                    .iter()
                    .map(|p| p.request_id.as_str())
                    .collect();
                let expected: Vec<&str> = model.pending.iter().map(|(r, _)| r.as_str()).collect();
                assert_eq!(pending, expected, "{}", context());
                let mut ids: Vec<_> = thread.entries().iter().map(|e| e.id).collect();
                ids.sort();
                ids.dedup();
                assert_eq!(ids.len(), thread.entries().len(), "ids are unique");
            }
        },
    );
}
