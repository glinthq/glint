//! Claude Code's stream-json wire protocol (`claude -p --input-format stream-json
//! --output-format stream-json --verbose --include-partial-messages
//! --permission-prompt-tool stdio`): one JSON object per line in each direction.
//!
//! Parsing is lenient on purpose: the CLI adds fields and message types with
//! every release, so unknown fields are ignored and unknown types become
//! [`Incoming::Other`] instead of errors.

use glint_platform::error::Shared;
use glint_platform::num::saturate;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::attachment::{Attachment, Image};
use crate::goal::GoalLine;
use crate::workflow::{TaskEnded, WorkflowProgress, WorkflowStarted, WorkflowState};

/// A message from the CLI.
#[derive(Clone, Debug, PartialEq)]
pub enum Incoming {
    /// `system`/`init`: the session started (once per process).
    Init(Init),
    /// `system`/`status`: `"compacting"`, `"requesting"`, or none; and the
    /// permission mode when it changed.
    Status {
        status: Option<String>,
        permission_mode: Option<String>,
    },
    /// `system`/`api_retry`: a request failed and is being retried.
    ApiRetry {
        attempt: u32,
        max_retries: u32,
        error: String,
        status: Option<u16>,
    },
    /// `system`/`compact_boundary`: the context was compacted.
    Compacted(Compaction),
    /// `rate_limit_event` (Claude Code) or `account/rateLimits/*` (Codex): one of the plan's
    /// windows.
    RateLimit(crate::usage::Window),
    /// How full the chat's context is, when the agent reports it apart from its messages (Codex's
    /// `thread/tokenUsage/updated`).
    ContextUsed(crate::usage::ContextFill),
    /// A complete assistant content block (the CLI emits one message per block).
    Assistant(AssistantMessage),
    /// Tool results (and replayed or synthetic user text).
    User(UserMessage),
    /// An `assistant` line that is the answer of Claude Code's own `/goal`, or a `user` one that
    /// says the goal is not reached yet.
    Goal(GoalLine),
    /// A raw API streaming event (`--include-partial-messages`).
    Stream {
        event: StreamEvent,
        parent_tool_use_id: Option<String>,
    },
    /// The turn ended.
    Result(TurnResult),
    /// The CLI asks the host something (tool permission).
    ControlRequest {
        request_id: String,
        request: ControlRequest,
    },
    /// The CLI answers a control request the host sent.
    ControlResponse {
        request_id: String,
        result: Result<Value, Refusal>,
    },
    /// `system`/`control_request_progress`: how a request the host sent goes on, before its answer.
    /// Claude Code tells it of a side question only.
    ControlProgress {
        request_id: String,
        /// The model's API failed and is asked again (`api_retry`), not `started`.
        retrying: bool,
    },
    /// The CLI withdrew a control request (the permission prompt is moot).
    ControlCancel { request_id: String },
    /// `command_lifecycle`: what became of a message the host sent, named by the uuid it
    /// was sent with: `queued` when the CLI read it, `started` when it went into a turn
    /// (its own, or the one running), `completed` after that turn's result.
    Lifecycle { message: String, state: String },
    /// `system`/`commands_changed`: the slash commands changed, and so may have what Claude Code's
    /// settings allow.
    CommandsChanged,
    /// `system`/`task_started` of a workflow.
    WorkflowStarted(WorkflowStarted),
    /// `system`/`task_progress` with a workflow's phases and agents; the call it names is the
    /// `Workflow` one that started it.
    WorkflowProgress {
        tool_use_id: String,
        progress: WorkflowProgress,
    },
    /// `system`/`task_notification`: a background task ended.
    TaskEnded(TaskEnded),
    /// A subagent began as a task of its own, in the background or in the turn.
    AgentStarted { task_id: String },
    /// `system`/`background_tasks_changed`: the subagents that work in the background now, by
    /// their tasks. The whole list each time, so an end that was not told is not missed.
    BackgroundAgents(Vec<String>),
    /// Anything else (hook events, other tasks' progress, prompt suggestions, …).
    Other(Value),
}

/// What a `compact_boundary` says of a compaction (`compact_metadata`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compaction {
    /// `"auto"` (the context was full) or `"manual"` (`/compact`); `None` when not said.
    pub trigger: Option<String>,
    /// The tokens the context held before it.
    pub pre_tokens: Option<u64>,
}

/// `system`/`init`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Init {
    pub session_id: String,
    pub cwd: String,
    pub model: String,
    pub permission_mode: String,
    pub version: String,
    pub tools: Vec<String>,
    pub slash_commands: Vec<String>,
    /// Its MCP servers and their states (`[{name, status}]`), as
    /// [`crate::mcp::status::claude_code`] reads them; `null` when it lists none.
    pub mcp_servers: Value,
}

/// One block of an assistant message.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Text(String),
    Thinking(String),
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    /// A block type this version doesn't know.
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AssistantMessage {
    /// The API message id, shared by every block of one response.
    pub id: String,
    pub blocks: Vec<Block>,
    /// Set on messages from a subagent: the `Task` tool call that runs it.
    pub parent_tool_use_id: Option<String>,
    /// `"authentication_failed"`, `"rate_limit"`, … on synthetic error messages.
    pub error: Option<String>,
    /// What the request that wrote it held (`usage`: input, cache read and cache creation tokens):
    /// how full the context was. `None` when not said.
    pub context_tokens: Option<u64>,
}

