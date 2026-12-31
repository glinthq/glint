//! An ACP agent's `session/update` notifications, told in the chat's terms.
//!
//! The chat draws Claude Code's messages ([`Incoming`]), as it does for Codex
//! (see [`crate::codex`]): a message streams as text, a thought as thinking,
//! a tool call becomes the tool the chat knows best for its kind — a shell
//! command is `Bash`, a read `Read`, an edit with its diff `Edit` (or `Write`
//! for a new file), a search `Grep`, a fetch `WebFetch` — and anything else
//! an [`AGENT_STEP`] that reads as the agent titled it. The agent's plan is a
//! `TodoWrite`.
//!
//! Agents fill the optional fields of a tool call each in their own way, and
//! often only in later updates, so everything here is read leniently.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use glint_platform::Platform;
use glint_platform::num::saturate;
use imara_diff::{Algorithm, Diff, InternedInput};
use serde_json::{Value, json};

use crate::attachment::{self, Attachment};
use crate::effect::Effect;
use crate::paths;
use crate::protocol::{
    AGENT_STEP, AssistantMessage, Block, Incoming, StreamEvent, UserBlock, UserMessage,
};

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

pub(crate) fn tool_use(id: &str, name: &str, input: Value) -> Effect {
    assistant(
        "",
        Block::ToolUse {
            id: id.to_string(),
            name: name.to_string(),
            input,
        },
    )
}

pub(crate) fn tool_result(
    id: &str,
    text: String,
    is_error: bool,
    structured: Option<Value>,
) -> Effect {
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

/// Lines of context around each change, as `diff -u` keeps them.
const CONTEXT: u32 = 3;

/// The hunks of the change from `old` to `new`, as the chat's diffs take them
/// (`structuredPatch`: where each starts, and its lines with their `+`, `-`
/// and space). ACP reports an edit as the text before and after, often the
/// whole file: this is the part that changed.
pub(crate) fn patch(old: &str, new: &str) -> Vec<Value> {
    let before: Vec<&str> = old.lines().collect();
    let after: Vec<&str> = new.lines().collect();
    let mut input: InternedInput<&str> = InternedInput::default();
    input.update_before(before.iter().copied());
    input.update_after(after.iter().copied());
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);

    struct Group {
        old_start: u32,
        new_start: u32,
        old_end: u32,
        new_end: u32,
        lines: Vec<String>,
    }
    fn close(group: Group, before: &[&str]) -> Value {
        let Group {
            old_start,
            new_start,
            mut old_end,
            mut new_end,
            mut lines,
        } = group;
        let tail = saturate::<u32>(before.len()).min(old_end + CONTEXT);
        for row in old_end..tail {
            lines.push(format!(" {}", before[row as usize]));
        }
        new_end += tail - old_end;
        old_end = tail;
        json!({
            "oldStart": old_start + 1,
            "oldLines": old_end - old_start,
            "newStart": new_start + 1,
            "newLines": new_end - new_start,
            "lines": lines,
        })
    }
    let mut out = Vec::new();
    let mut group: Option<Group> = None;
    for hunk in diff.hunks() {
        let (gone, came) = (hunk.before, hunk.after);
        match &mut group {
            // Close enough to the last change to share its context.
            Some(current) if gone.start <= current.old_end + 2 * CONTEXT => {
                for row in current.old_end..gone.start {
                    current.lines.push(format!(" {}", before[row as usize]));
                }
            }
            _ => {
                if let Some(done) = group.take() {
                    out.push(close(done, &before));
                }
                let lead = CONTEXT.min(gone.start).min(came.start);
                let mut lines = Vec::new();
                for row in gone.start - lead..gone.start {
                    lines.push(format!(" {}", before[row as usize]));
                }
                group = Some(Group {
                    old_start: gone.start - lead,
                    new_start: came.start - lead,
                    old_end: gone.start,
                    new_end: came.start,
                    lines,
                });
            }
        }
        let Some(current) = group.as_mut() else {
            continue;
        };
        for row in gone.clone() {
            current.lines.push(format!("-{}", before[row as usize]));
        }
        for row in came.clone() {
            current.lines.push(format!("+{}", after[row as usize]));
        }
        current.old_end = gone.end;
        current.new_end = came.end;
    }
    if let Some(done) = group {
        out.push(close(done, &before));
    }
    out
}

/// A path as a tool call names it, made absolute against the project. An
/// agent may name a file by its `file://` address: that is turned into the
/// path this system writes (on Windows `file:///C:/proj/a.rs` is
/// `C:\proj\a.rs`, not `/C:/proj/a.rs`).
fn absolute(path: &str, cwd: &Path) -> String {
    let named = paths::file_url_path(path, Platform::native());
    let path = named.as_deref().unwrap_or(path);
    if path.is_empty() || Path::new(path).is_absolute() {
        path.to_string()
    } else {
        // Rebuilt from its parts: without the `./`, and with one kind of
        // separator where the agent's `src/a.rs` meets `C:\proj`.
        cwd.join(path)
            .components()
            .collect::<PathBuf>()
            .display()
            .to_string()
    }
}

