//! Codex's thread items, told in the chat's terms.
//!
//! Codex reports a turn as items — an agent message, a piece of reasoning, a
//! command, a set of file changes, an MCP tool call — each started, sometimes
//! streamed, and completed. The chat already draws Claude Code's messages, so
//! each item is translated into those ([`Incoming`]): an agent message is a
//! text block, reasoning is thinking, a command is a `Bash` call with its
//! output as the result, a file change is an `Edit`, a `Write` or a `Delete`
//! per file, the to-do list is a `TodoWrite`. The thread, the tool lines and
//! the permission prompts then work for both agents alike.

use std::collections::HashSet;
use std::path::Path;

use serde_json::{Value, json};

use crate::attachment::{self, Attachment, AttachmentKind};
use crate::effect::Effect;
use crate::paths;
use crate::protocol::{AssistantMessage, Block, Incoming, StreamEvent, UserBlock, UserMessage};
use crate::tools::PictureLimit;
use crate::tools::{PICTURE, REVIEW};

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn stream(event: StreamEvent) -> Effect {
    Effect::Message(Incoming::Stream {
        event,
        parent_tool_use_id: None,
    })
}

fn assistant(id: &str, block: Block) -> Effect {
    Effect::Message(Incoming::Assistant(AssistantMessage {
        id: id.to_string(),
        blocks: vec![block],
        parent_tool_use_id: None,
        error: None,
        context_tokens: None,
    }))
}

fn tool_use(id: &str, name: &str, input: Value) -> Effect {
    assistant(
        "",
        Block::ToolUse {
            id: id.to_string(),
            name: name.to_string(),
            input,
        },
    )
}

fn tool_result(id: &str, text: String, is_error: bool, structured: Option<Value>) -> Effect {
    Effect::Message(Incoming::User(UserMessage {
        blocks: vec![UserBlock::ToolResult {
            tool_use_id: id.to_string(),
            text,
            images: 0,
            is_error,
        }],
        tool_use_result: structured,
        parent_tool_use_id: None,
        is_replay: false,
        is_synthetic: false,
        attachments: Vec::new(),
        is_compact_summary: false,
    }))
}

/// The kind of shell Codex runs a command through.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wrapper {
    /// `zsh`, `bash`, `sh`: `-lc` or `-c`, then the command as one argument.
    Posix,
    /// `powershell`, `pwsh`: `-Command` (or `-c`), then the command.
    PowerShell,
    /// `cmd`: `/c`, then the command.
    Cmd,
}

impl Wrapper {
    /// The shell `program` is, by its file's name: with or without the
    /// folders before it and Windows' `.exe`, in either case.
    fn of(program: &str) -> Option<Self> {
        let name = program
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(program)
            .to_ascii_lowercase();
        match name.strip_suffix(".exe").unwrap_or(&name) {
            "zsh" | "bash" | "sh" => Some(Wrapper::Posix),
            "powershell" | "pwsh" => Some(Wrapper::PowerShell),
            "cmd" => Some(Wrapper::Cmd),
            _ => None,
        }
    }

    /// Whether `switch` is the one the command follows.
    fn runs(self, switch: &str) -> bool {
        match self {
            Wrapper::Posix => matches!(switch, "-lc" | "-c"),
            Wrapper::PowerShell => ["-command", "-c"]
                .iter()
                .any(|name| switch.eq_ignore_ascii_case(name)),
            Wrapper::Cmd => switch.eq_ignore_ascii_case("/c"),
        }
    }

    /// Whether `switch` only says how the shell starts (no profile, no
    /// banner), with nothing of its own after it.
    fn skips(self, switch: &str) -> bool {
        let known: &[&str] = match self {
            Wrapper::Posix => &[],
            Wrapper::PowerShell => &["-noprofile", "-nologo", "-noninteractive"],
            Wrapper::Cmd => &["/d"],
        };
        known.iter().any(|name| switch.eq_ignore_ascii_case(name))
    }
}

/// The first word of a command line (the program, which Codex quotes when
/// its path has a space or a backslash) and what follows it.
fn program_and_rest(command: &str) -> Option<(&str, &str)> {
    let command = command.trim();
    for quote in ['\'', '"'] {
        if let Some(quoted) = command.strip_prefix(quote) {
            // A program's path has no quote of its own inside.
            let (program, rest) = quoted.split_once(quote)?;
            return rest
                .starts_with(char::is_whitespace)
                .then_some((program, rest));
        }
    }
    command.split_once(char::is_whitespace)
}

/// One argument as Codex quotes it (the way a POSIX shell reads it), without
/// its quotes; `None` when `quoted` is not exactly one such argument.
fn unquoted(quoted: &str) -> Option<String> {
    if let Some(body) = quoted
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
    {
        // A single quote inside single quotes is written '\''.
        let plain = body.replace("'\\''", "\u{0}");
        return (!plain.contains('\'')).then(|| plain.replace('\u{0}', "'"));
    }
    let body = quoted
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))?;
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(next @ ('"' | '\\' | '$' | '`')) => out.push(next),
                Some(next) => {
                    out.push('\\');
                    out.push(next);
                }
                None => out.push('\\'),
            },
            // The quoted text ended early: not one argument.
            '"' => return None,
            c => out.push(c),
        }
    }
    Some(out)
}