/// One block of a user message.
#[derive(Clone, Debug, PartialEq)]
pub enum UserBlock {
    Text(String),
    ToolResult {
        tool_use_id: String,
        /// The text of the result (image parts are counted, not kept).
        text: String,
        images: usize,
        is_error: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct UserMessage {
    pub blocks: Vec<UserBlock>,
    /// The tool's structured output (`structuredPatch` of an edit, `stdout` and
    /// `stderr` of a command, …), when the CLI attaches one.
    pub tool_use_result: Option<Value>,
    pub parent_tool_use_id: Option<String>,
    /// An echo of a message the host sent, or the output of a local command.
    pub is_replay: bool,
    pub is_synthetic: bool,
    /// What went with a person's recorded message, as the host found it when
    /// loading a transcript (never set by the stream).
    pub attachments: Vec<Attachment>,
    /// The summary a compaction left (`isCompactSummary`), not a person's message.
    pub is_compact_summary: bool,
}

/// The API's streaming events, as far as a transcript needs them.
#[derive(Clone, Debug, PartialEq)]
pub enum StreamEvent {
    MessageStart {
        id: String,
    },
    BlockStart {
        index: usize,
        block: Block,
    },
    TextDelta {
        index: usize,
        text: String,
    },
    ThinkingDelta {
        index: usize,
        text: String,
    },
    /// A piece of a tool call's JSON input.
    InputDelta {
        index: usize,
        json: String,
    },
    BlockStop {
        index: usize,
    },
    MessageStop,
    Other,
}

/// `result`: how a turn ended.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TurnResult {
    /// `"success"`, `"error_during_execution"` (also after an interrupt),
    /// `"error_max_turns"`, …
    pub subtype: String,
    /// True for failures even when `subtype` is `"success"` (an API error).
    pub is_error: bool,
    /// The final text, or the error text.
    pub text: String,
    pub duration_ms: u64,
    pub cost_usd: f64,
    pub num_turns: u32,
    pub api_error_status: Option<u16>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// Fast mode after the turn: `"on"`, `"off"`, or `"cooldown"` (paused
    /// after a rate limit); none when the CLI does not say.
    pub fast_mode_state: Option<String>,
    /// The uuids of the messages the turn answered (`user_message_uuids`): two or more
    /// when a message came while it ran and joined it; none when the CLI does not say.
    pub answered: Vec<String>,
    /// What began the turn, when it was not a message (`origin.kind`):
    /// `"task-notification"` for one Claude Code started by itself after a background task.
    pub origin: Option<String>,
    /// The command of Claude Code's own the turn was, with no request to the model
    /// (`local_command`): `"goal"`.
    pub local_command: Option<String>,
    /// The model's context window (`modelUsage[<model>].contextWindow`, the largest named); `None`
    /// when not said.
    pub context_window: Option<u64>,
}

/// What the CLI asks the host.
#[derive(Clone, Debug, PartialEq)]
pub enum ControlRequest {
    /// May this tool run? Sent only when no rule or mode already decided.
    CanUseTool(PermissionRequest),
    /// An MCP server asks the person something (MCP elicitation).
    Elicitation(crate::mcp::question::McpQuestion),
    Other(Value),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PermissionRequest {
    pub tool_name: String,
    pub input: Value,
    pub tool_use_id: Option<String>,
    /// What the CLI's own prompt would show ("Claude wants to …").
    pub title: Option<String>,
    pub description: Option<String>,
    /// Rules the CLI offers to add ("always allow …"), passed back verbatim as
    /// `updatedPermissions` when the user picks one.
    pub suggestions: Vec<Value>,
    /// The background or sub agent that asks; `None`: the chat's own agent. A workflow's agents ask
    /// on after the turn that started them ended.
    pub agent_id: Option<String>,
}

fn string(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn opt_string(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn strings(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn uint(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn block(value: &Value) -> Block {
    match value.get("type").and_then(Value::as_str) {
        Some("text") => Block::Text(string(value, "text")),
        Some("thinking") => Block::Thinking(string(value, "thinking")),
        Some("tool_use") | Some("server_tool_use") => Block::ToolUse {
            id: string(value, "id"),
            name: string(value, "name"),
            input: value.get("input").cloned().unwrap_or(Value::Null),
        },
        _ => Block::Other,
    }
}

/// The text of a `tool_result`'s content (a string, or text and image parts).
fn result_content(content: Option<&Value>) -> (String, usize) {
    match content {
        Some(Value::String(text)) => (text.clone(), 0),
        Some(Value::Array(parts)) => {
            let mut text = String::new();
            let mut images = 0;
            for part in parts {
                match part.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if !text.is_empty() {
                            text.push('\n');
                        }
                        text.push_str(part.get("text").and_then(Value::as_str).unwrap_or(""));
                    }
                    Some("image") => images += 1,
                    _ => {}
                }
            }
            (text, images)
        }
        _ => (String::new(), 0),
    }
}

fn user_blocks(content: Option<&Value>) -> Vec<UserBlock> {
    match content {
        Some(Value::String(text)) => vec![UserBlock::Text(text.clone())],
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| match part.get("type").and_then(Value::as_str) {
                Some("text") => Some(UserBlock::Text(string(part, "text"))),
                Some("tool_result") => {
                    let (text, images) = result_content(part.get("content"));
                    Some(UserBlock::ToolResult {
                        tool_use_id: string(part, "tool_use_id"),
                        text,
                        images,
                        is_error: part
                            .get("is_error")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    })
                }
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// An assistant message object (`{"id", "content": [...]}`), as the stream
/// and the transcript files both carry it.
pub(crate) fn assistant_message(
    message: &Value,
    parent_tool_use_id: Option<String>,
    error: Option<String>,
) -> AssistantMessage {
    AssistantMessage {
        id: string(message, "id"),
        blocks: message
            .get("content")
            .and_then(Value::as_array)
            .map(|blocks| blocks.iter().map(block).collect())
            .unwrap_or_default(),
        parent_tool_use_id,
        error,
        context_tokens: message.get("usage").filter(|u| u.is_object()).map(|usage| {
            uint(usage, "input_tokens")
                + uint(usage, "cache_read_input_tokens")
                + uint(usage, "cache_creation_input_tokens")
        }),
    }
}

/// A user message object, with the structured tool result beside it.
pub(crate) fn user_message(
    message: &Value,
    tool_use_result: Option<Value>,
    parent_tool_use_id: Option<String>,
    is_replay: bool,
    is_synthetic: bool,
) -> UserMessage {
    UserMessage {
        blocks: user_blocks(message.get("content")),
        tool_use_result: tool_use_result.filter(|v| !v.is_null()),
        parent_tool_use_id,
        is_replay,
        is_synthetic,
        attachments: Vec::new(),
        is_compact_summary: false,
    }
}

fn stream_event(event: &Value) -> StreamEvent {
    let index = saturate(uint(event, "index"));
    match event.get("type").and_then(Value::as_str) {
        Some("message_start") => StreamEvent::MessageStart {
            id: event
                .get("message")
                .map(|m| string(m, "id"))
                .unwrap_or_default(),
        },
        Some("content_block_start") => StreamEvent::BlockStart {
            index,
            block: event
                .get("content_block")
                .map(block)
                .unwrap_or(Block::Other),
        },
        Some("content_block_delta") => {
            let delta = event.get("delta").cloned().unwrap_or(Value::Null);
            match delta.get("type").and_then(Value::as_str) {
                Some("text_delta") => StreamEvent::TextDelta {
                    index,
                    text: string(&delta, "text"),
                },
                Some("thinking_delta") => StreamEvent::ThinkingDelta {
                    index,
                    text: string(&delta, "thinking"),
                },
                Some("input_json_delta") => StreamEvent::InputDelta {
                    index,
                    json: string(&delta, "partial_json"),
                },
                _ => StreamEvent::Other,
            }
        }
        Some("content_block_stop") => StreamEvent::BlockStop { index },
        Some("message_stop") => StreamEvent::MessageStop,
        _ => StreamEvent::Other,
    }
}

fn control_request(request: &Value) -> ControlRequest {
    match request.get("subtype").and_then(Value::as_str) {
        Some("can_use_tool") => ControlRequest::CanUseTool(PermissionRequest {
            tool_name: string(request, "tool_name"),
            input: request.get("input").cloned().unwrap_or(Value::Null),
            tool_use_id: opt_string(request, "tool_use_id"),
            title: opt_string(request, "title"),
            description: opt_string(request, "description"),
            suggestions: request
                .get("permission_suggestions")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            agent_id: opt_string(request, "agent_id"),
        }),
        Some("elicitation") => ControlRequest::Elicitation(crate::mcp::question::McpQuestion::new(
            String::new(),
            &string(request, "mcp_server_name"),
            &string(request, "message"),
            request.get("mode").and_then(Value::as_str),
            request.get("url").and_then(Value::as_str),
            request.get("requested_schema"),
            Some(&strings(request, "property_order"))
                .filter(|order| !order.is_empty())
                .map(Vec::as_slice),
        )),
        _ => ControlRequest::Other(request.clone()),
    }
}

/// An agent refused a request.
#[derive(Clone, Debug, Default, PartialEq, Eq, thiserror::Error)]
#[error("{text}")]
pub struct Refusal {
    /// Why, in the agent's own words.
    pub text: String,
    /// Claude Code's name for the reason (`error_code`), when it gives one.
    pub code: Option<String>,
}

impl Refusal {
    /// A refusal that says `text`.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            code: None,
        }
    }

    /// Whether Claude Code does not know the request at all: it is older than the request, or
    /// newer than its end.
    pub fn is_unsupported(&self) -> bool {
        self.code.as_deref() == Some("unsupported_request")
    }
}

/// The answer to [`Control::SideQuestion`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SideAnswer {
    /// What it says (Markdown).
    pub text: String,
    /// Claude Code wrote it itself, not the model: why there is no answer.
    pub synthetic: bool,
}

impl SideAnswer {
    /// Reads the `response` of the request's answer.
    pub fn read(answer: &Value) -> Self {
        Self {
            text: string(answer, "response"),
            synthetic: answer.get("synthetic").and_then(Value::as_bool) == Some(true),
        }
    }
}

/// Why a line an agent printed is not a message; such a line is skipped.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LineError {
    #[error("{0}")]
    Json(#[source] Shared<serde_json::Error>),
    #[error("not a JSON object")]
    NotAnObject,
}

impl From<serde_json::Error> for LineError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error.into())
    }
}

/// Parses one stdout line. `Err` only for lines that are not JSON objects.
pub fn parse(line: &str) -> Result<Incoming, LineError> {
    let value: Value = serde_json::from_str(line)?;
    if !value.is_object() {
        return Err(LineError::NotAnObject);
    }
    let parent = opt_string(&value, "parent_tool_use_id");
    let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
    let subtype = value.get("subtype").and_then(Value::as_str).unwrap_or("");
    Ok(match (kind, subtype) {
        ("system", "init") => Incoming::Init(Init {
            session_id: string(&value, "session_id"),
            cwd: string(&value, "cwd"),
            model: string(&value, "model"),
            permission_mode: string(&value, "permissionMode"),
            version: string(&value, "claude_code_version"),
            tools: strings(&value, "tools"),
            slash_commands: strings(&value, "slash_commands"),
            mcp_servers: value.get("mcp_servers").cloned().unwrap_or(Value::Null),
        }),
        ("system", "status") => Incoming::Status {
            status: opt_string(&value, "status"),
            permission_mode: opt_string(&value, "permissionMode"),
        },
        ("system", "api_retry") => Incoming::ApiRetry {
            attempt: saturate(uint(&value, "attempt")),
            max_retries: saturate(uint(&value, "max_retries")),
            error: string(&value, "error"),
            status: value
                .get("error_status")
                .and_then(Value::as_u64)
                .and_then(|status| u16::try_from(status).ok()),
        },
        ("system", "compact_boundary") => {
            let metadata = value.get("compact_metadata").unwrap_or(&Value::Null);
            Incoming::Compacted(Compaction {
                trigger: opt_string(metadata, "trigger"),
                pre_tokens: metadata.get("pre_tokens").and_then(Value::as_u64),
            })
        }
        ("system", "commands_changed") => Incoming::CommandsChanged,
        ("system", "control_request_progress") => Incoming::ControlProgress {
            request_id: string(&value, "request_id"),
            retrying: string(&value, "status") == "api_retry",
        },
        ("system", "task_started")
            if value.get("task_type").and_then(Value::as_str) == Some("local_workflow") =>
        {
            Incoming::WorkflowStarted(WorkflowStarted {
                task_id: string(&value, "task_id"),
                tool_use_id: string(&value, "tool_use_id"),
                name: opt_string(&value, "workflow_name"),
                description: opt_string(&value, "description"),
            })
        }
        ("system", "task_started")
            if value.get("task_type").and_then(Value::as_str) == Some("local_agent") =>
        {
            Incoming::AgentStarted {
                task_id: string(&value, "task_id"),
            }
        }
        ("system", "background_tasks_changed") => {
            let tasks = value.get("tasks").and_then(Value::as_array);
            Incoming::BackgroundAgents(
                tasks
                    .into_iter()
                    .flatten()
                    .filter(|task| {
                        task.get("task_type").and_then(Value::as_str) == Some("local_agent")
                    })
                    .map(|task| string(task, "task_id"))
                    .collect(),
            )
        }
        ("system", "task_progress") => match WorkflowProgress::read(&value) {
            Some(progress) => Incoming::WorkflowProgress {
                tool_use_id: string(&value, "tool_use_id"),
                progress,
            },
            None => Incoming::Other(value),
        },
        ("system", "task_notification") => {
            let state = WorkflowState::from_status(&string(&value, "status"));
            Incoming::TaskEnded(TaskEnded {
                task_id: string(&value, "task_id"),
                tool_use_id: string(&value, "tool_use_id"),
                state,
                summary: opt_string(&value, "summary"),
                result: None,
                duration: value
                    .get("usage")
                    .and_then(|usage| usage.get("duration_ms"))
                    .and_then(Value::as_u64)
                    .map(std::time::Duration::from_millis),
                progress: WorkflowProgress::read(&value),
                // A `reason` names a task a resumed Claude Code found without its end.
                goes_on: state != WorkflowState::Stopped && value.get("reason").is_none(),
            })
        }
        ("rate_limit_event", _) => {
            match crate::usage::claude_window(&value, std::time::SystemTime::now()) {
                Some(window) => Incoming::RateLimit(window),
                None => Incoming::Other(value),
            }
        }
        ("assistant", _) => {
            let main = parent.is_none();
            let message = assistant_message(
                value.get("message").unwrap_or(&Value::Null),
                parent,
                opt_string(&value, "error"),
            );
            // Its own answers are marked: the same words of the model's are a reply.
            let ran = value.pointer("/local_command_run/command");
            match message.blocks.as_slice() {
                [Block::Text(text)] if main && ran.and_then(Value::as_str) == Some("goal") => {
                    GoalLine::answered(text)
                        .map_or(Incoming::Assistant(message.clone()), Incoming::Goal)
                }
                _ => Incoming::Assistant(message),
            }
        }
        ("user", _) if value.get("goal_not_met").and_then(Value::as_bool) == Some(true) => {
            let blocks = user_blocks(value.pointer("/message/content"));
            let text = blocks.into_iter().find_map(|block| match block {
                UserBlock::Text(text) => Some(text),
                UserBlock::ToolResult { .. } => None,
            });
            Incoming::Goal(GoalLine::not_yet(&text.unwrap_or_default()))
        }
        ("user", _) => Incoming::User(UserMessage {
            is_compact_summary: value.get("isCompactSummary").and_then(Value::as_bool)
                == Some(true),
            ..user_message(
                value.get("message").unwrap_or(&Value::Null),
                value.get("tool_use_result").cloned(),
                parent,
                value.get("isReplay").and_then(Value::as_bool) == Some(true),
                value.get("isSynthetic").and_then(Value::as_bool) == Some(true),
            )
        }),
        ("stream_event", _) => Incoming::Stream {
            event: stream_event(value.get("event").unwrap_or(&Value::Null)),
            parent_tool_use_id: parent,
        },
        ("result", _) => {
            let usage = value.get("usage").cloned().unwrap_or(Value::Null);
            let errors = strings(&value, "errors").join("\n");
            let text = string(&value, "result");
            Incoming::Result(TurnResult {
                subtype: subtype.to_string(),
                is_error: value.get("is_error").and_then(Value::as_bool) == Some(true)
                    || subtype != "success",
                text: if text.is_empty() { errors } else { text },
                duration_ms: uint(&value, "duration_ms"),
                cost_usd: value
                    .get("total_cost_usd")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
                num_turns: saturate(uint(&value, "num_turns")),
                api_error_status: value
                    .get("api_error_status")
                    .and_then(Value::as_u64)
                    .and_then(|status| u16::try_from(status).ok()),
                input_tokens: uint(&usage, "input_tokens")
                    + uint(&usage, "cache_read_input_tokens")
                    + uint(&usage, "cache_creation_input_tokens"),
                output_tokens: uint(&usage, "output_tokens"),
                fast_mode_state: value
                    .get("fast_mode_state")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                origin: value
                    .get("origin")
                    .and_then(|origin| opt_string(origin, "kind")),
                local_command: opt_string(&value, "local_command"),
                context_window: value.get("modelUsage").and_then(Value::as_object).and_then(
                    |models| {
                        models
                            .values()
                            .filter_map(|model| model.get("contextWindow").and_then(Value::as_u64))
                            .filter(|window| *window > 0)
                            .max()
                    },
                ),
                answered: {
                    let all = strings(&value, "user_message_uuids");
                    if all.is_empty() {
                        opt_string(&value, "user_message_uuid")
                            .into_iter()
                            .collect()
                    } else {
                        all
                    }
                },
            })
        }
        ("command_lifecycle", _) if !string(&value, "command_uuid").is_empty() => {
            Incoming::Lifecycle {
                message: string(&value, "command_uuid"),
                state: string(&value, "state"),
            }
        }
        ("control_request", _) => {
            let request_id = string(&value, "request_id");
            let mut request = control_request(value.get("request").unwrap_or(&Value::Null));
            if let ControlRequest::Elicitation(question) = &mut request {
                question.request_id = request_id.clone();
            }
            Incoming::ControlRequest {
                request_id,
                request,
            }
        }
        ("control_response", _) => {
            let response = value.get("response").cloned().unwrap_or(Value::Null);
            let result = if response.get("subtype").and_then(Value::as_str) == Some("error") {
                Err(Refusal {
                    text: string(&response, "error"),
                    code: opt_string(&response, "error_code"),
                })
            } else {
                Ok(response.get("response").cloned().unwrap_or(Value::Null))
            };
            Incoming::ControlResponse {
                request_id: string(&response, "request_id"),
                result,
            }
        }
        ("control_cancel_request", _) => Incoming::ControlCancel {
            request_id: string(&value, "request_id"),
        },
        _ => Incoming::Other(value),
    })
}

/// The tool name of an ACP agent's step that is none of the tools above: it
/// reads as the agent titled it (`{"title", "kind", "input"}`; see
/// [`crate::acp`]).
pub const AGENT_STEP: &str = "AgentStep";

/// A user turn, as one stdin line (without the newline), named `uuid`: the CLI's queue
/// and the result of the turn that answers it name it so ([`Incoming::Lifecycle`],
/// [`TurnResult::answered`]).
pub fn user_line(text: &str, images: &[Image], uuid: &str) -> String {
    let content = if images.is_empty() {
        json!(text)
    } else {
        // The API rejects an empty text block: pictures alone go alone.
        let mut parts = Vec::new();
        if !text.is_empty() {
            parts.push(json!({"type": "text", "text": text}));
        }
        parts.extend(images.iter().map(|image| {
            json!({
                "type": "image",
                "source": {"type": "base64", "media_type": image.media_type, "data": image.base64},
            })
        }));
        Value::Array(parts)
    };
    json!({
        "type": "user",
        "message": {"role": "user", "content": content},
        "parent_tool_use_id": null,
        "uuid": uuid,
    })
    .to_string()
}

/// A new name for a message the host sends: a random UUID (version 4), the form Claude
/// Code gives its own messages.
pub fn message_uuid() -> String {
    use ring::rand::SecureRandom as _;
    let mut bytes = [0u8; 16];
    if ring::rand::SystemRandom::new().fill(&mut bytes).is_err() {
        // No randomness from the system (it does not happen in practice): the time and
        // a count still name each message of this run apart.
        static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nanos: u64 = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| saturate(since.as_nanos()));
        let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        bytes[..8].copy_from_slice(&nanos.to_le_bytes());
        bytes[8..].copy_from_slice(&count.to_le_bytes());
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// What the host asks of the CLI.
#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    /// The handshake: answered with the slash commands, models and account.
    Initialize,
    /// Stops the current turn; the process and the session stay.
    Interrupt,
    /// `default`, `acceptEdits`, `plan`, `bypassPermissions`, …
    SetPermissionMode(String),
    /// A model alias or id; `default` resets.
    SetModel(String),
    /// Merges settings into the session's flag settings (`{"fastMode": true}`).
    ApplySettings(Value),
    /// Asks for the settings in effect, and what the model and the plan allow of them (`applied`).
    /// A Claude Code too old for it refuses.
    GetSettings,
    /// Stops the background task of this id; its `task_notification` says when it stopped.
    StopTask(String),
    /// Sets the servers Glint gives (`{name: config}`), replacing those it gave before;
    /// the person's own are not touched.
    McpSetServers(Value),
    /// Asks for every MCP server's state, error and tools.
    McpStatus,
    /// Starts the sign-in to an MCP server: answered with the page to open.
    McpAuthenticate(String),
    /// Forgets the sign-in to an MCP server.
    McpClearAuth(String),
    /// Puts the files Claude Code's tools changed back to how they were when the message `message`
    /// (its uuid) was sent, from Claude Code's own checkpoints; with `dry_run`, only says what that
    /// would change.
    RewindFiles { message: String, dry_run: bool },
    /// Asks about the chat beside it: answered with a [`SideAnswer`], also while a turn runs, and
    /// neither the question nor the answer is in the conversation.
    SideQuestion(String),
}

/// A control request, as one stdin line.
pub fn control_line(request_id: &str, control: &Control) -> String {
    let request = match control {
        Control::Initialize => {
            // Glint stops a workflow by itself (its block's Stop), so Esc is to stop the turn only:
            // without this an interrupt stops the running workflows too.
            json!({"subtype": "initialize", "hooks": null, "perTaskStopAffordance": true})
        }
        Control::Interrupt => json!({"subtype": "interrupt"}),
        Control::SetPermissionMode(mode) => {
            json!({"subtype": "set_permission_mode", "mode": mode})
        }
        Control::SetModel(model) => json!({"subtype": "set_model", "model": model}),
        Control::ApplySettings(settings) => {
            json!({"subtype": "apply_flag_settings", "settings": settings})
        }
        Control::GetSettings => json!({"subtype": "get_settings"}),
        Control::StopTask(task) => json!({"subtype": "stop_task", "task_id": task}),
        Control::McpSetServers(servers) => {
            json!({"subtype": "mcp_set_servers", "servers": servers})
        }
        Control::McpStatus => json!({"subtype": "mcp_status"}),
        Control::McpAuthenticate(server) => {
            json!({"subtype": "mcp_authenticate", "serverName": server})
        }
        Control::McpClearAuth(server) => json!({"subtype": "mcp_clear_auth", "serverName": server}),
        Control::RewindFiles { message, dry_run } => {
            json!({"subtype": "rewind_files", "user_message_id": message, "dry_run": dry_run})
        }
        Control::SideQuestion(question) => {
            json!({"subtype": "side_question", "question": question})
        }
    };
    json!({"type": "control_request", "request_id": request_id, "request": request}).to_string()
}

/// Withdraws a control request the host sent, as one stdin line: Claude Code gives up the work
/// where it can, and may still answer.
pub fn withdraw_line(request_id: &str) -> String {
    json!({"type": "control_cancel_request", "request_id": request_id}).to_string()
}

/// The answer to a control request the CLI sent other than a permission (an MCP server's
/// question: [`crate::mcp::question::Answer::to_value`]), as one stdin line.
pub fn answer_line(request_id: &str, response: &Value) -> String {
    json!({
        "type": "control_response",
        "response": {"subtype": "success", "request_id": request_id, "response": response},
    })
    .to_string()
}

/// The answer to a [`PermissionRequest`].
#[derive(Clone, Debug, PartialEq)]
pub enum Decision {
    Allow {
        /// The tool input to run with: the request's own, or an edited one
        /// (answers to `AskUserQuestion` go here).
        input: Value,
        /// Rules to remember, from the request's suggestions.
        permissions: Vec<Value>,
    },
    Deny {
        /// Told to the model.
        message: String,
        /// Also stop the turn.
        interrupt: bool,
    },
}

/// The answer to a permission request, as one stdin line.
pub fn decision_line(request_id: &str, decision: &Decision) -> String {
    let response = match decision {
        Decision::Allow { input, permissions } => {
            let mut response = json!({"behavior": "allow", "updatedInput": input});
            if !permissions.is_empty() {
                response["updatedPermissions"] = Value::Array(permissions.clone());
            }
            response
        }
        Decision::Deny { message, interrupt } => {
            let mut response = json!({"behavior": "deny", "message": message});
            if *interrupt {
                response["interrupt"] = json!(true);
            }
            response
        }
    };
    json!({
        "type": "control_response",
        "response": {"subtype": "success", "request_id": request_id, "response": response},
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `rate_limit_event` line is one of the plan's windows: its status, the share used and its
    /// reset, which came in milliseconds once.
    #[test]
    fn rate_limit_event_is_read() {
        use crate::usage::{LimitStatus, Source, WindowKind};
        use std::time::{Duration, UNIX_EPOCH};
        let resets_at = UNIX_EPOCH + Duration::from_secs(1_781_030_400);
        for (info, kind, status, used) in [
            (
                r#""status":"allowed_warning","resetsAt":1781030400,"rateLimitType":"seven_day_opus","utilization":0.83"#,
                WindowKind::WeeklyOpus,
                LimitStatus::Warning,
                Some(0.83),
            ),
            (
                r#""status":"rejected","resetsAt":1781030400000,"rateLimitType":"five_hour","utilization":1.0"#,
                WindowKind::FiveHour,
                LimitStatus::Rejected,
                Some(1.),
            ),
            (
                r#""status":"rejected","resetsAt":1781030400,"rateLimitType":"five_hour""#,
                WindowKind::FiveHour,
                LimitStatus::Rejected,
                None,
            ),
        ] {
            let line = format!(r#"{{"type":"rate_limit_event","rate_limit_info":{{{info}}}}}"#);
            let Ok(Incoming::RateLimit(window)) = parse(&line) else {
                panic!("{line}")
            };
            assert_eq!((&window.kind, window.status), (&kind, status), "{line}");
            assert_eq!(
                (window.used, window.resets_at),
                (used, Some(resets_at)),
                "{line}"
            );
            assert_eq!(window.source, Source::Chat, "{line}");
            assert_eq!(window.over(), status == LimitStatus::Rejected, "{line}");
        }
        // It names no window.
        let line = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed"}}"#;
        assert!(matches!(parse(line), Ok(Incoming::Other(_))));
    }

    /// What Claude Code writes, as Glint takes it. Every release adds fields, blocks and lines:
    /// those Glint does not know are passed over, and only a line that is no JSON object is an error.
    #[test]
    fn lines_of_claude_code_are_read() {
        let result = |result: TurnResult| Incoming::Result(result);
        let request_id = || "r1".to_string();
        let progress = |retrying| Incoming::ControlProgress {
            request_id: request_id(),
            retrying,
        };
        let answer = |result| Incoming::ControlResponse {
            request_id: request_id(),
            result,
        };
        for (line, read) in [
            (
                r#"{"type":"system","subtype":"init","cwd":"/p","session_id":"s1","tools":["Bash","Read"],"model":"claude-opus","permissionMode":"default","slash_commands":["compact"],"claude_code_version":"2.1.183","extra":1}"#,
                Incoming::Init(Init {
                    session_id: "s1".into(),
                    cwd: "/p".into(),
                    model: "claude-opus".into(),
                    permission_mode: "default".into(),
                    version: "2.1.183".into(),
                    tools: vec!["Bash".into(), "Read".into()],
                    slash_commands: vec!["compact".into()],
                    mcp_servers: Value::Null,
                }),
            ),
            (
                r#"{"type":"system","subtype":"status","status":null,"permissionMode":"acceptEdits"}"#,
                Incoming::Status {
                    status: None,
                    permission_mode: Some("acceptEdits".into()),
                },
            ),
            (
                r#"{"type":"system","subtype":"api_retry","attempt":2,"max_retries":10,"error_status":401,"error":"authentication_failed"}"#,
                Incoming::ApiRetry {
                    attempt: 2,
                    max_retries: 10,
                    error: "authentication_failed".into(),
                    status: Some(401),
                },
            ),
            (
                r#"{"type":"system","subtype":"compact_boundary"}"#,
                Incoming::Compacted(Compaction::default()),
            ),
            (
                r#"{"type":"assistant","parent_tool_use_id":"toolu_p","message":{"id":"msg_1","content":[{"type":"thinking","thinking":"hm"},{"type":"mystery"},{"type":"text","text":"Hi"}]}}"#,
                Incoming::Assistant(AssistantMessage {
                    id: "msg_1".into(),
                    blocks: vec![
                        Block::Thinking("hm".into()),
                        Block::Other,
                        Block::Text("Hi".into()),
                    ],
                    parent_tool_use_id: Some("toolu_p".into()),
                    error: None,
                    context_tokens: None,
                }),
            ),
            (
                r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_1","content":[{"type":"text","text":"a"},{"type":"image","source":{}},{"type":"text","text":"b"}],"is_error":true}]},"tool_use_result":{"stdout":"a"}}"#,
                Incoming::User(UserMessage {
                    blocks: vec![UserBlock::ToolResult {
                        tool_use_id: "toolu_1".into(),
                        text: "a\nb".into(),
                        images: 1,
                        is_error: true,
                    }],
                    tool_use_result: Some(json!({"stdout": "a"})),
                    parent_tool_use_id: None,
                    is_replay: false,
                    is_synthetic: false,
                    attachments: Vec::new(),
                    is_compact_summary: false,
                }),
            ),
            // A sign-in that failed still calls itself a success.
            (
                r#"{"type":"result","subtype":"success","is_error":true,"api_error_status":401,"duration_ms":2783,"num_turns":1,"result":"Failed to authenticate.","total_cost_usd":0}"#,
                result(TurnResult {
                    subtype: "success".into(),
                    is_error: true,
                    api_error_status: Some(401),
                    duration_ms: 2783,
                    num_turns: 1,
                    text: "Failed to authenticate.".into(),
                    ..TurnResult::default()
                }),
            ),
            // And a failure can say that it is no error.
            (
                r#"{"type":"result","subtype":"error_during_execution","is_error":false,"errors":["boom","again"],"usage":{"input_tokens":3,"cache_read_input_tokens":10,"output_tokens":4}}"#,
                result(TurnResult {
                    subtype: "error_during_execution".into(),
                    is_error: true,
                    text: "boom\nagain".into(),
                    input_tokens: 13,
                    output_tokens: 4,
                    ..TurnResult::default()
                }),
            ),
            // An older Claude Code names one message that the turn answered, a newer one all.
            (
                r#"{"type":"result","subtype":"success","user_message_uuid":"u-3"}"#,
                result(TurnResult {
                    subtype: "success".into(),
                    answered: vec!["u-3".into()],
                    ..TurnResult::default()
                }),
            ),
            (
                r#"{"type":"result","subtype":"success","user_message_uuid":"u-1","user_message_uuids":["u-1","u-2"]}"#,
                result(TurnResult {
                    subtype: "success".into(),
                    answered: vec!["u-1".into(), "u-2".into()],
                    ..TurnResult::default()
                }),
            ),
            (
                r#"{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"},"tool_use_id":"toolu_1","permission_suggestions":[{"type":"addRules"}]}}"#,
                Incoming::ControlRequest {
                    request_id: request_id(),
                    request: ControlRequest::CanUseTool(PermissionRequest {
                        tool_name: "Bash".into(),
                        input: json!({"command": "ls"}),
                        tool_use_id: Some("toolu_1".into()),
                        title: None,
                        description: None,
                        suggestions: vec![json!({"type": "addRules"})],
                        agent_id: None,
                    }),
                },
            ),
            // How a side question goes, and what comes back, as 2.1.358 sends it.
            (
                r#"{"type":"system","subtype":"control_request_progress","request_id":"r1","status":"started"}"#,
                progress(false),
            ),
            (
                r#"{"type":"system","subtype":"control_request_progress","request_id":"r1","status":"api_retry","attempt":1,"max_retries":10}"#,
                progress(true),
            ),
            (
                r#"{"type":"control_response","response":{"subtype":"success","request_id":"r1","response":{"response":"To fix it.","synthetic":false}}}"#,
                answer(Ok(json!({"response": "To fix it.", "synthetic": false}))),
            ),
            (
                r#"{"type":"control_response","response":{"subtype":"error","request_id":"r1","error":"Side question cancelled","error_code":"side_question_cancelled"}}"#,
                answer(Err(Refusal {
                    text: "Side question cancelled".into(),
                    code: Some("side_question_cancelled".into()),
                })),
            ),
            (
                r#"{"type":"prompt_suggestion","text":"x"}"#,
                Incoming::Other(json!({"type": "prompt_suggestion", "text": "x"})),
            ),
        ] {
            assert_eq!(parse(line), Ok(read), "{line}");
        }
        for broken in ["not json", "[1,2]"] {
            parse(broken).unwrap_err();
        }
    }

    /// What Glint writes to Claude Code, one JSON object a line.
    #[test]
    fn lines_to_claude_code_are_written() {
        let image = Image {
            media_type: "image/png".into(),
            base64: "AAAA".into(),
        };
        let picture = json!({
            "type": "image",
            "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"},
        });
        let user = |content: Value| {
            json!({
                "type": "user",
                "message": {"role": "user", "content": content},
                "parent_tool_use_id": null,
                "uuid": "u-1",
            })
        };
        let asked = |request: Value| json!({"type": "control_request", "request_id": "r1", "request": request});
        let answered = |response: Value| {
            json!({
                "type": "control_response",
                "response": {"subtype": "success", "request_id": "r1", "response": response},
            })
        };
        let settings = json!({"effortLevel": null, "ultracode": true});
        let build = json!({"command": "cargo build"});
        let allow = |permissions: Vec<Value>| Decision::Allow {
            input: build.clone(),
            permissions,
        };
        let deny = |interrupt: bool| Decision::Deny {
            message: "no".into(),
            interrupt,
        };
        for (line, written) in [
            (
                user_line("hello\nworld", &[], "u-1"),
                user(json!("hello\nworld")),
            ),
            (
                user_line("look", std::slice::from_ref(&image), "u-1"),
                user(json!([{"type": "text", "text": "look"}, picture])),
            ),
            // The API refuses an empty text.
            (user_line("", &[image], "u-1"), user(json!([picture]))),
            (
                control_line("r1", &Control::SetPermissionMode("plan".into())),
                asked(json!({"subtype": "set_permission_mode", "mode": "plan"})),
            ),
            // Without the flag Esc stops the running workflows too.
            (
                control_line("r1", &Control::Initialize),
                asked(
                    json!({"subtype": "initialize", "hooks": null, "perTaskStopAffordance": true}),
                ),
            ),
            (
                control_line("r1", &Control::GetSettings),
                asked(json!({"subtype": "get_settings"})),
            ),
            (
                control_line("r1", &Control::StopTask("w1".into())),
                asked(json!({"subtype": "stop_task", "task_id": "w1"})),
            ),
            (
                control_line("r1", &Control::ApplySettings(settings.clone())),
                asked(json!({"subtype": "apply_flag_settings", "settings": settings})),
            ),
            (
                control_line("r1", &Control::SideQuestion("Why \"a.rs\"?\nAnd b?".into())),
                asked(json!({"subtype": "side_question", "question": "Why \"a.rs\"?\nAnd b?"})),
            ),
            (
                withdraw_line("r1"),
                json!({"type": "control_cancel_request", "request_id": "r1"}),
            ),
            (
                decision_line("r1", &allow(vec![json!({"type": "addRules"})])),
                answered(json!({
                    "behavior": "allow",
                    "updatedInput": build,
                    "updatedPermissions": [{"type": "addRules"}],
                })),
            ),
            (
                decision_line("r1", &allow(Vec::new())),
                answered(json!({"behavior": "allow", "updatedInput": build})),
            ),
            (
                decision_line("r1", &deny(false)),
                answered(json!({"behavior": "deny", "message": "no"})),
            ),
            (
                decision_line("r1", &deny(true)),
                answered(json!({"behavior": "deny", "message": "no", "interrupt": true})),
            ),
        ] {
            assert_eq!(serde_json::from_str::<Value>(&line).unwrap(), written);
            assert!(!line.contains('\n'), "{line}");
        }
        // Each message has a name of its own, in the form of a random UUID, as Claude Code's own have.
        let uuids = [message_uuid(), message_uuid()];
        assert_ne!(uuids[0], uuids[1]);
        for uuid in uuids {
            let lengths: Vec<usize> = uuid.split('-').map(str::len).collect();
            assert_eq!(lengths, [8, 4, 4, 4, 12], "{uuid}");
            assert_eq!(uuid.as_bytes()[14], b'4', "version 4: {uuid}");
            let mut digits = uuid.chars().filter(|c| *c != '-');
            assert!(digits.all(|c| c.is_ascii_hexdigit()), "{uuid}");
        }
    }

    #[test]
    fn task_messages_and_settings() {
        use crate::ultracode::Applied;
        use crate::workflow::WorkflowAgentState;
        assert_eq!(
            parse(
                r#"{"type":"system","subtype":"task_started","task_id":"w1","run_id":"r","tool_use_id":"t1","description":"Say hello","task_type":"local_workflow","workflow_name":"greet","prompt":"export"}"#
            ),
            Ok(Incoming::WorkflowStarted(WorkflowStarted {
                task_id: "w1".into(),
                tool_use_id: "t1".into(),
                name: Some("greet".into()),
                description: Some("Say hello".into()),
            }))
        );
        // A subagent is a task of its own; another kind is nothing to the chat.
        assert!(matches!(
            parse(
                r#"{"type":"system","subtype":"task_started","task_id":"b1","tool_use_id":"t2","task_type":"local_agent"}"#
            ),
            Ok(Incoming::AgentStarted { task_id }) if task_id == "b1"
        ));
        assert!(matches!(
            parse(
                r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"b1","task_type":"local_agent"},{"task_id":"b2","task_type":"local_bash"}]}"#
            ),
            Ok(Incoming::BackgroundAgents(tasks)) if tasks == ["b1"]
        ));
        assert!(matches!(
            parse(
                r#"{"type":"system","subtype":"task_started","task_id":"b2","tool_use_id":"t3","task_type":"local_bash"}"#
            ),
            Ok(Incoming::Other(_))
        ));
        assert!(matches!(
            parse(
                r#"{"type":"system","subtype":"task_progress","task_id":"b1","tool_use_id":"t2","description":"Reading"}"#
            ),
            Ok(Incoming::Other(_))
        ));
        let Ok(Incoming::WorkflowProgress {
            tool_use_id,
            progress,
        }) = parse(
            r#"{"type":"system","subtype":"task_progress","task_id":"w1","tool_use_id":"t1","workflow_progress":[{"type":"workflow_phase","index":1,"title":"Greet"},{"type":"workflow_agent","index":1,"label":"one","phaseIndex":1,"model":"claude-haiku-5-5","state":"done","startedAt":10,"durationMs":1022,"resultPreview":"hello"},{"type":"workflow_agent","index":2,"label":"two","phaseIndex":1,"state":"error","startedAt":10,"error":"API Error: 400"},{"type":"workflow_agent","index":3,"label":"three","phaseIndex":1,"state":"start","startedAt":10},{"type":"workflow_agent","index":4,"label":"four","phaseIndex":1,"state":"start","queuedAt":10}]}"#,
        )
        else {
            panic!("no progress");
        };
        assert_eq!(tool_use_id, "t1");
        assert_eq!(progress.phases[0].title, "Greet");
        assert_eq!(
            progress
                .agents
                .iter()
                .map(|agent| (agent.label.as_str(), agent.state))
                .collect::<Vec<_>>(),
            [
                ("one", WorkflowAgentState::Done),
                ("two", WorkflowAgentState::Failed),
                ("three", WorkflowAgentState::Running),
                ("four", WorkflowAgentState::Waiting),
            ]
        );
        assert_eq!(progress.agents[0].result.as_deref(), Some("hello"));
        assert_eq!(progress.agents[1].error.as_deref(), Some("API Error: 400"));
        let ended = |line: &str| match parse(line) {
            Ok(Incoming::TaskEnded(ended)) => ended,
            other => panic!("{other:?}"),
        };
        let done = ended(
            r#"{"type":"system","subtype":"task_notification","task_id":"w1","tool_use_id":"t1","status":"completed","summary":"Done","usage":{"duration_ms":2060},"workflow_progress":[],"workflow_progress_omitted":12}"#,
        );
        assert_eq!(done.state, WorkflowState::Done);
        assert_eq!(done.summary.as_deref(), Some("Done"));
        assert_eq!(done.duration.map(|d| d.as_millis()), Some(2060));
        assert_eq!(done.progress.map(|progress| progress.omitted), Some(12));
        assert!(done.goes_on);
        let stopped = ended(
            r#"{"type":"system","subtype":"task_notification","task_id":"w1","tool_use_id":"t1","status":"stopped"}"#,
        );
        assert_eq!(
            (stopped.state, stopped.goes_on),
            (WorkflowState::Stopped, false)
        );
        let resumed = ended(
            r#"{"type":"system","subtype":"task_notification","task_id":"w1","tool_use_id":"t1","status":"failed","reason":"unfinished_at_resume"}"#,
        );
        assert!(!resumed.goes_on, "Claude Code starts no turn for it");
        assert_eq!(
            parse(r#"{"type":"system","subtype":"commands_changed","commands":[]}"#),
            Ok(Incoming::CommandsChanged)
        );
        let Ok(Incoming::ControlResponse {
            result: Ok(answer), ..
        }) = parse(
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"r","response":{"effective":{},"applied":{"model":"claude-opus-4-6","effort":"high","ultracode":false,"ultracodeRequested":true,"ultracodeAvailable":false}}}}"#,
        )
        else {
            panic!("no answer");
        };
        assert_eq!(
            Applied::read(&answer),
            Some(Applied {
                model: Some("claude-opus-4-6".into()),
                ultracode: false,
                requested: true,
                available: false,
            })
        );
    }
}