/// The first of `keys` that holds text in `value`.
fn first_text<'a>(value: Option<&'a Value>, keys: &[&str]) -> Option<&'a str> {
    let value = value?;
    keys.iter()
        .find_map(|key| value.get(*key).and_then(Value::as_str))
        .filter(|found| !found.trim().is_empty())
}

/// A title in backticks (`` `cargo test` ``) without them.
fn unquoted(title: &str) -> &str {
    let title = title.trim();
    title
        .strip_prefix('`')
        .and_then(|rest| rest.strip_suffix('`'))
        .unwrap_or(title)
}

/// The tool the chat shows a tool call as: its name, its input, and what its
/// result adds (`{"type": "create"}` for a new file). `cursor` reads Cursor's
/// own titles too (its "Find …" finds files by name), which another agent's
/// titles do not mean.
pub(crate) fn describe_for(
    call: &Value,
    cwd: &Path,
    cursor: bool,
) -> (String, Value, Option<Value>) {
    let kind = text(call, "kind");
    let title = text(call, "title");
    let raw = call.get("rawInput").filter(|raw| !raw.is_null());
    let path = call
        .get("locations")
        .and_then(Value::as_array)
        .and_then(|locations| locations.first())
        .and_then(|location| location.get("path"))
        .and_then(Value::as_str)
        .or_else(|| {
            first_text(
                raw,
                &[
                    "path",
                    "file_path",
                    "filePath",
                    "target_file",
                    "targetFile",
                    "file",
                ],
            )
        })
        .map(|path| absolute(path, cwd));
    let line = call
        .get("locations")
        .and_then(Value::as_array)
        .and_then(|locations| locations.first())
        .and_then(|location| location.get("line"))
        .and_then(Value::as_u64);
    let diffs: Vec<&Value> = call
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| item.get("type").and_then(Value::as_str) == Some("diff"))
        .collect();
    let step = || {
        let mut input = json!({ "title": title, "kind": kind });
        if let Some(raw) = raw {
            input["input"] = raw.clone();
        }
        if let Some(path) = &path {
            input["path"] = json!(path);
        }
        (AGENT_STEP.to_string(), input, None)
    };
    // Cursor's plan, which its `cursor/create_plan` then asks about.
    if raw
        .and_then(|raw| raw.get("_toolName"))
        .and_then(Value::as_str)
        == Some("createPlan")
    {
        let plan = first_text(raw, &["plan"]).unwrap_or(title.as_str());
        return ("ExitPlanMode".into(), json!({ "plan": plan }), None);
    }
    if let Some(first) = diffs.first() {
        let file = absolute(&text(first, "path"), cwd);
        let mut new_text = text(first, "newText");
        // Cursor writes a new file as a diff from /dev/null, headers and all.
        let old = first
            .get("oldText")
            .and_then(Value::as_str)
            .filter(|old| !old.starts_with("-- /dev/null") && !old.starts_with("--- /dev/null"));
        if old.is_none()
            && let Some((header, rest)) = new_text.split_once('\n')
            && (header.starts_with("++ b/") || header.starts_with("+++ b/"))
        {
            new_text = rest.to_string();
        }
        return match old {
            // No text before: a new file.
            None => (
                "Write".into(),
                json!({ "file_path": file, "content": new_text }),
                Some(json!({ "type": "create" })),
            ),
            Some(old) if kind == "delete" => (
                "Delete".into(),
                json!({ "file_path": file, "content": old }),
                None,
            ),
            Some(_) => {
                // Every diff of the same file, one after the other.
                let hunks: Vec<Value> = diffs
                    .iter()
                    .filter(|diff| absolute(&text(diff, "path"), cwd) == file)
                    .flat_map(|diff| {
                        patch(
                            diff.get("oldText")
                                .and_then(Value::as_str)
                                .unwrap_or_default(),
                            &text(diff, "newText"),
                        )
                    })
                    .collect();
                (
                    "Edit".into(),
                    json!({ "file_path": file, "patch": hunks }),
                    None,
                )
            }
        };
    }
    match kind.as_str() {
        "execute" => {
            let command = match raw.and_then(|raw| raw.get("command")) {
                Some(Value::String(command)) if !command.trim().is_empty() => command.clone(),
                Some(Value::Array(parts)) if !parts.is_empty() => parts
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" "),
                // The title, where it is the command in backticks (not
                // "Terminal", what a call is named before it says more).
                _ if title.trim().starts_with('`') => unquoted(&title).to_string(),
                _ => String::new(),
            };
            if command.is_empty() {
                return step();
            }
            let mut input = json!({ "command": command });
            if let Some(description) = first_text(raw, &["description", "explanation"]) {
                input["description"] = json!(description);
            }
            ("Bash".into(), input, None)
        }
        "read" => match &path {
            Some(path) => {
                let mut input = json!({ "file_path": path });
                for key in ["offset", "limit"] {
                    if let Some(number) = raw.and_then(|raw| raw.get(key)).and_then(Value::as_u64) {
                        input[key] = json!(number);
                    }
                }
                if input.get("offset").is_none()
                    && let Some(line) = line.filter(|line| *line > 1)
                {
                    input["offset"] = json!(line);
                }
                ("Read".into(), input, None)
            }
            None => step(),
        },
        "edit" => match &path {
            Some(path) => ("Edit".into(), json!({ "file_path": path }), None),
            None => step(),
        },
        "delete" => match &path {
            Some(path) => ("Delete".into(), json!({ "file_path": path }), None),
            None => step(),
        },
        "search" => match first_text(raw, &["pattern", "query", "regex", "search", "glob"]) {
            Some(pattern) => {
                let mut input = json!({ "pattern": pattern });
                if let Some(path) = &path {
                    input["path"] = json!(path);
                }
                // Cursor's "Find `**/main.rs`" finds files by name.
                let files =
                    (cursor && title.starts_with("Find")) || first_text(raw, &["glob"]).is_some();
                (if files { "Glob" } else { "Grep" }.into(), input, None)
            }
            None => step(),
        },
        "fetch" => {
            if let Some(url) = first_text(raw, &["url", "uri"]) {
                ("WebFetch".into(), json!({ "url": url }), None)
            } else if let Some(query) = first_text(raw, &["query", "search_term", "searchTerm"]) {
                ("WebSearch".into(), json!({ "query": query }), None)
            } else {
                step()
            }
        }
        _ => step(),
    }
}