/// The command inside Codex's shell wrapper: `/bin/zsh -lc 'cargo test'` reads
/// as `cargo test`. So do the wrappers of Windows, where Codex runs commands
/// through PowerShell or `cmd`: `powershell.exe -NoProfile -Command 'cargo
/// test'` and `cmd.exe /c cargo test`. Anything quoted in a way this does not
/// follow stays whole.
pub(crate) fn unwrap_shell(command: &str) -> String {
    fn inner(command: &str) -> Option<String> {
        let (program, rest) = program_and_rest(command)?;
        let shell = Wrapper::of(program)?;
        let mut rest = rest.trim_start();
        let argument = loop {
            let (switch, after) = rest.split_once(char::is_whitespace)?;
            if shell.runs(switch) {
                break after.trim();
            }
            if !shell.skips(switch) {
                return None;
            }
            rest = after.trim_start();
        };
        if argument.starts_with(['\'', '"']) {
            return unquoted(argument);
        }
        // PowerShell and `cmd` take everything after the switch as the
        // command, so words without quotes are the command as it was typed.
        // A POSIX shell takes one argument only, and with quotes further in
        // there is no telling how the words were put together.
        (shell != Wrapper::Posix && !argument.is_empty() && !argument.contains(['\'', '"']))
            .then(|| argument.to_string())
    }
    inner(command).unwrap_or_else(|| command.to_string())
}

/// The hunks of a unified diff, as the chat's diffs take them
/// (`structuredPatch`): where each starts and its lines with their `+`, `-`
/// and space.
pub(crate) fn hunks(diff: &str) -> Vec<Value> {
    fn range(part: &str) -> (u64, u64) {
        let part = part.trim_start_matches(['-', '+']);
        match part.split_once(',') {
            Some((start, count)) => (start.parse().unwrap_or(0), count.parse().unwrap_or(0)),
            None => (part.parse().unwrap_or(0), 1),
        }
    }
    let mut out: Vec<Value> = Vec::new();
    for line in diff.lines() {
        if let Some(header) = line.strip_prefix("@@") {
            let mut parts = header.split_whitespace();
            let (old_start, old_lines) = range(parts.next().unwrap_or_default());
            let (new_start, new_lines) = range(parts.next().unwrap_or_default());
            out.push(json!({
                "oldStart": old_start,
                "oldLines": old_lines,
                "newStart": new_start,
                "newLines": new_lines,
                "lines": [],
            }));
        } else if let Some(lines) = out
            .last_mut()
            .and_then(|hunk| hunk.get_mut("lines"))
            .and_then(Value::as_array_mut)
        {
            lines.push(Value::String(line.to_string()));
        }
        // Before the first hunk: the file headers (`---`, `+++`), not shown.
    }
    out
}

/// A command as a tool call. A command that only reads a file, lists a folder
/// or searches reads as that ("Read src/main.rs"), as Codex's own apps show
/// it; anything else is a `Bash` call.
fn command_call(item: &Value) -> (&'static str, Value) {
    let cwd = text(item, "cwd");
    let absolute = |path: &str| {
        if path.is_empty() {
            cwd.clone()
        } else if Path::new(path).is_absolute() {
            path.to_string()
        } else {
            Path::new(&cwd)
                .join(path.trim_start_matches("./"))
                .display()
                .to_string()
        }
    };
    if let Some([action]) = item
        .get("commandActions")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    {
        let path = text(action, "path");
        match action.get("type").and_then(Value::as_str) {
            Some("read") if !path.is_empty() => {
                return ("Read", json!({ "file_path": absolute(&path) }));
            }
            Some("listFiles") => return ("LS", json!({ "path": absolute(&path) })),
            Some("search") if !text(action, "query").is_empty() => {
                return (
                    "Grep",
                    json!({ "pattern": text(action, "query"), "path": absolute(&path) }),
                );
            }
            _ => {}
        }
    }
    (
        "Bash",
        json!({ "command": unwrap_shell(&text(item, "command")) }),
    )
}

/// One file of a `fileChange` item as a tool call.
struct Change {
    id: String,
    name: &'static str,
    input: Value,
    /// What the result adds for the tool line (`{"type": "create"}`).
    structured: Option<Value>,
}