/// What a finished tool call printed or returned, as text: its raw output
/// (a command's stdout and stderr, a file's content), else its content.
fn output(call: &Value) -> String {
    match call.get("rawOutput") {
        Some(Value::String(out)) if !out.trim().is_empty() => return out.clone(),
        Some(raw @ Value::Object(_)) => {
            if let Some(out) = first_text(
                Some(raw),
                &["output", "stdout", "result", "content", "text"],
            ) {
                let mut out = out.to_string();
                if let Some(stderr) = first_text(Some(raw), &["stderr"]) {
                    out.push('\n');
                    out.push_str(stderr);
                }
                return out;
            }
        }
        _ => {}
    }
    call.get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| item.get("type").and_then(Value::as_str) == Some("content"))
        .filter_map(|item| item.get("content"))
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        .map(|block| text(block, "text"))
        .filter(|part| !part.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// What a finished call's result adds for its line: a new file, a command's
/// stdout and stderr, how many files a search found.
fn structured(name: &str, call: &Value, created: Option<Value>) -> Option<Value> {
    let raw = call.get("rawOutput").filter(|raw| raw.is_object());
    let count = |key: &str| raw.and_then(|raw| raw.get(key)).and_then(Value::as_u64);
    match name {
        "Write" => created,
        "Bash" => raw.cloned(),
        "Glob" => count("totalFiles").map(|n| json!({ "numFiles": n })),
        "Grep" => count("totalMatches")
            .or_else(|| count("totalFiles"))
            .map(|n| json!({ "numLines": n })),
        _ => None,
    }
}

/// A tool call as the thread has it.
struct Tool {
    /// Every field the agent reported so far, merged.
    call: Value,
    /// The tool and the input the thread shows.
    name: String,
    input: Value,
    finished: bool,
}

/// The message whose text is streaming.
struct Streaming {
    id: String,
    thinking: bool,
    text: String,
}

/// Turns `session/update`s into [`Effect`]s, keeping what that needs across
/// them: the text streaming, the tool calls shown.
pub(crate) struct Translator {
    cwd: PathBuf,
    /// The agent is Cursor (its own titles mean something).
    cursor: bool,
    streaming: Option<Streaming>,
    messages: u32,
    tools: HashMap<String, Tool>,
    plans: u32,
}

impl Translator {
    pub fn new(cwd: &Path) -> Self {
        Self::for_agent(cwd, true)
    }

    /// A translator for an agent; `cursor`: it is Cursor.
    pub fn for_agent(cwd: &Path, cursor: bool) -> Self {
        Self {
            cwd: cwd.to_path_buf(),
            cursor,
            streaming: None,
            messages: 0,
            tools: HashMap::new(),
            plans: 0,
        }
    }

    /// One `update` of a `session/update`.
    pub fn update(&mut self, update: &Value) -> Vec<Effect> {
        match update.get("sessionUpdate").and_then(Value::as_str) {
            Some("agent_message_chunk") => self.chunk(update, false),
            Some("agent_thought_chunk") => self.chunk(update, true),
            Some("tool_call") => self.tool_call(update),
            Some("tool_call_update") => self.tool_call_update(update),
            Some("plan") => self.plan(update.get("entries")),
            _ => Vec::new(),
        }
    }

    /// The text streaming now shows whole (a tool call, the turn's end).
    pub fn close(&mut self) -> Vec<Effect> {
        let Some(done) = self.streaming.take() else {
            return Vec::new();
        };
        let mut out = vec![stream(StreamEvent::BlockStop { index: 0 })];
        if !done.text.trim().is_empty() {
            out.push(assistant(
                &done.id,
                if done.thinking {
                    Block::Thinking(done.text)
                } else {
                    Block::Text(done.text)
                },
            ));
        }
        out
    }

    fn chunk(&mut self, update: &Value, thinking: bool) -> Vec<Effect> {
        let Some(content) = update.get("content") else {
            return Vec::new();
        };
        if content.get("type").and_then(Value::as_str) != Some("text") {
            return Vec::new();
        }
        let piece = text(content, "text");
        if piece.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        if self
            .streaming
            .as_ref()
            .is_some_and(|streaming| streaming.thinking != thinking)
        {
            out.extend(self.close());
        }
        if self.streaming.is_none() {
            // Ids of our own: an agent may keep one message id across the
            // tool calls that split its text.
            self.messages += 1;
            let id = format!("acp-message-{}", self.messages);
            out.push(stream(StreamEvent::MessageStart { id: id.clone() }));
            out.push(stream(StreamEvent::BlockStart {
                index: 0,
                block: if thinking {
                    Block::Thinking(String::new())
                } else {
                    Block::Text(String::new())
                },
            }));
            self.streaming = Some(Streaming {
                id,
                thinking,
                text: String::new(),
            });
        }
        if let Some(streaming) = &mut self.streaming {
            streaming.text.push_str(&piece);
        }
        out.push(stream(if thinking {
            StreamEvent::ThinkingDelta {
                index: 0,
                text: piece,
            }
        } else {
            StreamEvent::TextDelta {
                index: 0,
                text: piece,
            }
        }));
        out
    }

    fn tool_call(&mut self, update: &Value) -> Vec<Effect> {
        let id = text(update, "toolCallId");
        if id.is_empty() {
            return Vec::new();
        }
        if self.tools.contains_key(&id) {
            return self.tool_call_update(update);
        }
        let mut out = self.close();
        let mut call = update.clone();
        if let Some(object) = call.as_object_mut() {
            object.remove("sessionUpdate");
        }
        let (name, input, _) = describe_for(&call, &self.cwd, self.cursor);
        out.push(tool_use(&id, &name, input.clone()));
        self.tools.insert(
            id.clone(),
            Tool {
                call,
                name,
                input,
                finished: false,
            },
        );
        out.extend(self.finish_if_done(&id));
        out
    }

    fn tool_call_update(&mut self, update: &Value) -> Vec<Effect> {
        let id = text(update, "toolCallId");
        if id.is_empty() {
            return Vec::new();
        }
        let Some(tool) = self.tools.get_mut(&id) else {
            // An update for a call never announced: the call, now.
            let mut announced = update.clone();
            announced["sessionUpdate"] = json!("tool_call");
            return self.tool_call(&announced);
        };
        let mut out = Vec::new();
        if let (Some(call), Some(fields)) = (tool.call.as_object_mut(), update.as_object()) {
            for (key, value) in fields {
                if key != "sessionUpdate" && !value.is_null() {
                    call.insert(key.clone(), value.clone());
                }
            }
        }
        let (name, input, _) = describe_for(&tool.call, &self.cwd, self.cursor);
        if name != tool.name {
            // "Read File" became "Read notes.txt": the tool it is.
            tool.name = name.clone();
            tool.input = input.clone();
            out.push(Effect::Retool(id.clone(), name, input));
        } else if input != tool.input {
            tool.input = input.clone();
            out.push(Effect::Revise(id.clone(), input));
        }
        out.extend(self.finish_if_done(&id));
        out
    }

    /// The call's result, once its status says it ended.
    fn finish_if_done(&mut self, id: &str) -> Vec<Effect> {
        let Some(tool) = self.tools.get_mut(id) else {
            return Vec::new();
        };
        let status = text(&tool.call, "status");
        if tool.finished || !matches!(status.as_str(), "completed" | "failed") {
            return Vec::new();
        }
        tool.finished = true;
        let (name, _, created) = describe_for(&tool.call, &self.cwd, self.cursor);
        // A command that ran but failed is a failure too.
        let exit = tool
            .call
            .get("rawOutput")
            .and_then(|raw| raw.get("exitCode"))
            .and_then(Value::as_i64);
        vec![tool_result(
            id,
            output(&tool.call),
            status == "failed" || exit.is_some_and(|code| code != 0),
            structured(&name, &tool.call, created),
        )]
    }

    /// The agent's plan (each update the whole of it): a step of its own, as
    /// Claude Code's `TodoWrite` is.
    pub fn plan(&mut self, entries: Option<&Value>) -> Vec<Effect> {
        let todos: Vec<Value> = entries
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|entry| !text(entry, "content").is_empty())
            .map(|entry| {
                json!({
                    "content": text(entry, "content"),
                    "status": match text(entry, "status").as_str() {
                        "in_progress" => "in_progress",
                        "completed" => "completed",
                        _ => "pending",
                    },
                })
            })
            .collect();
        if todos.is_empty() {
            return Vec::new();
        }
        let mut out = self.close();
        self.plans += 1;
        let id = format!("acp-plan-{}", self.plans);
        out.push(tool_use(&id, "TodoWrite", json!({ "todos": todos })));
        out.push(tool_result(&id, String::new(), false, None));
        out
    }

    /// The tool a permission request is about, as the thread shows it: the
    /// call already shown, or the request's own account of it.
    pub fn requested(&self, tool_call: &Value) -> (String, Value) {
        let id = text(tool_call, "toolCallId");
        let mut call = self
            .tools
            .get(&id)
            .map(|tool| tool.call.clone())
            .unwrap_or_else(|| json!({}));
        if let (Some(call), Some(fields)) = (call.as_object_mut(), tool_call.as_object()) {
            for (key, value) in fields {
                if !value.is_null() {
                    call.insert(key.clone(), value.clone());
                }
            }
        }
        let (name, input, _) = describe_for(&call, &self.cwd, self.cursor);
        (name, input)
    }
}

/// What the person said, as a recorded session replays it: its text, with
/// the `@path` references it ends with as attachments.
fn user_message(said: &str, cwd: &Path) -> Effect {
    let (said, attachments) = attachment::take_mentions(said, cwd);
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

/// A fork cursor an agent named (`cursor_update` with `capabilities.fork`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Cursor {
    pub id: String,
    /// It is just before a message of the person's (`user_message`, `before`).
    pub before_message: bool,
    /// It is just after a message of the person's (`user_message`, `after`).
    pub after_message: bool,
    /// The entity it is anchored to (`messageId`).
    pub message: Option<String>,
}

/// The fork cursor of a `session/update`, if it is one a fork can start from: a cursor
/// without `capabilities.fork` is not.
pub(crate) fn fork_cursor(update: &Value) -> Option<Cursor> {
    if update.get("sessionUpdate").and_then(Value::as_str) != Some("cursor_update") {
        return None;
    }
    let forks = update
        .get("capabilities")
        .and_then(|capabilities| capabilities.get("fork"))
        .is_some_and(Value::is_object);
    let id = text(update, "cursorId");
    if !forks || id.is_empty() {
        return None;
    }
    let anchor = update.get("anchor");
    let of = |key: &str| {
        anchor
            .and_then(|anchor| anchor.get(key))
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    let on_message = of("type") == "user_message";
    Some(Cursor {
        id,
        before_message: on_message && of("position") == "before",
        after_message: on_message && of("position") == "after",
        message: Some(of("messageId"))
            .filter(|message| !message.is_empty())
            .map(str::to_string),
    })
}

/// A recorded session, as `session/load` replays it (its `session/update`s
/// in order), as the effects that rebuild it: the person's messages, and the
/// agent's as a live turn tells them.
pub(crate) fn recorded(updates: &[Value], cwd: &Path) -> Vec<Effect> {
    let mut translator = Translator::new(cwd);
    let mut out = Vec::new();
    // A message of the person's may come in several chunks.
    let mut said: Option<String> = None;
    for update in updates {
        if update.get("sessionUpdate").and_then(Value::as_str) == Some("user_message_chunk") {
            let piece = update
                .get("content")
                .filter(|content| content.get("type").and_then(Value::as_str) == Some("text"))
                .map(|content| text(content, "text"))
                .unwrap_or_default();
            if said.is_none() {
                out.extend(translator.close());
            }
            said.get_or_insert_with(String::new).push_str(&piece);
            continue;
        }
        if let Some(said) = said.take() {
            out.push(user_message(&said, cwd));
        }
        // A fork cursor of the replay, where it comes in it: just before the person's next message,
        // or after what was said so far.
        if let Some(cursor) = fork_cursor(update) {
            out.push(Effect::Point {
                at: cursor.id,
                before_message: cursor.before_message,
            });
            continue;
        }
        out.extend(translator.update(update));
    }
    if let Some(said) = said {
        out.push(user_message(&said, cwd));
    }
    out.extend(translator.close());
    out
}

/// What a message is sent as (`session/prompt`'s `prompt`): its text with the
/// files and folders referenced as `@path`, and the pictures inline when the
/// agent takes them (else referenced too).
pub(crate) fn prompt(
    said: &str,
    attachments: &[Attachment],
    cwd: &Path,
    images: bool,
) -> Vec<Value> {
    let (text, pictures) = if images {
        attachment::compose(said, attachments, cwd, true)
    } else {
        let mentions: Vec<String> = attachments.iter().map(|a| a.mention(cwd)).collect();
        let mut text = said.trim_end().to_string();
        if !mentions.is_empty() {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(&mentions.join(" "));
        }
        (text, Vec::new())
    };
    let mut blocks = Vec::new();
    if !text.is_empty() {
        blocks.push(json!({ "type": "text", "text": text }));
    }
    for picture in pictures {
        blocks.push(json!({
            "type": "image",
            "mimeType": picture.media_type,
            "data": picture.base64,
        }));
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_chat::{apply, step};
    use crate::thread::{EntryKind, Thread};
    use crate::tools;
    use std::time::Instant;

    fn update(json: &str) -> Value {
        serde_json::from_str(json).unwrap()
    }

    /// The project the agent works in: an absolute folder on the system the
    /// tests run on (`/proj` is relative to the current drive on Windows).
    fn proj() -> &'static Path {
        Path::new(if cfg!(windows) { r"C:\proj" } else { "/proj" })
    }

    /// The path `parts` name below [`proj`], as this system writes it.
    fn in_proj(parts: &[&str]) -> String {
        let mut path = proj().to_path_buf();
        path.extend(parts);
        path.display().to_string()
    }

    #[test]
    fn a_tool_call_s_path_is_made_absolute() {
        let cwd = Path::new(if cfg!(windows) { r"C:\p" } else { "/p" });
        let below = |parts: &[&str]| {
            let mut path = cwd.to_path_buf();
            path.extend(parts);
            path.display().to_string()
        };
        assert_eq!(absolute("src/a.rs", cwd), below(&["src", "a.rs"]));
        assert_eq!(absolute("./src/a.rs", cwd), below(&["src", "a.rs"]));
        // A file address that is not this machine's absolute path is read as
        // the path it spells; `%20` is a space.
        assert_eq!(
            absolute("file://src/my%20notes.md", cwd),
            below(&["src", "my notes.md"])
        );
        assert_eq!(absolute("", cwd), "");
        // The absolute forms of the system this runs on.
        #[cfg(unix)]
        {
            assert_eq!(absolute("/q/a.rs", cwd), "/q/a.rs");
            assert_eq!(absolute("file:///q/my%20notes.md", cwd), "/q/my notes.md");
            assert_eq!(absolute("file://localhost/q/a.rs", cwd), "/q/a.rs");
        }
        #[cfg(windows)]
        {
            assert_eq!(absolute(r"C:\q\a.rs", cwd), r"C:\q\a.rs");
            assert_eq!(
                absolute("file:///C:/q/my%20notes.md", cwd),
                r"C:\q\my notes.md"
            );
            assert_eq!(absolute("file:///c%3A/q/a.rs", cwd), r"C:\q\a.rs");
        }
    }

    #[test]
    fn a_patch_keeps_three_lines_around_each_change() {
        let old = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n";
        let new = "a\nb\nc\nd\nE\nf\ng\nh\ni\nj\nk\n";
        let hunks = patch(old, new);
        assert_eq!(hunks.len(), 1, "close changes share a hunk: {hunks:?}");
        assert_eq!(hunks[0]["oldStart"], 2);
        assert_eq!(hunks[0]["newStart"], 2);
        assert_eq!(
            hunks[0]["lines"],
            json!([
                " b", " c", " d", "-e", "+E", " f", " g", " h", " i", " j", "+k"
            ])
        );
        assert_eq!(hunks[0]["oldLines"], 9);
        assert_eq!(hunks[0]["newLines"], 10);
        // Far apart: two hunks.
        let long: String = (1..=30).map(|n| format!("{n}\n")).collect();
        let changed: String = (1..=30)
            .map(|n| match n {
                2 => "two\n".to_string(),
                28 => "twenty-eight\n".to_string(),
                n => format!("{n}\n"),
            })
            .collect();
        let hunks = patch(&long, &changed);
        assert_eq!(hunks.len(), 2);
        assert_eq!(hunks[1]["oldStart"], 25);
        assert!(patch("same\n", "same\n").is_empty());
        // A new file from nothing.
        assert_eq!(patch("", "x\n")[0]["lines"], json!(["+x"]));
    }

    /// Gives a turn the updates of `rows` (their kind and what stands beside it) one by one:
    /// after each its last entry is what the row says. Returns the turn, ended.
    fn walk(rows: &[(&str, &str, &str)]) -> Thread {
        let mut thread = Thread::new();
        let mut translator = Translator::new(proj());
        thread.push_user("go", Vec::new(), Instant::now());
        for (kind, fields, shown) in rows {
            let json = format!(r#"{{"sessionUpdate":"{kind}",{fields}}}"#);
            let effects = translator.update(&update(&json));
            apply(&mut thread, effects);
            let last = match &thread.entries().last().unwrap().kind {
                EntryKind::Thinking { text, .. } => format!("thought: {text}"),
                EntryKind::Text { text, .. } => format!("said: {text}"),
                EntryKind::Tool(tool) => step(tool, proj()),
                other => format!("{other:?}"),
            };
            assert_eq!(last, *shown, "{json}");
        }
        let effects = translator.close();
        apply(&mut thread, effects);
        thread
    }

    /// A turn's updates become its entries: chunks join, a call goes from running to its
    /// result, and the plan is a to-do list.
    #[test]
    #[rustfmt::skip]
    fn a_turns_updates_become_its_steps() {
        let turn = walk(&[
            ("agent_thought_chunk", r#""content":{"type":"text","text":"Let me "}"#, "thought: Let me "),
            ("agent_thought_chunk", r#""content":{"type":"text","text":"look."}"#, "thought: Let me look."),
            ("agent_message_chunk", r#""content":{"type":"text","text":"It is "}"#, "said: It is "),
            ("agent_message_chunk", r#""content":{"type":"text","text":"fine."}"#, "said: It is fine."),
            ("tool_call", r#""toolCallId":"e1","title":"Edit lib.rs","kind":"edit","status":"pending","locations":[{"path":"lib.rs"}]"#, "Edit Running | Editing lib.rs"),
            ("tool_call_update", r#""toolCallId":"e1","status":"in_progress","content":[{"type":"diff","path":"lib.rs","oldText":"x\ny\n","newText":"x\nz\n"}]"#, "Edit Running | Editing lib.rs | +1 −1 |  x/-y/+z"),
            ("tool_call_update", r#""toolCallId":"e1","status":"completed""#, "Edit Done | Edited lib.rs | +1 −1 |  x/-y/+z"),
            ("tool_call", r#""toolCallId":"c1","title":"`cargo build`","kind":"execute","status":"in_progress""#, "Bash Running | Running cargo build | $ cargo build > "),
            ("tool_call_update", r#""toolCallId":"c1","status":"failed","content":[{"type":"content","content":{"type":"text","text":"error[E0425]: not found"}}]"#, "Bash Failed | Failed to run cargo build | $ cargo build > error[E0425]: not found"),
            ("tool_call", r#""toolCallId":"s1","title":"Switching to plan mode","kind":"switch_mode","status":"completed""#, "AgentStep Done | Switching to plan mode"),
            ("plan", r#""entries":[{"content":"Read the code","priority":"high","status":"completed"},{"content":"Fix it","priority":"high","status":"in_progress"}]"#, "TodoWrite Done | Updated the to-do list | 1/2 done | Read the code (Done)/Fix it (InProgress)"),
        ]);
        assert_eq!(turn.entries().len(), 7, "the person's message, and nothing twice: {:?}", turn.entries());
    }

    #[test]
    fn tool_calls_take_the_chat_s_tools() {
        let cwd = proj();
        let call = |json: &str| describe_for(&update(json), cwd, true);
        let (name, input, _) = call(
            r#"{"toolCallId":"1","title":"Terminal","kind":"execute","rawInput":{"command":"cargo test","description":"Run the tests"}}"#,
        );
        assert_eq!(name, "Bash");
        assert_eq!(
            input,
            json!({"command": "cargo test", "description": "Run the tests"})
        );
        // The command from the title when the input does not say.
        let (name, input, _) = call(r#"{"toolCallId":"1","title":"`ls -la`","kind":"execute"}"#);
        assert_eq!(
            (name.as_str(), &input),
            ("Bash", &json!({"command": "ls -la"}))
        );
        let (name, input, _) = call(
            r#"{"toolCallId":"2","title":"Read main.rs","kind":"read","locations":[{"path":"src/main.rs","line":40}]}"#,
        );
        assert_eq!(name, "Read");
        assert_eq!(
            input,
            json!({"file_path": in_proj(&["src", "main.rs"]), "offset": 40})
        );
        let (name, input, created) = call(
            r#"{"toolCallId":"3","title":"Create a.txt","kind":"edit","content":[{"type":"diff","path":"/proj/a.txt","newText":"hello\n"}]}"#,
        );
        assert_eq!(name, "Write");
        assert_eq!(input["content"], "hello\n");
        assert_eq!(created, Some(json!({"type": "create"})));
        let (name, input, _) = call(
            r#"{"toolCallId":"4","title":"Edit lib.rs","kind":"edit","content":[{"type":"diff","path":"/proj/lib.rs","oldText":"a\nb\n","newText":"a\nc\n"}]}"#,
        );
        assert_eq!(name, "Edit");
        assert_eq!(input["patch"][0]["lines"], json!([" a", "-b", "+c"]));
        let (name, input, _) = call(
            r#"{"toolCallId":"5","title":"Search","kind":"search","rawInput":{"pattern":"fn main","path":"src"}}"#,
        );
        assert_eq!(name, "Grep");
        assert_eq!(
            input,
            json!({"pattern": "fn main", "path": in_proj(&["src"])})
        );
        let (name, input, _) = call(
            r#"{"toolCallId":"6","title":"Fetch","kind":"fetch","rawInput":{"url":"https://example.com/x"}}"#,
        );
        assert_eq!(
            (name.as_str(), &input["url"]),
            ("WebFetch", &json!("https://example.com/x"))
        );
        // Anything else reads as the agent titled it.
        let (name, input, _) = call(
            r#"{"toolCallId":"7","title":"Thinking about the layout","kind":"think","rawInput":{"depth":2}}"#,
        );
        assert_eq!(name, AGENT_STEP);
        assert_eq!(input["title"], "Thinking about the layout");
        assert_eq!(input["input"], json!({"depth": 2}));
    }

    /// The shapes Cursor's CLI (2026.11.22) sends: a call named first ("Read
    /// File", "Find", "Terminal", "Edit File") and told in its next update,
    /// paths relative to the project, outputs as raw objects, a whole file as
    /// the diff's old and new text, and a new file as a diff from /dev/null.
    #[test]
    #[rustfmt::skip]
    fn cursor_s_own_shapes() {
        let turn = walk(&[
            ("tool_call", r#""toolCallId":"call-1\nfc_1","title":"Read File","kind":"read","status":"pending","rawInput":{}"#, "AgentStep Running | Read File"),
            ("tool_call_update", r#""toolCallId":"call-1\nfc_1","title":"Read notes.txt","rawInput":{"path":"notes.txt"},"locations":[{"path":"notes.txt"}]"#, "Read Running | Reading notes.txt"),
            ("tool_call_update", r#""toolCallId":"call-1\nfc_1","status":"completed","rawOutput":{"content":"one apple\n"}"#, "Read Done | Read notes.txt"),
            ("tool_call", r#""toolCallId":"f1","title":"Find","kind":"search","status":"pending","rawInput":{}"#, "AgentStep Running | Find"),
            ("tool_call_update", r#""toolCallId":"f1","title":"Find `**/notes.txt`","rawInput":{"pattern":"**/notes.txt"}"#, "Glob Running | Finding files matching **/notes.txt"),
            ("tool_call_update", r#""toolCallId":"f1","status":"completed","rawOutput":{"totalFiles":1,"truncated":false}"#, "Glob Done | Found files matching **/notes.txt | 1 file"),
            ("tool_call", r#""toolCallId":"t1","title":"Terminal","kind":"execute","status":"pending","rawInput":{}"#, "AgentStep Running | Terminal"),
            ("tool_call_update", r#""toolCallId":"t1","title":"`wc -l notes.txt`","rawInput":{"command":"wc -l notes.txt"}"#, "Bash Running | Running wc -l notes.txt | $ wc -l notes.txt > "),
            ("tool_call_update", r#""toolCallId":"t1","status":"completed","rawOutput":{"exitCode":0,"stdout":"       1 notes.txt\n","stderr":""}"#, "Bash Done | Ran wc -l notes.txt | $ wc -l notes.txt >        1 notes.txt"),
            ("tool_call", r#""toolCallId":"t2","title":"`false`","kind":"execute","status":"pending","rawInput":{"command":"false"}"#, "Bash Running | Running false | $ false > "),
            ("tool_call_update", r#""toolCallId":"t2","status":"completed","rawOutput":{"exitCode":1,"stdout":"","stderr":""}"#, "Bash Failed | Failed to run false | $ false > "),
            ("tool_call", r#""toolCallId":"e1","title":"Edit File","kind":"edit","status":"pending","rawInput":{}"#, "AgentStep Running | Edit File"),
            ("tool_call_update", r#""toolCallId":"e1","title":"Edit `main.rs`","rawInput":{"path":"main.rs"},"locations":[{"path":"main.rs"}]"#, "Edit Running | Editing main.rs"),
            ("tool_call_update", r#""toolCallId":"e1","status":"completed","content":[{"type":"diff","path":"main.rs","oldText":"fn main() {\n    println!(\"hello\");\n}\n","newText":"fn main() {\n    println!(\"hello, world\");\n}\n"}]"#, r#"Edit Done | Edited main.rs | +1 −1 |  fn main() {/-    println!("hello");/+    println!("hello, world");/ }"#),
            ("tool_call", r#""toolCallId":"e2","title":"Edit File","kind":"edit","status":"pending","rawInput":{}"#, "AgentStep Running | Edit File"),
            ("tool_call_update", r#""toolCallId":"e2","title":"Edit `notes.md`","rawInput":{"path":"notes.md"},"locations":[{"path":"notes.md"}]"#, "Edit Running | Editing notes.md"),
            ("tool_call_update", r#""toolCallId":"e2","status":"completed","content":[{"type":"diff","path":"notes.md","oldText":"-- /dev/null","newText":"++ b/notes.md\ndone"}]"#, "Write Done | Created notes.md | +1 −0 | +done"),
        ]);
        let read = turn.tool("call-1\nfc_1").unwrap();
        assert_eq!(read.input["file_path"], in_proj(&["notes.txt"]));
        let edited = tools::describe(turn.tool("e1").unwrap(), None);
        assert_eq!(edited.lines, Some((1, 3)));
    }

    #[test]
    fn a_prompt_with_attachments() {
        let dir = glint_platform::temp::run_dir("glint-acp-prompt");
        std::fs::create_dir_all(&dir).unwrap();
        let picture = dir.join("shot.png");
        // A one-pixel PNG.
        std::fs::write(
            &picture,
            [
                0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44,
                0x52, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89,
            ],
        )
        .unwrap();
        let attachments = vec![
            Attachment {
                path: dir.join("src/lib.rs"),
                kind: crate::attachment::AttachmentKind::File,
            },
            Attachment {
                path: picture,
                kind: crate::attachment::AttachmentKind::Image,
            },
        ];
        // References are written with this system's separator.
        let sep = std::path::MAIN_SEPARATOR;
        let with = prompt("Look", &attachments, &dir, true);
        assert_eq!(with[0]["text"], format!("Look\n\n@src{sep}lib.rs"));
        assert_eq!(with[1]["type"], "image");
        assert_eq!(with[1]["mimeType"], "image/png");
        let without = prompt("Look", &attachments, &dir, false);
        assert_eq!(without.len(), 1);
        assert_eq!(
            without[0]["text"],
            format!("Look\n\n@src{sep}lib.rs @shot.png")
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