fn changes(item: &Value) -> Vec<Change> {
    let id = text(item, "id");
    let list = item
        .get("changes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    list.iter()
        .enumerate()
        .map(|(index, change)| {
            let path = text(change, "path");
            let diff = text(change, "diff");
            let kind = change.get("kind");
            let moved = kind
                .and_then(|kind| kind.get("move_path"))
                .and_then(Value::as_str)
                .filter(|path| !path.is_empty());
            let (name, input, structured) = match kind
                .and_then(|kind| kind.get("type"))
                .and_then(Value::as_str)
            {
                // A new file's "diff" is the file.
                Some("add") => (
                    "Write",
                    json!({ "file_path": path, "content": diff }),
                    Some(json!({ "type": "create" })),
                ),
                Some("delete") => (
                    "Delete",
                    json!({ "file_path": path, "content": diff }),
                    None,
                ),
                _ => (
                    "Edit",
                    json!({ "file_path": moved.unwrap_or(&path), "patch": hunks(&diff) }),
                    None,
                ),
            };
            Change {
                // One file: the item itself (a permission request names it).
                id: if list.len() == 1 {
                    id.clone()
                } else {
                    format!("{id}#{index}")
                },
                name,
                input,
                structured,
            }
        })
        .collect()
}

/// The ids of the tool calls an item shows as (a file change has one a file).
pub(crate) fn tool_ids(item: &Value) -> Vec<String> {
    match item.get("type").and_then(Value::as_str) {
        Some("fileChange") => changes(item).into_iter().map(|change| change.id).collect(),
        _ => vec![text(item, "id")],
    }
}

/// The text parts of an MCP or dynamic tool result.
fn content_text(parts: Option<&Value>) -> String {
    parts
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|part| part.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The item whose text is streaming.
struct Streaming {
    id: String,
    /// The part of a reasoning summary being written.
    part: i64,
}

/// What a picture was asked for, as Codex put it.
fn picture_input(item: &Value) -> Value {
    json!({ "prompt": text(item, "revisedPrompt") })
}

/// What came of a picture: its file, where Codex saved one on this machine, else its bytes
/// (base64); or why there is none, with the time the plan's limit goes.
fn picture_result(id: &str, item: &Value) -> Effect {
    if let Some(failure) = item.get("failure").filter(|failure| !failure.is_null()) {
        let limit = failure.get("type").and_then(Value::as_str) == Some("usageLimitExceeded");
        if !limit {
            return tool_result(id, "Codex could not make the picture.".into(), true, None);
        }
        let resets_at = failure.get("resetsAt").and_then(Value::as_u64);
        let failure = PictureLimit { resets_at };
        return tool_result(
            id,
            failure.text(),
            true,
            Some(json!({ "limit": true, "resetsAt": resets_at })),
        );
    }
    let saved = text(item, "savedPath");
    if !saved.is_empty() && Path::new(&saved).is_file() {
        return tool_result(id, String::new(), false, Some(json!({ "path": saved })));
    }
    let data = text(item, "result");
    if data.is_empty() {
        return tool_result(id, "Codex could not make the picture.".into(), true, None);
    }
    tool_result(id, String::new(), false, Some(json!({ "data": data })))
}

/// Where a review stands in the turn that runs it.
#[derive(Default)]
enum Review {
    /// There is none.
    #[default]
    No,
    /// The reviewer works, as this step.
    Runs(String),
    /// It ended with this text, which shows; Codex says it once more as a message.
    Ended {
        said: String,
        /// The message that may say it again, while it streams, and its text so far.
        again: Option<(String, String)>,
    },
}

/// Turns items into [`Effect`]s, keeping what that needs across them: which
/// item streams, which were shown.
#[derive(Default)]
pub(crate) struct Translator {
    streaming: Option<Streaming>,
    /// Items another item's stream cut short: what they said already shows.
    cut: HashSet<String>,
    /// Items whose tool calls are in the thread.
    started: HashSet<String>,
    /// To-do lists shown so far (each update is a step of its own).
    plans: u32,
    review: Review,
}

impl Translator {
    /// An item began: its tool calls show as running. Text shows with its
    /// first piece ([`Translator::delta`]) or when it completes.
    pub fn started(&mut self, item: &Value) -> Vec<Effect> {
        let id = text(item, "id");
        let calls: Vec<Effect> = match item.get("type").and_then(Value::as_str) {
            Some("commandExecution") => {
                let (name, input) = command_call(item);
                vec![tool_use(&id, name, input)]
            }
            Some("fileChange") => changes(item)
                .into_iter()
                .map(|change| tool_use(&change.id, change.name, change.input))
                .collect(),
            Some("mcpToolCall") => vec![tool_use(
                &id,
                &format!("mcp__{}__{}", text(item, "server"), text(item, "tool")),
                item.get("arguments").cloned().unwrap_or(Value::Null),
            )],
            Some("dynamicToolCall") => vec![tool_use(
                &id,
                &text(item, "tool"),
                item.get("arguments").cloned().unwrap_or(Value::Null),
            )],
            Some("webSearch") => vec![tool_use(
                &id,
                "WebSearch",
                json!({ "query": text(item, "query") }),
            )],
            Some("imageView") => vec![tool_use(
                &id,
                "Read",
                json!({ "file_path": text(item, "path") }),
            )],
            Some("collabAgentToolCall") => vec![tool_use(
                &id,
                "Agent",
                json!({ "description": text(item, "prompt") }),
            )],
            Some("imageGeneration") => vec![tool_use(&id, PICTURE, picture_input(item))],
            Some("enteredReviewMode") if !self.started.contains(&id) => {
                self.review = Review::Runs(id.clone());
                vec![tool_use(
                    &id,
                    REVIEW,
                    json!({ "target": text(item, "review") }),
                )]
            }
            _ => Vec::new(),
        };
        if !calls.is_empty() {
            self.started.insert(id);
        }
        calls
    }

    /// A piece of an item's text arrived. `part` numbers the parts of a
    /// reasoning summary (a new one starts a new paragraph).
    pub fn delta(&mut self, id: &str, piece: &str, thinking: bool, part: i64) -> Vec<Effect> {
        if piece.is_empty() {
            return Vec::new();
        }
        if !thinking {
            match &mut self.review {
                Review::No => {}
                // What the reviewer writes is its report in the making: the review shows whole.
                Review::Runs(_) => return Vec::new(),
                Review::Ended { said, again } => {
                    let (of, text) = again.get_or_insert_with(|| (id.to_string(), String::new()));
                    if of == id {
                        text.push_str(piece);
                        if said.trim().starts_with(text.trim()) {
                            return Vec::new();
                        }
                        // Not the review after all: it shows, from its first word.
                        let text = std::mem::take(text);
                        self.review = Review::No;
                        return self.stream_piece(id, &text, thinking, part);
                    }
                }
            }
        }
        self.stream_piece(id, piece, thinking, part)
    }

    fn stream_piece(&mut self, id: &str, piece: &str, thinking: bool, part: i64) -> Vec<Effect> {
        let mut out = Vec::new();
        let mut paragraph = false;
        match &mut self.streaming {
            Some(streaming) if streaming.id == id => {
                if part > streaming.part {
                    streaming.part = part;
                    paragraph = true;
                }
            }
            current => {
                if let Some(old) = current.take() {
                    out.push(stream(StreamEvent::BlockStop { index: 0 }));
                    self.cut.insert(old.id);
                }
                out.push(stream(StreamEvent::MessageStart { id: id.to_string() }));
                out.push(stream(StreamEvent::BlockStart {
                    index: 0,
                    block: if thinking {
                        Block::Thinking(String::new())
                    } else {
                        Block::Text(String::new())
                    },
                }));
                *current = Some(Streaming {
                    id: id.to_string(),
                    part,
                });
            }
        }
        let text = if paragraph {
            format!("\n\n{piece}")
        } else {
            piece.to_string()
        };
        out.push(stream(if thinking {
            StreamEvent::ThinkingDelta { index: 0, text }
        } else {
            StreamEvent::TextDelta { index: 0, text }
        }));
        out
    }

    /// The whole text of an item: it replaces what streamed, or shows now.
    fn finish_text(&mut self, id: &str, text: String, thinking: bool) -> Vec<Effect> {
        let block = |text: String| {
            if thinking {
                Block::Thinking(text)
            } else {
                Block::Text(text)
            }
        };
        if self.streaming.as_ref().is_some_and(|s| s.id == id) {
            self.streaming = None;
            return vec![
                stream(StreamEvent::BlockStop { index: 0 }),
                assistant(id, block(text)),
            ];
        }
        if self.cut.remove(id) || text.trim().is_empty() {
            return Vec::new();
        }
        vec![assistant("", block(text))]
    }

    /// An item finished: text shows whole, tool calls get their results.
    pub fn completed(&mut self, item: &Value) -> Vec<Effect> {
        let id = text(item, "id");
        let kind = item.get("type").and_then(Value::as_str).unwrap_or_default();
        match kind {
            "agentMessage" => {
                let words = text(item, "text");
                match &self.review {
                    Review::No => {}
                    Review::Runs(_) => return Vec::new(),
                    Review::Ended { said, .. } => {
                        let again = said.trim() == words.trim();
                        self.review = Review::No;
                        if again {
                            return Vec::new();
                        }
                    }
                }
                return self.finish_text(&id, words, false);
            }
            "plan" => return self.finish_text(&id, text(item, "text"), false),
            // The step goes on until the reviewer is done.
            "enteredReviewMode" => return self.started(item),
            "exitedReviewMode" => {
                let said = text(item, "review");
                let mut out = Vec::new();
                if let Review::Runs(step) = &self.review {
                    out.push(tool_result(step, String::new(), false, None));
                }
                if !said.trim().is_empty() {
                    out.push(assistant("", Block::Text(said.clone())));
                }
                self.review = Review::Ended { said, again: None };
                return out;
            }
            "reasoning" => {
                let parts = |key: &str| {
                    item.get(key)
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .filter(|part| !part.trim().is_empty())
                        .collect::<Vec<_>>()
                        .join("\n\n")
                };
                let summary = parts("summary");
                let thought = if summary.is_empty() {
                    parts("content")
                } else {
                    summary
                };
                return self.finish_text(&id, thought, true);
            }
            "contextCompaction" => {
                return vec![Effect::Message(Incoming::Compacted(Default::default()))];
            }
            _ => {}
        }
        // A tool call that was never announced (a recorded thread) is, now.
        let mut out = if self.started.contains(&id) {
            Vec::new()
        } else {
            self.started(item)
        };
        if out.is_empty() && !self.started.contains(&id) {
            return out;
        }
        let status = text(item, "status");
        let declined = status == "declined";
        let failed = status == "failed";
        match kind {
            "commandExecution" => {
                if declined {
                    out.push(Effect::Denied(id.clone()));
                }
                let exit = item.get("exitCode").and_then(Value::as_i64);
                // The exit code goes with the result so that a chat carried over to another agent
                // can name it, as an ACP agent's raw output does.
                out.push(tool_result(
                    &id,
                    text(item, "aggregatedOutput"),
                    failed || exit.is_some_and(|code| code != 0),
                    exit.map(|code| json!({ "exitCode": code })),
                ));
            }
            "fileChange" => {
                for change in changes(item) {
                    // What was written may differ from what was proposed.
                    out.push(Effect::Revise(change.id.clone(), change.input));
                    if declined {
                        out.push(Effect::Denied(change.id.clone()));
                    }
                    out.push(tool_result(
                        &change.id,
                        String::new(),
                        failed,
                        change.structured,
                    ));
                }
            }
            "mcpToolCall" => {
                let error = item
                    .get("error")
                    .and_then(|error| error.get("message"))
                    .and_then(Value::as_str);
                let result = match error {
                    Some(error) => error.to_string(),
                    None => content_text(item.get("result").and_then(|r| r.get("content"))),
                };
                out.push(tool_result(&id, result, failed || error.is_some(), None));
            }
            "dynamicToolCall" => {
                let success = item.get("success").and_then(Value::as_bool);
                out.push(tool_result(
                    &id,
                    content_text(item.get("contentItems")),
                    failed || success == Some(false),
                    None,
                ));
            }
            "webSearch" => {
                out.push(Effect::Revise(
                    id.clone(),
                    json!({ "query": text(item, "query") }),
                ));
                out.push(tool_result(&id, String::new(), false, None));
            }
            "imageView" => out.push(tool_result(&id, String::new(), false, None)),
            "collabAgentToolCall" => out.push(tool_result(&id, String::new(), failed, None)),
            "imageGeneration" => {
                // The prompt Codex wrote may come only with the picture.
                out.push(Effect::Revise(id.clone(), picture_input(item)));
                out.push(picture_result(&id, item));
            }
            _ => {}
        }
        out
    }

    /// The agent's to-do list changed (`turn/plan/updated`): a step of its
    /// own, as Claude Code's `TodoWrite` is.
    pub fn plan(&mut self, turn: &str, steps: Option<&Value>) -> Vec<Effect> {
        let todos: Vec<Value> = steps
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|step| !text(step, "step").is_empty())
            .map(|step| {
                json!({
                    "content": text(step, "step"),
                    "status": match text(step, "status").as_str() {
                        "inProgress" => "in_progress",
                        "completed" => "completed",
                        _ => "pending",
                    },
                })
            })
            .collect();
        if todos.is_empty() {
            return Vec::new();
        }
        self.plans += 1;
        let id = format!("plan-{turn}-{}", self.plans);
        vec![
            tool_use(&id, "TodoWrite", json!({ "todos": todos })),
            tool_result(&id, String::new(), false, None),
        ]
    }
}

/// What the person sent, as a recorded thread has it: its text, the pictures
/// sent with it and the `@path` references it ends with.
fn user_message(item: &Value, cwd: &Path) -> Effect {
    let mut said = String::new();
    let mut attachments = Vec::new();
    for part in item
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        match part.get("type").and_then(Value::as_str) {
            Some("text") => said.push_str(&text(part, "text")),
            Some("localImage") => attachments.push(Attachment {
                path: text(part, "path").into(),
                kind: AttachmentKind::Image,
            }),
            _ => {}
        }
    }
    let (said, mentioned) = attachment::take_mentions(&said, cwd);
    attachments.extend(mentioned);
    Effect::Message(Incoming::User(UserMessage {
        blocks: vec![UserBlock::Text(said)],
        tool_use_result: None,
        parent_tool_use_id: None,
        is_replay: false,
        is_synthetic: false,
        attachments,
        is_compact_summary: false,
    }))
}

/// A recorded thread (`thread/read` with its turns) as the effects that
/// rebuild it.
pub(crate) fn recorded(thread: &Value, cwd: &Path) -> Vec<Effect> {
    let mut translator = Translator::default();
    let mut out = Vec::new();
    let turns = thread
        .get("turns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    for turn in turns {
        let mut messages = 0;
        translator.review = Review::No;
        let items = || {
            turn.get("items")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        };
        // A review's turn has no message of the person's: Codex wrote the request.
        let reviews = items().any(|item| text(item, "type") == "enteredReviewMode");
        for item in items() {
            if item.get("type").and_then(Value::as_str) == Some("userMessage") {
                if reviews {
                    continue;
                }
                out.push(user_message(item, cwd));
                messages += 1;
                // A message after the turn's first was sent while it ran (`turn/steer`).
                if messages > 1 {
                    out.push(Effect::Joined);
                }
            } else if text(item, "status") == "inProgress" {
                out.extend(translator.started(item));
            } else {
                out.extend(translator.completed(item));
            }
        }
        // A thread forks through a turn that ended.
        let id = text(turn, "id");
        if !id.is_empty() && text(turn, "status") != "inProgress" {
            out.push(Effect::Point {
                at: id,
                before_message: false,
            });
        }
    }
    out
}

/// What a message is sent as (`turn/start`'s `input`): its text with the
/// references to files and folders added, and the pictures Codex reads.
pub(crate) fn input(said: &str, attachments: &[Attachment], cwd: &Path, here: bool) -> Value {
    let (pictures, others): (Vec<&Attachment>, Vec<&Attachment>) = attachments
        .iter()
        .partition(|attachment| attachment.inline_media_type().is_some());
    let mut prompt = said.trim_end().to_string();
    if !others.is_empty() {
        if !prompt.is_empty() {
            prompt.push_str("\n\n");
        }
        let mentions: Vec<String> = others
            .iter()
            .map(|other| other.mention_for(cwd, here))
            .collect();
        prompt.push_str(&mentions.join(" "));
    }
    let mut items = Vec::new();
    if !prompt.is_empty() {
        items.push(json!({ "type": "text", "text": prompt, "text_elements": [] }));
    }
    for picture in pictures {
        if !here {
            // The server on another machine has no such file: the picture itself goes.
            if let Some(image) = picture.inline_image() {
                let url = format!("data:{};base64,{}", image.media_type, image.base64);
                items.push(json!({ "type": "image", "url": url }));
            }
            continue;
        }
        // As other programs name it: a canonical Windows path's `\\?\` is
        // nothing Codex should be handed.
        let path = paths::plain(&picture.path);
        items.push(json!({ "type": "localImage", "path": path.to_string_lossy() }));
    }
    Value::Array(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_chat::{apply, step};
    use crate::thread::{EntryKind, Thread};
    use crate::tools::{self, ToolBody, ToolKind};

    /// Gives a turn in `/proj` the items of `rows`, each as it is told of (`started`,
    /// `completed`): after each the steps it shows as are what the row says.
    fn walk(rows: &[(&str, &str, &[&str])]) -> Thread {
        let root = Path::new("/proj");
        let mut thread = Thread::new();
        let mut translator = Translator::default();
        for (told, json, shown) in rows {
            let item: Value = serde_json::from_str(json).expect("JSON");
            let effects = match *told {
                "started" => translator.started(&item),
                _ => translator.completed(&item),
            };
            apply(&mut thread, effects);
            let ids = tool_ids(&item);
            let steps = ids
                .iter()
                .map(|id| step(thread.tool(id).expect("a step"), root));
            assert_eq!(steps.collect::<Vec<_>>(), *shown, "{told} {json}");
        }
        thread
    }

    /// A command reads without the shell Codex runs it in, on each system; a line that is no
    /// shell with one command of its own is left as it is.
    #[test]
    #[rustfmt::skip]
    fn the_shell_wrapper_comes_off() {
        for (line, command) in [
            ("/bin/zsh -lc 'cat note.txt'", "cat note.txt"),
            (r#"/bin/zsh -lc "pwd && rg --files -g 'note.txt'""#, "pwd && rg --files -g 'note.txt'"),
            (r#"bash -lc 'echo '\''hi'\'''"#, "echo 'hi'"),
            (r#"sh -c "echo \"a\" \$HOME""#, r#"echo "a" $HOME"#),
            // The shell's own path may come quoted.
            ("'/bin/zsh' -lc 'cat note.txt'", "cat note.txt"),
            // PowerShell and cmd, quoted either way, with the switches that only say how one starts.
            ("powershell.exe -Command 'Get-ChildItem'", "Get-ChildItem"),
            (r"'C:\Program Files\PowerShell\7\pwsh.exe' -NoProfile -Command 'Get-Content note.txt'", "Get-Content note.txt"),
            (r#""C:\\WINDOWS\\System32\\WindowsPowerShell\\v1.0\\powershell.exe" -NoLogo -NoProfile -Command "Get-Content \"my file.txt\"""#, r#"Get-Content "my file.txt""#),
            (r"PowerShell.EXE -command 'Get-Content '\''my file.txt'\'''", "Get-Content 'my file.txt'"),
            // Without quotes, everything after the switch is the command.
            ("pwsh -c ls", "ls"),
            ("powershell -NoProfile -Command Get-ChildItem -Recurse src", "Get-ChildItem -Recurse src"),
            ("cmd.exe /c dir", "dir"),
            (r#"cmd /C "dir /b""#, "dir /b"),
            (r"C:\Windows\System32\cmd.exe /d /c cargo test -p glint", "cargo test -p glint"),
            // Git Bash is a POSIX shell with a Windows path.
            (r"'C:\Program Files\Git\bin\bash.exe' -lc 'ls -la'", "ls -la"),
        ] {
            assert_eq!(unwrap_shell(line), command, "{line}");
        }
        for whole in [
            "cargo test -p glint",
            "zsh -lc 'a' 'b'",
            "bash -lc ls -la",
            "zsh -lc",
            "zsh",
            "'/bin/zsh -lc 'x'",
            r#"sh -c "a" b""#,
            // A switch this does not know, quotes it cannot follow, or no command at all.
            "powershell.exe -File build.ps1",
            "powershell.exe -ExecutionPolicy Bypass -Command 'x'",
            "powershell.exe -Command Get-Content 'my file.txt'",
            "powershell.exe -Command 'a' 'b'",
            "powershell.exe -Command",
            "pwsh.exe",
            "cmd.exe /k dir",
            r#"cmd.exe /c "dir" /b"#,
            r"C:\tools\notcmd.exe /c dir",
        ] {
            assert_eq!(unwrap_shell(whole), whole);
        }
    }

    /// A thought and a reply stream, a new part of the thought as a new paragraph. The reply
    /// cuts the thought off where it is, and neither shows twice when it completes: the reply's
    /// whole text replaces what streamed. One that never streamed shows whole, an empty one
    /// not at all.
    #[test]
    fn text_streams_and_completes() {
        let mut translator = Translator::default();
        let mut thread = Thread::new();
        let shown = |thread: &Thread| -> Vec<(String, bool)> {
            let entries = thread.entries().iter();
            entries
                .map(|entry| match &entry.kind {
                    EntryKind::Thinking {
                        text, streaming, ..
                    } => (format!("({text})"), *streaming),
                    EntryKind::Text { text, streaming } => (text.clone(), *streaming),
                    other => panic!("{other:?}"),
                })
                .collect()
        };
        for (text, part) in [("**Reading**", 0), (" the file", 0), ("**Editing**", 1)] {
            apply(&mut thread, translator.delta("rs_1", text, true, part));
        }
        let thought = "(**Reading** the file\n\n**Editing**)".to_string();
        assert_eq!(shown(&thread), [(thought.clone(), true)]);
        for text in ["I", "’ll run it"] {
            apply(&mut thread, translator.delta("msg_1", text, false, 0));
        }
        let thought = (thought, false);
        let reply = |text: &str, streaming| (text.to_string(), streaming);
        let cut = [thought.clone(), reply("I’ll run it", true)];
        assert_eq!(shown(&thread), cut);

        let done = json!({"type": "reasoning", "id": "rs_1", "summary": ["**Reading** the file", "**Editing**"], "content": []});
        apply(&mut thread, translator.completed(&done));
        assert_eq!(shown(&thread), cut);
        for item in [
            json!({"type": "agentMessage", "id": "msg_1", "text": "I’ll run it.", "phase": "commentary"}),
            json!({"type": "agentMessage", "id": "msg_2", "text": "Done."}),
            json!({"type": "reasoning", "id": "rs_2", "summary": [], "content": []}),
        ] {
            apply(&mut thread, translator.completed(&item));
        }
        let whole = [thought, reply("I’ll run it.", false), reply("Done.", false)];
        assert_eq!(shown(&thread), whole);
    }

    /// A command reads as a `Bash` call with its output; one that only reads a file, lists or
    /// searches reads as that; a declined one says so.
    #[test]
    #[rustfmt::skip]
    fn commands() {
        walk(&[
            ("started", r#"{"type":"commandExecution","id":"exec-1","command":"/bin/zsh -lc 'cargo test'","cwd":"/proj","status":"inProgress","commandActions":[{"type":"unknown","command":"cargo test"}],"aggregatedOutput":null,"exitCode":null}"#,
                &["Bash Running | Running cargo test | $ cargo test > "]),
            ("completed", r#"{"type":"commandExecution","id":"exec-1","command":"/bin/zsh -lc 'cargo test'","cwd":"/proj","status":"failed","commandActions":[{"type":"unknown","command":"cargo test"}],"aggregatedOutput":"error: no tests\n","exitCode":101}"#,
                &["Bash Failed | Failed to run cargo test | $ cargo test > error: no tests"]),
            ("completed", r#"{"type":"commandExecution","id":"exec-2","command":"/bin/zsh -lc 'cat src/main.rs'","cwd":"/proj","status":"completed","commandActions":[{"type":"read","command":"cat src/main.rs","name":"main.rs","path":"/proj/src/main.rs"}],"aggregatedOutput":"fn main() {}\n","exitCode":0}"#,
                &["Read Done | Read src/main.rs"]),
            ("completed", r#"{"type":"commandExecution","id":"exec-3","command":"/bin/zsh -lc 'ls -la'","cwd":"/proj","status":"completed","commandActions":[{"type":"listFiles","command":"ls -la","path":null}],"aggregatedOutput":"src\n","exitCode":0}"#,
                &["LS Done | Listed . | src"]),
            ("completed", r#"{"type":"commandExecution","id":"exec-4","command":"/bin/zsh -lc 'rg glide src'","cwd":"/proj","status":"completed","commandActions":[{"type":"search","command":"rg glide src","query":"glide","path":"src"}],"aggregatedOutput":"src/a.rs:1:glide\nsrc/b.rs:9:glide\n","exitCode":0}"#,
                &["Grep Done | Searched for glide | 2 results | src/a.rs:1:glide\nsrc/b.rs:9:glide"]),
            ("completed", r#"{"type":"commandExecution","id":"exec-5","command":"/bin/zsh -lc 'rm -rf target'","cwd":"/proj","status":"declined","commandActions":[],"aggregatedOutput":null,"exitCode":null}"#,
                &["Bash Denied | Declined: run rm -rf target | $ rm -rf target > "]),
        ]);
    }

    /// A file change is a step a file: a new file, an edit with every hunk of its diff, a
    /// deletion. The diff shows before the change is made (a question previews it). One file
    /// keeps the item's id; a declined change says so.
    #[test]
    #[rustfmt::skip]
    fn file_changes() {
        let change = r#"{"type":"fileChange","id":"patch-1","changes":[
            {"path":"/proj/a.txt","kind":{"type":"add"},"diff":"one\ntwo\n"},
            {"path":"/proj/note.txt","kind":{"type":"update","move_path":null},"diff":"--- a/note.txt\n+++ b/note.txt\n@@ -3,2 +3,2 @@\n context\n-hello\n+hello world\n@@ -10,2 +10,3 @@\n a\n+b\n c\n"},
            {"path":"/proj/old.txt","kind":{"type":"delete"},"diff":"gone\n"}],"status":"STATUS"}"#;
        let one = r#"{"type":"fileChange","id":"patch-2","changes":[{"path":"/proj/b.txt","kind":{"type":"update"},"diff":"@@ -1 +1 @@\n-a\n+b\n"}],"status":"declined"}"#;
        let turn = walk(&[
            ("started", &change.replace("STATUS", "inProgress"), &["Write Running | Writing a.txt | +2 −0 | +one/+two", "Edit Running | Editing note.txt | +2 −1 |  context/-hello/+hello world/…/ a/+b/ c", "Delete Running | Deleting old.txt | +0 −1 | -gone"]),
            ("completed", &change.replace("STATUS", "completed"), &["Write Done | Created a.txt | +2 −0 | +one/+two", "Edit Done | Edited note.txt | +2 −1 |  context/-hello/+hello world/…/ a/+b/ c", "Delete Done | Deleted old.txt | +0 −1 | -gone"]),
            ("completed", one, &["Edit Denied | Declined: edit b.txt | +1 −1 | -a/+b"]),
        ]);
        let edit = turn.tool("patch-1#1").expect("the edit");
        assert_eq!(tools::describe(edit, None).lines, Some((3, 12)));
        assert_eq!(edit.input["patch"], json!([
            {"oldStart": 3, "oldLines": 2, "newStart": 3, "newLines": 2, "lines": [" context", "-hello", "+hello world"]},
            {"oldStart": 10, "oldLines": 2, "newStart": 10, "newLines": 3, "lines": [" a", "+b", " c"]},
        ]));
        assert!(turn.tool("patch-2").is_some());
    }

    /// Codex's other steps: a tool of an MCP server, a web search, whose words are known when
    /// it is done, and its plan as a to-do list.
    #[test]
    #[rustfmt::skip]
    fn other_tools_and_the_to_do_list() {
        walk(&[
            ("completed", r#"{"type":"mcpToolCall","id":"mcp-1","server":"docs","tool":"search","arguments":{"q":"gpui"},"status":"completed","result":{"content":[{"type":"text","text":"3 pages"}]},"error":null}"#,
                &["mcp__docs__search Done | Used search (docs) | {\n  \"q\": \"gpui\"\n}\n\n3 pages"]),
            ("completed", r#"{"type":"mcpToolCall","id":"mcp-2","server":"docs","tool":"open","arguments":{},"status":"failed","result":null,"error":{"message":"not signed in"}}"#,
                &["mcp__docs__open Failed | Failed to use open (docs) | not signed in"]),
            ("started", r#"{"type":"webSearch","id":"ws-1","query":""}"#, &["WebSearch Running | Searching the web for"]),
            ("completed", r#"{"type":"webSearch","id":"ws-1","query":"gpui canvas"}"#, &["WebSearch Done | Searched the web for gpui canvas"]),
        ]);
        let mut thread = Thread::new();
        let mut translator = Translator::default();
        let steps = json!([
            {"step": "Read the code", "status": "completed"},
            {"step": "Fix it", "status": "inProgress"},
            {"step": "Test", "status": "pending"},
        ]);
        apply(&mut thread, translator.plan("turn-1", Some(&steps)));
        let list = thread.tool("plan-turn-1-1").expect("the list");
        let shown = "TodoWrite Done | Updated the to-do list | 1/3 done | Read the code (Done)/Fix it (InProgress)/Test (Pending)";
        assert_eq!(step(list, Path::new("/proj")), shown);
        assert!(translator.plan("turn-1", Some(&json!([]))).is_empty());
    }

    #[test]
    fn a_message_with_attachments() {
        let dir = glint_platform::temp::run_dir("glint-codex-input");
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("shot.png"), b"\x89PNG....").unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() {}").unwrap();
        let attachments = [
            Attachment::from_path(&dir.join("shot.png")),
            Attachment::from_path(&dir.join("src/main.rs")),
            Attachment::from_path(&dir.join("src")),
        ];
        // To a server on another machine the picture goes itself: it has no such file.
        let there = input("", &attachments[..1], &dir, false);
        assert_eq!(
            there,
            json!([{"type": "image", "url": "data:image/png;base64,iVBORy4uLi4="}])
        );
        let input = input("Look at these", &attachments, &dir, true);
        // References are written with this system's separator.
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(
            input,
            json!([
                {"type": "text", "text": format!("Look at these\n\n@src{sep}main.rs @src{sep}"), "text_elements": []},
                {"type": "localImage", "path": dir.join("shot.png")},
            ])
        );
        // The same message, read back from a recorded thread.
        let sent = json!({"type": "userMessage", "id": "u1", "content": input});
        let mut thread = Thread::new();
        apply(&mut thread, vec![user_message(&sent, &dir)]);
        let EntryKind::User { text, attachments } = &thread.entries()[0].kind else {
            panic!()
        };
        assert_eq!(text, "Look at these");
        assert_eq!(attachments.len(), 3);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A picture is a step with its prompt and its file; with no such file, its bytes; a failure
    /// says when the plan's limit goes.
    #[test]
    fn a_made_picture() {
        let dir = glint_platform::temp::run_dir("glint-codex-picture");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("ig_1.png");
        std::fs::write(&file, b"png").unwrap();
        let file = file.display().to_string();
        let resets_at = 1_798_200_000u64;
        let clock = crate::usage::LocalTime::of(
            std::time::UNIX_EPOCH + std::time::Duration::from_secs(resets_at),
        )
        .clock();
        // What Codex says of the picture; the step's title, body, bytes and result text.
        let cases = [
            (
                "a saved file",
                json!({"savedPath": file, "result": "aGk=", "failure": null}),
                "Made a picture",
                ToolBody::Picture(Some(file)),
                None,
            ),
            (
                "no file",
                json!({"result": "aGk=", "failure": null}),
                "Made a picture",
                ToolBody::Picture(None),
                Some("aGk="),
            ),
            (
                "a file that is not on this machine",
                json!({"savedPath": "/nowhere/ig.png", "result": "aGk=", "failure": null}),
                "Made a picture",
                ToolBody::Picture(None),
                Some("aGk="),
            ),
            (
                "over the limit",
                json!({"result": "", "status": "failed",
                    "failure": {"type": "usageLimitExceeded", "limitId": "img", "resetsAt": resets_at}}),
                "Failed to make a picture",
                ToolBody::Text(format!(
                    "The plan's limit for pictures is used up. It resets at {clock}."
                )),
                None,
            ),
            (
                "nothing came",
                json!({"result": "", "status": "failed", "failure": null}),
                "Failed to make a picture",
                ToolBody::Text("Codex could not make the picture.".into()),
                None,
            ),
        ];
        for (case, said, title, body, bytes) in cases {
            let mut thread = Thread::with_agent(crate::Agent::Codex);
            let mut translator = Translator::default();
            let began = json!({"type": "imageGeneration", "id": "ig-1", "status": "inProgress",
                "revisedPrompt": null, "failure": null, "result": ""});
            apply(&mut thread, translator.started(&began));
            let running = tools::describe(thread.tool("ig-1").unwrap(), None);
            assert_eq!(running.title, "Making a picture", "{case}");
            assert_eq!(running.kind, ToolKind::Picture, "{case}");
            let mut done = json!({"type": "imageGeneration", "id": "ig-1", "status": "completed",
                "revisedPrompt": "A lighthouse at dusk"});
            for (key, value) in said.as_object().unwrap() {
                done[key] = value.clone();
            }
            apply(&mut thread, translator.completed(&done));
            let tool = thread.tool("ig-1").unwrap();
            let view = tools::describe(tool, None);
            assert_eq!(view.title, title, "{case}");
            assert_eq!(
                view.detail.as_deref(),
                Some("A lighthouse at dusk"),
                "{case}"
            );
            assert_eq!(view.body, body, "{case}");
            assert_eq!(tools::picture_bytes(tool), bytes, "{case}");
            assert_eq!(
                tools::picture_limit(tool).map(|limit| limit.resets_at),
                (case == "over the limit").then_some(Some(resets_at)),
                "{case}"
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
