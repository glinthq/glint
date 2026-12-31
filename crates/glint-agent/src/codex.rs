//! OpenAI Codex as a chat's agent: the installed `codex` CLI, run as
//! `codex app-server` and driven over JSON-RPC (one JSON object a line, the
//! protocol the Codex extensions use).
//!
//! - [`Client`]: one chat's server process — the handshake, the thread, turns,
//!   stopping, answering what the server asks.
//! - `items`: Codex's items (messages, reasoning, commands, file changes)
//!   told in the chat's terms.
//! - [`history`]: past threads of a project, listed and read back.
//!
//! The wire shapes were taken from the schema the CLI prints
//! (`codex app-server generate-json-schema`) and checked against live turns;
//! reading stays lenient, as the protocol grows with every release.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Instant;

use glint_platform::remote::LinkNote;
use serde_json::{Value, json};

use crate::auth::LoginEvent;
use crate::effect::Effect;
use crate::mcp::handover;
use crate::mcp::question::{Answer, McpQuestion};
use crate::mcp::status::{self, ServerStatus, State};
use crate::mcp::{McpServer, McpSignIn, McpSignInStep};
use crate::mode::PermissionMode;
use crate::models::ModelInfo;
use crate::process::{Launch, Process, ProcessEvent, ProgramError, Signal, find_codex};
use crate::protocol::{
    AssistantMessage, Block, Decision, Incoming, Init, LineError, PermissionRequest, Refusal,
    TurnResult,
};
use crate::thread::{Level, Thread};
use crate::tools::MORE_ACCESS;

pub(crate) mod commands;
pub mod history;
mod items;
mod run;
mod side;

use items::Translator;
use run::{Commands, GOAL_ID, Job, Told};
use side::SideThreads;

pub use commands::Command;
pub(crate) use side::SideEvent;

pub(crate) use items::input;

/// Notifications the chat has no use for (the server leaves them out).
const UNUSED_NOTIFICATIONS: &[&str] = &[
    "item/commandExecution/outputDelta",
    "item/fileChange/outputDelta",
    "remoteControl/status/changed",
    "turn/diff/updated",
];

/// The JSON-RPC id of `account/rateLimits/read`: a name, not a number, so the requests the
/// conversation numbers keep their numbers.
const RATE_LIMITS_ID: &str = "glint-rate-limits";

/// `thread/tokenUsage/updated`'s fill: the last request's total tokens and the model's window.
fn token_usage(params: &Value) -> Option<crate::usage::ContextFill> {
    let usage = params.get("tokenUsage")?;
    let tokens = usage.pointer("/last/totalTokens").and_then(Value::as_u64)?;
    Some(crate::usage::ContextFill {
        tokens,
        window: usage
            .get("modelContextWindow")
            .and_then(Value::as_u64)
            .filter(|window| *window > 0),
    })
}

/// Whether an `error` notification's error is the plan's limit (`codexErrorInfo`
/// `usageLimitExceeded`, a string or an object keyed by it).
fn is_usage_limit(error: &Value) -> bool {
    match error.get("codexErrorInfo") {
        Some(Value::String(info)) => info == "usageLimitExceeded",
        Some(Value::Object(info)) => info.contains_key("usageLimitExceeded"),
        _ => false,
    }
}

pub(crate) fn parse(line: &str) -> Result<Value, LineError> {
    Ok(serde_json::from_str(line)?)
}

/// `initialize`'s parameters: who is calling.
pub(crate) fn client_info() -> Value {
    json!({
        "clientInfo": {
            "name": "glint",
            "title": "Glint",
            "version": env!("CARGO_PKG_VERSION"),
        },
        "capabilities": {
            // `thread/settings/update` is one of those.
            "experimentalApi": true,
            "optOutNotificationMethods": UNUSED_NOTIFICATIONS,
        },
    })
}

/// When Codex asks before acting (`approvalPolicy`) and what its sandbox lets
/// it do unasked, for a mode:
///
/// - Ask: it reads freely; a change (an edit, a command that writes) is asked.
/// - Accept edits: it edits and runs commands inside the project; leaving it
///   (or the network) is asked.
/// - Plan: it reads, and nothing can be approved.
/// - Bypass: no sandbox, never asks.
fn approval(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Ask | PermissionMode::AcceptEdits | PermissionMode::Auto => "on-request",
        PermissionMode::Plan | PermissionMode::Bypass => "never",
    }
}

/// The sandbox of a mode, as `thread/start` names it.
fn sandbox(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Ask | PermissionMode::Plan => "read-only",
        // Codex has no auto mode: its own "Auto" is this one.
        PermissionMode::AcceptEdits | PermissionMode::Auto => "workspace-write",
        PermissionMode::Bypass => "danger-full-access",
    }
}

/// The sandbox of a mode, as `turn/start` takes it.
fn sandbox_policy(mode: PermissionMode) -> Value {
    match mode {
        PermissionMode::Ask | PermissionMode::Plan => json!({ "type": "readOnly" }),
        PermissionMode::AcceptEdits | PermissionMode::Auto => json!({ "type": "workspaceWrite" }),
        PermissionMode::Bypass => json!({ "type": "dangerFullAccess" }),
    }
}

fn task_policy(mode: PermissionMode, root: Option<&str>) -> Value {
    let mut policy = sandbox_policy(mode);
    if policy["type"] == "workspaceWrite"
        && let Some(root) = root
    {
        policy["writableRoots"] = json!([root]);
    }
    policy
}

/// A model of `model/list` for the menu.
fn model_info(model: &Value) -> Option<ModelInfo> {
    let field = |key: &str| {
        model
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let value = field("id");
    (!value.is_empty()).then(|| ModelInfo {
        name: match field("displayName") {
            name if name.is_empty() => value.clone(),
            name => name,
        },
        value,
        description: field("description"),
        effort_levels: model
            .get("supportedReasoningEfforts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|effort| effort.get("reasoningEffort").and_then(Value::as_str))
            .map(str::to_string)
            .collect(),
        ..ModelInfo::default()
    })
}

/// The models of a `model/list` answer: those the menu offers, every id the
/// account can use (hidden ones too), and the one Codex itself recommends.
pub(crate) fn listed_models(result: &Value) -> (Vec<ModelInfo>, Vec<String>, Option<String>) {
    let data = result
        .get("data")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let flag = |model: &Value, key: &str| model.get(key).and_then(Value::as_bool) == Some(true);
    let offered = data
        .iter()
        .filter(|model| !flag(model, "hidden"))
        .filter_map(model_info)
        .collect();
    let known = data
        .iter()
        .filter_map(|model| model.get("id").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    let recommended = data
        .iter()
        .find(|model| flag(model, "isDefault"))
        .and_then(|model| model.get("id").and_then(Value::as_str))
        .map(str::to_string);
    (offered, known, recommended)
}

/// What an error says, without its wrapping: the API's errors arrive as JSON
/// text (`{"error": {"message": "…"}}`).
fn error_text(message: &str) -> String {
    serde_json::from_str::<Value>(message)
        .ok()
        .and_then(|value| {
            let inner = value.get("error").unwrap_or(&value);
            inner
                .get("message")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| message.to_string())
}

/// How a chat's thread opens.
enum Open<'a> {
    /// `thread/start`: a new one.
    Start,
    /// `thread/resume` of a recorded one.
    Resume(&'a str),
    /// `thread/fork` of a recorded one, through this turn (`None`: all of it).
    Fork(&'a str, Option<&'a str>),
}

/// What a request of ours was for.
enum Request {
    Initialize,
    Models,
    Account,
    /// `thread/start` or `thread/resume`.
    Thread,
    Turn,
    /// `turn/steer`, with the input to send as a turn of its own if the
    /// running one no longer takes it.
    Steer(Value),
    Login,
    /// `mcpServerStatus/list`.
    McpStatus,
    /// `mcpServer/oauth/login`, for this server.
    McpLogin(String),
    /// `thread/settings/update` with these, and the command that waits for it.
    Settings(Told, Option<Job>),
    /// `thread/goal/get`, for `/goal`.
    Goal,
    /// `thread/goal/set` with a new goal, whose first turn the chat's turn is.
    SetGoal {
        began: bool,
    },
    /// `thread/goal/clear`, of a goal the chat knew.
    ClearGoal {
        known: bool,
    },
    /// The goal paused, or set going again, as the person asked.
    GoalStatus {
        resumes: bool,
    },
    /// The goal paused for a waiting message.
    HoldGoal,
    /// `config/read` for the side question of this number: the person's MCP servers.
    SideConfig(u64),
    /// `thread/fork` for the side question of this number.
    /// The second is how old the chat was then.
    SideFork(u64, u64),
    /// `turn/start` in this side thread, for the question of this number.
    SideTurn(u64, String),
    Other,
}

/// What the server asked and the person has yet to answer.
struct Ask {
    /// The JSON-RPC id to answer with.
    id: Value,
    kind: AskKind,
}

enum AskKind {
    /// A command (or a connection): `decline` is whether "no, go on" may be
    /// answered, or only "no, stop".
    Command {
        decline: bool,
    },
    FileChange,
    /// More access: what was asked for is what is granted.
    Access {
        requested: Value,
    },
    /// Questions, by their text (the chat answers by text, Codex by id).
    Questions {
        ids: Vec<(String, String)>,
    },
    /// An MCP server's question, answered with MCP's `ElicitResult`.
    Elicitation,
}

/// How a chat runs, as its session has it now.
pub(crate) struct Settings<'a> {
    pub cwd: &'a Path,
    pub mode: PermissionMode,
    /// `default`, or a model id.
    pub model: &'a str,
    pub effort: Option<&'a str>,
    /// A recorded thread to continue.
    pub resume: Option<&'a str>,
    /// The rollout file of that thread, when it was recorded under another account's `CODEX_HOME`:
    /// `thread/resume` names it by its `path`, so this account reads the same file.
    pub resume_path: Option<&'a Path>,
    /// A thread to fork instead, through this turn (`None`: all of it), when the chat went back or
    /// was forked.
    pub fork: Option<(&'a str, Option<&'a str>)>,
    /// The git worktree the chat works in: Codex is told, with Glint's other
    /// instructions.
    pub worktree: Option<&'a crate::worktree::ChatWorktree>,
    /// What a project's main chat, or a chat it started, is told besides: read as the thread is
    /// opened, and put after Glint's other instructions.
    pub told: Option<&'a crate::main_chat::Told>,
    /// The MCP servers the chat gives Codex, in the thread's `config`.
    pub mcp: &'a [McpServer],
}

/// A line for the server.
enum Line {
    Written(String),
    /// A request that opens the thread, with what the chat is told put after its
    /// `developerInstructions` as it is written: that reads files.
    Told(crate::main_chat::Told, Box<Value>),
}

/// One chat's `codex app-server`.
pub(crate) struct Client {
    /// It runs in a session of an ordinary chat on another machine: that chat says what its end
    /// means, from `end`.
    linked: bool,
    /// It runs on this machine.
    here: bool,
    /// What the link's helper said since it was last asked for.
    link: Vec<LinkNote>,
    /// The helper's exit code, and the end of what came on stderr; or why it did not start.
    end: Option<(Option<i32>, String)>,
    pub(crate) task_root: Option<String>,
    process: Process<Value>,
    /// The handshake is answered: requests go out as they are made.
    ready: bool,
    /// Lines held until then.
    backlog: Vec<Line>,
    next_id: u64,
    pending: HashMap<u64, Request>,
    thread_id: Option<String>,
    /// Where the server keeps the thread's rollout file, as it said when the thread opened.
    thread_path: Option<PathBuf>,
    /// A `thread/start` or `thread/resume` is on its way.
    opening: bool,
    /// A turn runs (from `turn/start` until the server says it ended).
    turn_active: bool,
    /// The turn that ended last: its `turn/completed` may come after another began.
    ended: Option<String>,
    /// The running turn's id, once the server gave it.
    turn: Option<String>,
    /// The turn failed, with this to say.
    turn_failed: Option<String>,
    /// The thread reported a system error.
    broken: bool,
    /// The person asked to stop a turn whose id is not known yet.
    stop_wanted: bool,
    /// Messages waiting for the thread, or for the running turn's id.
    queued: Vec<Value>,
    translator: Translator,
    /// Commands on their way, and the chat's goal.
    commands: Commands,
    /// The thread beside the chat's, for its side questions.
    side: SideThreads,
    /// The thread is one that was recorded: it may have a goal.
    reopened: bool,
    /// File changes waiting to be made, by item (a permission request names
    /// only the item).
    proposed: HashMap<String, Value>,
    asks: HashMap<String, Ask>,
    /// The models the menu offers.
    models: Option<Vec<ModelInfo>>,
    models_changed: bool,
    /// Every model id the account can use.
    known_models: Vec<String>,
    recommended_model: Option<String>,
    /// The model the thread was started with (the configured one).
    thread_model: Option<String>,
    provider: String,
    /// Whether an account is signed in, once the server said.
    signed_in: Option<bool>,
    /// Who is signed in, as `account/read` said it: the email, or "API key".
    account: Option<String>,
    /// The sign-in under way.
    login: Option<String>,
    login_wanted: bool,
    login_events: Vec<LoginEvent>,
    /// The chat's MCP servers changed since the thread took them: the next message
    /// resumes the thread with the new ones first.
    mcp_stale: bool,
    /// What Codex reported about each MCP server.
    mcp_statuses: Vec<ServerStatus>,
    /// The names of the MCP servers the thread was given.
    mcp_given: Vec<String>,
    /// A sign-in to an MCP server under way, or how the last one failed.
    mcp_sign_in: Option<McpSignIn>,
    /// Pages to open: an MCP server's sign-in.
    mcp_pages: Vec<String>,
}

impl Client {
    /// Starts the server for a chat in `cwd`; `program` is `glint.agent.codexPath` (empty: find
    /// `codex`). The handshake, the model list and the account go out at once. `profile` is the
    /// account it runs with: its folder is `CODEX_HOME` (`None`: the default profile). `remote` is
    /// another machine it runs on: `codex app-server` runs there over SSH, with the profile's
    /// folder of that machine.
    pub fn start_on(
        program: &str,
        cwd: &Path,
        profile: Option<&crate::Profile>,
        remote: Option<&crate::remote::Remote>,
        task_env: &[(String, String)],
        after: Option<JoinHandle<()>>,
        signal: Arc<Signal>,
    ) -> Self {
        let configured = program.to_string();
        let launch = match remote {
            Some(remote) => remote.launch(
                crate::Agent::Codex,
                vec!["app-server".into()],
                remote
                    .profile_env(profile)
                    .into_iter()
                    .chain(task_env.iter().cloned())
                    .collect(),
            ),
            None => Launch {
                program: Box::new(move || {
                    find_codex(&configured)
                        .ok_or_else(|| ProgramError::not_found(crate::Agent::Codex, &configured))
                }),
                args: vec!["app-server".into()],
                env: crate::profile::env(profile)
                    .into_iter()
                    .chain(task_env.iter().cloned())
                    .collect(),
                cwd: cwd.to_path_buf(),
                without_env: &[],
                // Codex's docs say it leaves the `.codex/` of a project Codex has not trusted out
                // by its own trust; not checked live, and Codex's trust is its own, not Glint's.
                untrusted_args: None,
                folder_args: None,
            },
        };
        // The helper of an ordinary chat's session ends that session itself, once Glint lets go.
        let linked = remote.is_some_and(|remote| remote.chat);
        let process = Process::launch(launch.after(after), parse, signal);
        let process = match linked {
            true => process.winding_up(),
            false => process,
        };
        let mut client = Self {
            linked,
            here: remote.is_none(),
            link: Vec::new(),
            end: None,
            task_root: task_env
                .iter()
                .find(|(k, _)| k == "GLINT_TASK")
                .map(|(_, v)| v.clone()),
            process,
            ready: false,
            backlog: Vec::new(),
            next_id: 0,
            pending: HashMap::new(),
            thread_id: None,
            thread_path: None,
            opening: false,
            turn_active: false,
            ended: None,
            turn: None,
            turn_failed: None,
            broken: false,
            stop_wanted: false,
            queued: Vec::new(),
            translator: Translator::default(),
            commands: Commands::default(),
            side: SideThreads::default(),
            reopened: false,
            proposed: HashMap::new(),
            asks: HashMap::new(),
            models: None,
            models_changed: false,
            known_models: Vec::new(),
            recommended_model: None,
            thread_model: None,
            provider: String::new(),
            signed_in: None,
            account: None,
            login: None,
            login_wanted: false,
            login_events: Vec::new(),
            mcp_stale: false,
            mcp_statuses: Vec::new(),
            mcp_given: Vec::new(),
            mcp_sign_in: None,
            mcp_pages: Vec::new(),
        };
        // The handshake goes first and alone; the rest waits for its answer.
        let id = client.new_id(Request::Initialize);
        client
            .process
            .send(json!({ "id": id, "method": "initialize", "params": client_info() }).to_string());
        client.request(
            Request::Models,
            "model/list",
            json!({ "includeHidden": true }),
        );
        client.request(Request::Account, "account/read", json!({}));
        // The plan's windows as they stand when the chat starts.
        client.line(
            json!({ "id": RATE_LIMITS_ID, "method": "account/rateLimits/read", "params": {} })
                .to_string(),
        );
        client
    }

    fn new_id(&mut self, request: Request) -> u64 {
        self.next_id += 1;
        self.pending.insert(self.next_id, request);
        self.next_id
    }

    fn line(&mut self, line: String) {
        self.put(Line::Written(line));
    }

    fn put(&mut self, line: Line) {
        if self.ready {
            self.write(line);
        } else {
            self.backlog.push(line);
        }
    }

    fn write(&self, line: Line) {
        match line {
            Line::Written(line) => self.process.send(line),
            Line::Told(told, message) => self.process.send_made(move || {
                let mut message = *message;
                let more = told.text();
                if let Value::String(instructions) = &mut message["params"]["developerInstructions"]
                    && !more.is_empty()
                {
                    instructions.push_str("\n\n");
                    instructions.push_str(&more);
                }
                message.to_string()
            }),
        }
    }

    fn request(&mut self, request: Request, method: &str, params: Value) {
        let id = self.new_id(request);
        self.line(json!({ "id": id, "method": method, "params": params }).to_string());
    }

    fn respond(&mut self, id: &Value, result: Value) {
        self.try_respond(id, result, None);
    }

    fn try_respond(
        &mut self,
        id: &Value,
        result: Value,
        report: Option<crate::process::Report>,
    ) -> bool {
        let line = json!({ "id": id, "result": result }).to_string();
        if self.ready {
            self.process.try_send(line, report)
        } else {
            self.line(line);
            true
        }
    }

    /// The models the menu offers, once listed.
    pub fn models(&self) -> Option<&[ModelInfo]> {
        self.models.as_deref()
    }

    /// Whether the models (or what the default stands for) changed since the
    /// last call.
    pub fn take_models_changed(&mut self) -> bool {
        std::mem::take(&mut self.models_changed)
    }

    /// The model the thread runs unless another is chosen: the configured
    /// one, or the recommended one where the account cannot use that.
    pub fn default_model(&self) -> Option<&str> {
        self.fallback_model()
            .or(self.thread_model.as_deref())
            .or(self.recommended_model.as_deref())
    }

    /// Whether an account is signed in (`None` until the server said).
    pub fn signed_in(&self) -> Option<bool> {
        self.signed_in
    }

    /// The recommended model, when the configured one is not among those the
    /// account can use (a ChatGPT plan without it, say): the turn would only
    /// fail.
    fn fallback_model(&self) -> Option<&str> {
        let configured = self.thread_model.as_deref()?;
        let usable = self.known_models.iter().any(|id| id == configured);
        (self.provider == "openai" && !self.known_models.is_empty() && !usable)
            .then_some(self.recommended_model.as_deref())
            .flatten()
    }

    /// The `model` a request names: the chosen one, else the fallback, else
    /// none (the configured one).
    fn model<'a>(&'a self, chosen: &'a str) -> Option<&'a str> {
        if !chosen.is_empty() && chosen != "default" {
            Some(chosen)
        } else {
            self.fallback_model()
        }
    }

    /// Sends a message (`turn/start`'s input): into the running turn, as a
    /// new turn, or — before the thread exists — once it does.
    pub fn send(&mut self, input: Value, settings: &Settings) {
        if !self.is_busy() {
            // A stop asked for a turn that never came is no stop of this one.
            self.stop_wanted = false;
        }
        self.queued.push(input);
        self.flush(settings);
    }

    /// The thread, once it is open; opens it otherwise. `idle`: no turn of it runs.
    fn opened(&mut self, idle: bool, settings: &Settings) -> Option<String> {
        if self.mcp_stale && idle && !self.opening {
            // The chat's MCP servers changed: the thread is resumed with the new ones
            // before the message goes (a whole new `config`, its history not shown again).
            self.mcp_stale = false;
            if let Some(thread) = self.thread_id.take() {
                self.opening = true;
                self.open_thread_as(settings, Some(&thread));
                return None;
            }
        }
        if self.thread_id.is_none() && !self.opening {
            self.opening = true;
            self.open_thread(settings);
        }
        self.thread_id.clone()
    }

    /// Forgets what the last turn left: another begins.
    fn fresh_turn(&mut self) {
        self.turn = None;
        self.turn_failed = None;
        self.broken = false;
        self.translator = Translator::default();
        self.commands.turn_begins();
        self.side.chat_moved();
    }

    fn flush(&mut self, settings: &Settings) {
        if self.queued.is_empty() {
            return;
        }
        let Some(thread) = self.opened(!self.turn_active, settings) else {
            return;
        };
        let input: Vec<Value> = self
            .queued
            .drain(..)
            .flat_map(|input| match input {
                Value::Array(items) => items,
                other => vec![other],
            })
            .collect();
        let input = Value::Array(input);
        if self.turn_active {
            match self.turn.clone() {
                // The running turn takes it between its steps.
                Some(turn) => self.request(
                    Request::Steer(input.clone()),
                    "turn/steer",
                    json!({ "threadId": thread, "expectedTurnId": turn, "input": input }),
                ),
                // Its id is on the way.
                None => self.queued.push(input),
            }
            return;
        }
        let mut params = json!({
            "threadId": thread,
            "input": input,
            "cwd": settings.cwd,
            "approvalPolicy": approval(settings.mode),
            "sandboxPolicy": task_policy(settings.mode,self.task_root.as_deref()),
            // Reasoning shows as its summary.
            "summary": "auto",
        });
        if let Some(model) = self.model(settings.model) {
            params["model"] = json!(model);
        }
        if let Some(effort) = settings.effort.filter(|effort| !effort.is_empty()) {
            params["effort"] = json!(effort);
        }
        self.fresh_turn();
        self.turn_active = true;
        self.commands.told = Some(Told::of(settings));
        self.request(Request::Turn, "turn/start", params);
    }

    fn open_thread(&mut self, settings: &Settings) {
        match settings.fork {
            Some(fork) => self.open(settings, Open::Fork(fork.0, fork.1)),
            None => self.open_thread_as(settings, settings.resume),
        }
    }

    /// `thread/start`, or `thread/resume` of `resume` (see [`Client::open`]).
    fn open_thread_as(&mut self, settings: &Settings, resume: Option<&str>) {
        match resume {
            Some(id) => self.open(settings, Open::Resume(id)),
            None => self.open(settings, Open::Start),
        }
    }

    /// Opens the chat's thread with its settings and its MCP servers: one `config` key per
    /// server (`"mcp_servers.<name>"`), which Codex adds to the person's own.
    fn open(&mut self, settings: &Settings, open: Open) {
        let mut params = json!({
            "cwd": settings.cwd,
            "approvalPolicy": approval(settings.mode),
            "sandbox": sandbox(settings.mode),
            // Files it mentions come as links the chat opens; and where it
            // works, when that is a worktree.
            "developerInstructions": crate::worktree::instructions(settings.worktree),
        });
        if !settings.model.is_empty() && settings.model != "default" {
            params["model"] = json!(settings.model);
        }
        let config = handover::codex_config(settings.mcp);
        if !config.is_empty() {
            params["config"] = Value::Object(config);
        }
        self.mcp_given = settings
            .mcp
            .iter()
            .filter(|server| server.transport != crate::mcp::Transport::Sse)
            .map(|server| server.name.clone())
            .collect();
        // A server of Glint's switched off since is not reported as connected.
        let given = &self.mcp_given;
        self.mcp_statuses
            .retain(|s| s.scope != status::Scope::Glint || given.contains(&s.name));
        // A thread that is open already keeps what it was last told.
        self.commands.told.get_or_insert_with(|| Told::of(settings));
        self.reopened = !matches!(open, Open::Start);
        let method = match open {
            Open::Resume(id) => {
                params["threadId"] = json!(id);
                if let Some(path) = settings.resume_path {
                    params["path"] = json!(path);
                }
                "thread/resume"
            }
            // A thread of its own with the conversation through that turn, the old one left as it
            // is.
            Open::Fork(id, last_turn) => {
                params["threadId"] = json!(id);
                if let Some(turn) = last_turn {
                    params["lastTurnId"] = json!(turn);
                }
                "thread/fork"
            }
            Open::Start => "thread/start",
        };
        let id = self.new_id(Request::Thread);
        let message = json!({ "id": id, "method": method, "params": params });
        self.put(match settings.told {
            Some(told) => Line::Told(told.clone(), Box::new(message)),
            None => Line::Written(message.to_string()),
        });
    }

    /// Where the server keeps the open thread's rollout file, once it said.
    pub fn thread_path(&self) -> Option<&Path> {
        self.thread_path.as_deref()
    }

    /// Whether a turn runs or is about to (a message waits for the thread).
    pub fn is_busy(&self) -> bool {
        self.turn_active || self.opening || !self.queued.is_empty()
    }

    /// Asks the running turn to stop (one that is still starting, as soon as
    /// it has). Returns whether there was one to ask.
    pub fn interrupt(&mut self) -> bool {
        let (Some(thread), Some(turn)) = (self.thread_id.clone(), self.turn.clone()) else {
            self.stop_wanted = self.is_busy();
            return self.stop_wanted;
        };
        self.stop_wanted = false;
        self.request(
            Request::Other,
            "turn/interrupt",
            json!({ "threadId": thread, "turnId": turn }),
        );
        true
    }

    /// The running turn has its id: what waited for it goes out.
    fn turn_known(&mut self, turn: &str, settings: &Settings) {
        self.turn_active = true;
        self.turn = Some(turn.to_string());
        self.commands.turn_known();
        if self.stop_wanted {
            self.interrupt();
        }
        self.flush(settings);
    }

    /// A message that waited for the turn before it starts a turn of its own.
    fn next_queued(&mut self, thread: &mut Thread, settings: &Settings, now: Instant) {
        if !self.turn_active && !self.queued.is_empty() && self.thread_id.is_some() {
            thread.begin_turn(now);
            self.flush(settings);
        }
    }

    /// The protocol still owns a question under this id, even if the
    /// visible thread has yet to process cancellation.
    pub(crate) fn can_answer_question(&self, id: &str) -> bool {
        self.ready
            && self
                .asks
                .get(id)
                .is_some_and(|ask| matches!(ask.kind, AskKind::Questions { .. }))
    }

    /// Answers what the server asked, if the process still takes messages.
    pub fn decide(&mut self, request_id: &str, decision: &Decision) -> bool {
        self.decide_with_receipt(request_id, decision, None)
    }

    pub(crate) fn finish_question_write(&mut self, id: &str) {
        self.asks.remove(id);
    }

    pub(crate) fn decide_with_receipt(
        &mut self,
        request_id: &str,
        decision: &Decision,
        report: Option<crate::process::Report>,
    ) -> bool {
        let Some(ask) = self.asks.remove(request_id) else {
            return false;
        };
        let result = match (&ask.kind, decision) {
            (
                AskKind::Command { .. } | AskKind::FileChange,
                Decision::Allow { permissions, .. },
            ) => {
                // "Always": the rule (or the session-wide yes) the request
                // itself offered.
                json!({ "decision": permissions.first().cloned().unwrap_or(json!("accept")) })
            }
            (AskKind::Command { decline }, Decision::Deny { interrupt, .. }) => {
                json!({ "decision": if *decline && !interrupt { "decline" } else { "cancel" } })
            }
            (AskKind::FileChange, Decision::Deny { interrupt, .. }) => {
                json!({ "decision": if *interrupt { "cancel" } else { "decline" } })
            }
            (AskKind::Access { requested }, Decision::Allow { permissions, .. }) => json!({
                "permissions": requested,
                "scope": if permissions.is_empty() { "turn" } else { "session" },
            }),
            (AskKind::Access { .. }, Decision::Deny { .. }) => {
                json!({ "permissions": {}, "scope": "turn" })
            }
            (AskKind::Questions { ids }, Decision::Allow { input, .. }) => {
                let answered = input.get("answers");
                let answers: serde_json::Map<String, Value> = ids
                    .iter()
                    .map(|(id, question)| {
                        let answer = answered
                            .and_then(|answers| answers.get(question))
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        (id.clone(), json!({ "answers": [answer] }))
                    })
                    .collect();
                json!({ "answers": answers })
            }
            (AskKind::Questions { .. }, Decision::Deny { .. }) => json!({ "answers": {} }),
            // Answered by `answer_mcp_question`.
            (AskKind::Elicitation, _) => json!({ "action": "cancel" }),
        };
        // Keep the question's protocol metadata for a retry until the
        // process confirms the write. The thread holds its ticket meanwhile.
        let held = report.is_some();
        let queued = self.try_respond(&ask.id, result, report);
        if !queued || held {
            self.asks.insert(request_id.to_owned(), ask);
            return queued;
        }
        true
    }

    /// Starts signing in with ChatGPT: the server answers with the page to
    /// open ([`LoginEvent::Url`]) and reports when the person is done.
    pub fn sign_in(&mut self) {
        if self.login_wanted {
            return;
        }
        self.login_wanted = true;
        self.request(
            Request::Login,
            "account/login/start",
            json!({ "type": "chatgpt" }),
        );
    }

    /// Signs in with an OpenAI API key instead of a ChatGPT account: Codex
    /// keeps it with its own credentials, Glint does not. The key goes to the
    /// server and nowhere else.
    pub fn sign_in_with_key(&mut self, key: &str) {
        self.login_wanted = true;
        self.request(
            Request::Login,
            "account/login/start",
            json!({ "type": "apiKey", "apiKey": key }),
        );
    }

    /// Who is signed in, once `account/read` answered: the email and the plan, or "API key" (for
    /// the Agent Profiles page).
    pub fn account(&self) -> Option<&str> {
        self.account.as_deref()
    }

    /// Signs this server's account out (`account/logout`): with a profile, only that profile's
    /// `CODEX_HOME` loses it.
    pub fn sign_out(&mut self) {
        self.request(Request::Other, "account/logout", json!({}));
        self.signed_in = Some(false);
        self.account = None;
    }

    /// Gives up on the sign-in under way.
    pub fn cancel_sign_in(&mut self) {
        self.login_wanted = false;
        if let Some(login) = self.login.take() {
            self.request(
                Request::Other,
                "account/login/cancel",
                json!({ "loginId": login }),
            );
        }
    }

    /// Sign-in news since the last call.
    pub fn take_login_events(&mut self) -> Vec<LoginEvent> {
        std::mem::take(&mut self.login_events)
    }

    /// The chat's MCP servers changed: the next message resumes the thread with them.
    pub fn mcp_changed(&mut self) {
        self.mcp_stale = true;
    }

    /// Asks Codex for every MCP server's state and tools (`mcpServerStatus/list`) in this
    /// chat's thread, once it has one.
    pub fn refresh_mcp(&mut self) {
        if let Some(thread) = self.thread_id.clone() {
            self.request(
                Request::McpStatus,
                "mcpServerStatus/list",
                json!({ "threadId": thread }),
            );
        }
    }

    /// What Codex reported about each MCP server.
    pub fn mcp_statuses(&self) -> &[ServerStatus] {
        &self.mcp_statuses
    }

    /// Asks Codex to sign in to the MCP server `server` (`mcpServer/oauth/login`, in this
    /// chat's thread, whose config holds Glint's servers). The page comes from
    /// [`Client::take_mcp_pages`]; `mcpServer/oauthLogin/completed` ends it.
    pub fn mcp_sign_in(&mut self, server: &str) {
        self.mcp_sign_in = Some(McpSignIn {
            server: server.to_owned(),
            step: McpSignInStep::Asking,
        });
        let mut params = json!({ "name": server });
        if let Some(thread) = &self.thread_id {
            params["threadId"] = json!(thread);
        }
        self.request(
            Request::McpLogin(server.to_owned()),
            "mcpServer/oauth/login",
            params,
        );
    }

    /// The sign-in to an MCP server under way, or how the last one failed.
    pub fn mcp_sign_in_state(&self) -> Option<&McpSignIn> {
        self.mcp_sign_in.as_ref()
    }

    /// Stops waiting for the sign-in under way.
    pub fn mcp_cancel_sign_in(&mut self) {
        self.mcp_sign_in = None;
    }

    /// Pages to open since the last call.
    pub fn take_mcp_pages(&mut self) -> Vec<String> {
        std::mem::take(&mut self.mcp_pages)
    }

    /// Answers an MCP server's question with MCP's `ElicitResult`.
    pub fn answer_mcp_question(&mut self, request_id: &str, answer: &Answer) {
        if let Some(ask) = self.asks.remove(request_id) {
            self.respond(&ask.id, answer.to_value());
        }
    }

    fn set_mcp_status(&mut self, server: ServerStatus) {
        let connected = server.state == State::Connected;
        match self.mcp_statuses.iter_mut().find(|s| s.name == server.name) {
            // A startup update carries no tools: the listed ones stay.
            Some(known) if server.tools.is_empty() => known.state = server.state,
            Some(known) => *known = server,
            None => self.mcp_statuses.push(server),
        }
        // A sign-in ends when its server reports connected.
        if connected
            && self.mcp_sign_in.as_ref().is_some_and(|sign_in| {
                self.mcp_statuses
                    .iter()
                    .any(|s| s.name == sign_in.server && s.state == State::Connected)
            })
        {
            self.mcp_sign_in = None;
        }
    }

    /// Lets go of the server, for whoever waits for its end.
    pub(crate) fn into_process(self) -> Process<Value> {
        self.process
    }

    /// What the link's helper said since the last call.
    pub(crate) fn take_link(&mut self) -> Vec<LinkNote> {
        std::mem::take(&mut self.link)
    }

    /// How the helper of an ordinary chat's session ended, once it did.
    pub(crate) fn take_end(&mut self) -> Option<(Option<i32>, String)> {
        self.end.take()
    }

    /// Applies what the server sent. Returns whether anything happened, and
    /// whether the server is gone.
    pub fn pump(&mut self, thread: &mut Thread, settings: &Settings, now: Instant) -> (bool, bool) {
        let events = self.process.drain();
        let changed = !events.is_empty();
        let before = thread.revision();
        let mut gone = false;
        // An idle chat whose server ends while a side question waits has lost nothing: the question
        // says so.
        let quiet = self.side.waits() && !thread.is_running() && !self.is_busy();
        for event in events {
            match event {
                ProcessEvent::Message(message) => self.message(message, thread, settings, now),
                ProcessEvent::Link(note) => self.link.push(note),
                ProcessEvent::Failed(error) if self.linked => {
                    gone = true;
                    self.side.ended(None, &error);
                    self.end = Some((None, error));
                }
                ProcessEvent::Exited { code, stderr } if self.linked => {
                    gone = true;
                    self.side.ended(code, &stderr);
                    self.end = Some((code, stderr));
                }
                ProcessEvent::Failed(error) => {
                    gone = true;
                    self.side.ended(None, &error);
                    thread.process_exited((!quiet).then_some(error), now);
                }
                ProcessEvent::Exited { code, stderr } => {
                    gone = true;
                    let failed = code != Some(0) || thread.is_running();
                    let named = code.map_or("signal".to_string(), |code| format!("code {code}"));
                    let error = if stderr.is_empty() {
                        format!("Codex exited ({named}).")
                    } else {
                        format!("Codex exited ({named}).\n{stderr}")
                    };
                    self.side.ended(code, &error);
                    thread.process_exited((failed && !quiet).then_some(error), now);
                }
            }
        }
        if gone {
            self.goal_ended(thread);
        } else {
            // A review's target may be known by now.
            self.run_jobs(thread, settings, now);
            self.next_queued(thread, settings, now);
            // One may have waited for the chat's thread.
            self.side_goes(settings);
        }
        let changed = changed || thread.revision() != before;
        if gone && self.login_wanted {
            self.login_wanted = false;
            self.login_events.push(LoginEvent::Failed(
                "Codex stopped before the sign-in finished.".into(),
            ));
        }
        (changed, gone)
    }

    fn message(&mut self, message: Value, thread: &mut Thread, settings: &Settings, now: Instant) {
        // What is said of the thread beside the chat's goes no further.
        let Some(message) = self.not_beside(message) else {
            return;
        };
        let method = message.get("method").and_then(Value::as_str);
        let params = message.get("params").unwrap_or(&Value::Null);
        match (method, message.get("id")) {
            (Some(method), Some(id)) => self.asked(method, id, params, thread),
            (Some(method), None) => self.notified(method, params, thread, settings, now),
            (None, Some(id)) if id.as_str() == Some(RATE_LIMITS_ID) => {
                match message.get("result") {
                    Some(result) => {
                        for window in
                            crate::usage::codex_windows(result, std::time::SystemTime::now())
                        {
                            thread.apply(Incoming::RateLimit(window), now);
                        }
                    }
                    None => log::debug!("codex: the plan's windows were not read: {message}"),
                }
            }
            (None, Some(id)) if id.as_str() == Some(GOAL_ID) => {
                self.goal_known(&message, thread, settings);
            }
            (None, Some(id)) => {
                let Some(request) = id.as_u64().and_then(|id| self.pending.remove(&id)) else {
                    return;
                };
                let result = match message.get("error") {
                    Some(error) => Err(Refusal::new(
                        error
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("The request failed."),
                    )),
                    None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                };
                self.answered(request, result, thread, settings, now);
            }
            (None, None) => {}
        }
        self.next_queued(thread, settings, now);
    }

    fn apply(&mut self, effects: Vec<Effect>, thread: &mut Thread, now: Instant) {
        for effect in effects {
            match effect {
                Effect::Message(Incoming::Compacted(_)) => self.compacted(true, thread, now),
                Effect::Message(message) => thread.apply(message, now),
                Effect::Denied(id) => thread.deny_tool(&id),
                Effect::Revise(id, input) => thread.revise_tool(&id, input),
                Effect::Retool(id, name, input) => thread.retool_tool(&id, name, input),
                // Turn points are kept as turns end (see `end_turn`); a live turn has no
                // other.
                Effect::Point { .. } => {}
                Effect::Joined => thread.last_message_joined(),
            }
        }
    }

    /// The server answered a request of ours.
    fn answered(
        &mut self,
        request: Request,
        result: Result<Value, Refusal>,
        thread: &mut Thread,
        settings: &Settings,
        now: Instant,
    ) {
        match (request, result) {
            (Request::Initialize, Ok(_)) => {
                self.ready = true;
                self.process
                    .send(json!({ "method": "initialized" }).to_string());
                for line in std::mem::take(&mut self.backlog) {
                    self.write(line);
                }
            }
            (Request::Models, Ok(result)) => {
                let (offered, known, recommended) = listed_models(&result);
                self.known_models = known;
                self.recommended_model = recommended;
                if !offered.is_empty() {
                    // Another machine's account may have others.
                    if self.here {
                        remember_models(&offered, self.recommended_model.as_deref());
                    }
                    self.models = Some(offered);
                    self.models_changed = true;
                }
            }
            (Request::Account, Ok(result)) => {
                let account = result.get("account").filter(|account| !account.is_null());
                let needed = result.get("requiresOpenaiAuth").and_then(Value::as_bool);
                self.account = account.map(|account| {
                    let text = |key: &str| {
                        account
                            .get(key)
                            .and_then(Value::as_str)
                            .filter(|text| !text.is_empty())
                    };
                    match (text("email"), text("planType")) {
                        (Some(email), Some(plan)) => format!("{email} · {plan}"),
                        (Some(email), None) => email.to_string(),
                        (None, _) if text("type") == Some("apiKey") => "API key".to_string(),
                        (None, _) => "signed in".to_string(),
                    }
                });
                self.signed_in = Some(account.is_some() || needed == Some(false));
            }
            (Request::Thread, Ok(result)) => {
                self.opening = false;
                let field = |value: &Value, key: &str| {
                    value
                        .get(key)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string()
                };
                let id = result
                    .get("thread")
                    .map(|thread| field(thread, "id"))
                    .unwrap_or_default();
                self.thread_model = Some(field(&result, "model")).filter(|m| !m.is_empty());
                self.provider = field(&result, "modelProvider");
                self.models_changed = self.models.is_some();
                thread.apply(
                    Incoming::Init(Init {
                        session_id: id.clone(),
                        model: self.thread_model.clone().unwrap_or_default(),
                        ..Init::default()
                    }),
                    now,
                );
                self.thread_id = Some(id).filter(|id| !id.is_empty());
                self.thread_path = result
                    .get("thread")
                    .map(|thread| field(thread, "path"))
                    .filter(|path| !path.is_empty())
                    .map(PathBuf::from);
                if self.thread_id.is_some() {
                    // Glint's servers' tools come with the list; their states also come
                    // as startup updates. Without any, the menu asks when it opens.
                    if !settings.mcp.is_empty() {
                        self.refresh_mcp();
                    }
                    if self.reopened {
                        self.ask_goal();
                    }
                    self.flush(settings);
                    self.run_jobs(thread, settings, now);
                } else {
                    self.fail(thread, "Codex did not start a thread.", false, now);
                }
            }
            (Request::Thread, Err(error)) => {
                self.opening = false;
                self.fail(thread, &error.text, false, now);
            }
            (Request::Turn, Ok(result)) => {
                if let Some(turn) = result
                    .get("turn")
                    .and_then(|turn| turn.get("id"))
                    .and_then(Value::as_str)
                    && self.turn_active
                    && self.turn.is_none()
                {
                    // What was sent meanwhile joins the turn.
                    self.turn_known(turn, settings);
                }
            }
            (Request::Turn, Err(error)) => self.fail(thread, &error.text, false, now),
            (Request::Settings(told, then), result) => {
                self.settings_answered(told, then, result, thread, settings, now);
            }
            (Request::Goal, result) => self.goal_answered(result, thread, now),
            (Request::SetGoal { began }, result) => {
                self.goal_set_answered(began, result, thread, settings, now);
            }
            (Request::ClearGoal { known }, result) => {
                self.goal_clear_answered(known, result, thread, now);
            }
            (Request::GoalStatus { resumes }, result) => {
                self.goal_status_answered(resumes, result, thread, now);
            }
            (Request::HoldGoal, result) => self.hold_answered(&result),
            (Request::SideFork(question, age), result) => {
                self.side_forked(question, age, result, settings);
                // Lines that came before it was known whose they are.
                for line in self.side.released() {
                    self.message(line, thread, settings, now);
                }
            }
            (Request::SideConfig(question), result) => {
                self.side_config(question, result, settings);
            }
            (Request::SideTurn(question, side), result) => {
                self.side_turn_answered(question, side, result);
            }
            // The turn ended before it took the message: a turn of its own
            // (see `next_queued`).
            (Request::Steer(input), Err(_)) => self.queued.insert(0, input),
            (Request::Login, Ok(result)) => {
                let field = |key: &str| result.get(key).and_then(Value::as_str);
                if !self.login_wanted {
                    // Cancelled before the server answered.
                    if let Some(login) = field("loginId") {
                        self.request(
                            Request::Other,
                            "account/login/cancel",
                            json!({ "loginId": login }),
                        );
                    }
                } else if let Some(url) = field("authUrl") {
                    self.login = field("loginId").map(str::to_string);
                    self.login_events.push(LoginEvent::Url(url.to_string()));
                } else {
                    // A key is taken at once: nothing to wait for.
                    self.login_wanted = false;
                    self.signed_in = Some(true);
                    self.login_events.push(LoginEvent::Succeeded);
                }
            }
            (Request::Login, Err(error)) => {
                self.login_wanted = false;
                self.login_events.push(LoginEvent::Failed(error.text));
            }
            (Request::McpStatus, Ok(result)) => {
                let listed = status::codex_list(&result, &self.mcp_given);
                for server in listed {
                    self.set_mcp_status(server);
                }
            }
            (Request::McpLogin(server), Ok(result)) => {
                match result.get("authorizationUrl").and_then(Value::as_str) {
                    Some(url) => {
                        self.mcp_pages.push(url.to_string());
                        self.mcp_sign_in = Some(McpSignIn {
                            server,
                            step: McpSignInStep::Waiting,
                        });
                    }
                    None => self.mcp_sign_in = None,
                }
            }
            (Request::McpLogin(server), Err(error)) => {
                self.mcp_sign_in = Some(McpSignIn {
                    step: McpSignInStep::Failed(format!(
                        "Codex could not sign you in to {server}: {error}"
                    )),
                    server,
                });
            }
            (Request::McpStatus, Err(error)) => {
                log::debug!("codex: the MCP servers' states were not read: {error}");
            }
            (Request::Initialize, Err(error)) if self.side.waits() && !self.is_busy() => {
                self.side
                    .ended(None, &format!("Codex refused the connection: {error}"));
            }
            (Request::Initialize, Err(error)) => {
                self.side
                    .ended(None, &format!("Codex refused the connection: {error}"));
                self.fail(
                    thread,
                    &format!("Codex refused the connection: {error}"),
                    false,
                    now,
                );
            }
            (Request::Models | Request::Account | Request::Other, Err(error)) => {
                log::debug!("codex: a request failed: {error}");
            }
            (Request::Steer(_) | Request::Other, Ok(_)) => {}
        }
    }

    /// The turn in flight cannot go on: says why and ends it.
    fn fail(&mut self, thread: &mut Thread, why: &str, sign_in: bool, now: Instant) {
        self.queued.clear();
        self.commands.clear();
        self.say_error(thread, why, sign_in, now);
        self.turn_active = true;
        self.end_turn(thread, None, now);
    }

    /// An error as a notice in the thread (once).
    fn say_error(&mut self, thread: &mut Thread, why: &str, sign_in: bool, now: Instant) {
        let text = error_text(why);
        if self.turn_failed.as_deref() == Some(text.as_str()) {
            return;
        }
        thread.apply(
            Incoming::Assistant(AssistantMessage {
                id: String::new(),
                blocks: vec![Block::Text(text.clone())],
                parent_tool_use_id: None,
                context_tokens: None,
                error: Some(
                    if sign_in {
                        "authentication_failed"
                    } else {
                        "api_error"
                    }
                    .into(),
                ),
            }),
            now,
        );
        self.turn_failed = Some(text);
    }

    /// The running turn ended (`turn` is the server's account of it).
    fn end_turn(&mut self, thread: &mut Thread, turn: Option<&Value>, now: Instant) {
        if !self.turn_active {
            return;
        }
        // A thread forks through a turn that ended: the point after it.
        let id = turn
            .and_then(|turn| turn.get("id"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| self.turn.clone());
        if let (Some(id), Some(session)) = (&id, self.thread_id.as_deref()) {
            thread.add_mark(thread.last_entry(), session, id);
        }
        self.side.chat_written();
        self.ended = id;
        self.turn_active = false;
        self.turn = None;
        self.broken = false;
        self.stop_wanted = false;
        self.asks.clear();
        self.proposed.clear();
        let said = turn
            .and_then(|turn| turn.get("error"))
            .and_then(|error| error.get("message"))
            .and_then(Value::as_str)
            .map(error_text);
        let failed = turn
            .and_then(|turn| turn.get("status"))
            .and_then(Value::as_str)
            == Some("failed");
        let error = self.turn_failed.take().or(said.filter(|_| failed));
        thread.apply(
            Incoming::Result(TurnResult {
                subtype: if error.is_some() {
                    "error_during_execution".into()
                } else {
                    "success".into()
                },
                is_error: error.is_some(),
                text: error.unwrap_or_default(),
                duration_ms: turn
                    .and_then(|turn| turn.get("durationMs"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                ..TurnResult::default()
            }),
            now,
        );
        self.goal_after_turn(thread, now);
    }

    /// The server told something.
    fn notified(
        &mut self,
        method: &str,
        params: &Value,
        thread: &mut Thread,
        settings: &Settings,
        now: Instant,
    ) {
        let field = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
        match method {
            "mcpServer/startupStatus/updated" => {
                if let Some(server) = status::codex_startup(params, &self.mcp_given) {
                    self.set_mcp_status(server);
                }
            }
            "mcpServer/oauthLogin/completed" => {
                let server = field("name").to_string();
                if params.get("success").and_then(Value::as_bool) == Some(true) {
                    self.mcp_sign_in = None;
                    self.refresh_mcp();
                } else {
                    let error = params
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("the sign-in did not finish");
                    self.mcp_sign_in = Some(McpSignIn {
                        step: McpSignInStep::Failed(format!(
                            "Codex could not sign you in to {server}: {error}"
                        )),
                        server,
                    });
                }
            }
            "turn/started" => {
                if let Some(id) = params
                    .get("turn")
                    .and_then(|turn| turn.get("id"))
                    .and_then(Value::as_str)
                    && self.turn.as_deref() != Some(id)
                {
                    if !self.turn_active {
                        // Codex began it by itself, for the chat's goal.
                        let ours = params
                            .get("threadId")
                            .is_none_or(|thread| thread.as_str() == self.thread_id.as_deref());
                        if !ours || self.ended.as_deref() == Some(id) {
                            return;
                        }
                        self.fresh_turn();
                        thread.begin_turn(now);
                        if self.stop_wanted {
                            thread.interrupt_requested();
                        }
                    }
                    self.turn_known(id, settings);
                }
            }
            "item/started" => {
                let Some(item) = params.get("item") else {
                    return;
                };
                if item.get("type").and_then(Value::as_str) == Some("fileChange") {
                    self.proposed.insert(
                        item.get("id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        item.clone(),
                    );
                }
                let effects = self.translator.started(item);
                self.apply(effects, thread, now);
            }
            "item/completed" => {
                let Some(item) = params.get("item") else {
                    return;
                };
                if let Some(id) = item.get("id").and_then(Value::as_str) {
                    self.proposed.remove(id);
                }
                self.side.chat_written();
                let effects = self.translator.completed(item);
                self.apply(effects, thread, now);
            }
            "item/fileChange/patchUpdated" => {
                // The changes of a patch still being written.
                if let Some(item) = self.proposed.get_mut(field("itemId"))
                    && let Some(changes) = params.get("changes")
                {
                    item["changes"] = changes.clone();
                }
            }
            "item/agentMessage/delta" | "item/plan/delta" => {
                let effects = self
                    .translator
                    .delta(field("itemId"), field("delta"), false, 0);
                self.apply(effects, thread, now);
            }
            "item/reasoning/summaryTextDelta" => {
                let part = params
                    .get("summaryIndex")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let effects = self
                    .translator
                    .delta(field("itemId"), field("delta"), true, part);
                self.apply(effects, thread, now);
            }
            "turn/plan/updated" => {
                let effects = self.translator.plan(field("turnId"), params.get("plan"));
                self.apply(effects, thread, now);
            }
            "turn/completed" => {
                let turn = params.get("turn");
                let id = turn.and_then(|turn| turn.get("id")).and_then(Value::as_str);
                // `idle` ended it already, and a message has started another turn since.
                let late =
                    id.is_some() && self.turn.as_deref() != id && self.ended.as_deref() == id;
                if !late {
                    self.end_turn(thread, turn, now);
                }
            }
            "thread/status/changed" => {
                match params
                    .get("status")
                    .and_then(|status| status.get("type"))
                    .and_then(Value::as_str)
                {
                    // The turn is over; `turn/completed` may follow with the
                    // same news.
                    Some("idle") => self.end_turn(thread, None, now),
                    Some("systemError") => {
                        self.broken = true;
                        if self.turn_failed.is_some() {
                            self.end_turn(thread, None, now);
                        }
                    }
                    _ => {}
                }
            }
            "error" => {
                let error = params.get("error").unwrap_or(&Value::Null);
                let message = error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Codex reported an error.");
                if params.get("willRetry").and_then(Value::as_bool) == Some(true) {
                    thread.set_status(Some(format!("Retrying: {}…", error_text(message))));
                    return;
                }
                let unauthorized =
                    error.get("codexErrorInfo").and_then(Value::as_str) == Some("unauthorized");
                if unauthorized {
                    self.signed_in = Some(false);
                }
                // The plan's limit stopped the turn: the chat shows its card.
                if is_usage_limit(error) {
                    thread.limit_reached(now);
                }
                self.say_error(thread, message, unauthorized, now);
                if self.broken {
                    self.end_turn(thread, None, now);
                }
            }
            "thread/compacted" => self.compacted(false, thread, now),
            // The chat's goal.
            "thread/goal/updated" => {
                if let Some(goal) = params.get("goal") {
                    self.goal_updated(goal, thread, now);
                }
            }
            "thread/goal/cleared" => self.goal_cleared(thread, now),
            // The plan's windows.
            "account/rateLimits/updated" => {
                for window in crate::usage::codex_windows(params, std::time::SystemTime::now()) {
                    thread.apply(Incoming::RateLimit(window), now);
                }
            }
            // How full the thread's context is.
            "thread/tokenUsage/updated" => {
                if let Some(fill) = token_usage(params) {
                    thread.apply(Incoming::ContextUsed(fill), now);
                }
            }
            "model/rerouted" => {
                let to = field("toModel");
                if !to.is_empty() {
                    thread.push_notice(Level::Info, format!("Codex switched to {to}."));
                }
            }
            "serverRequest/resolved" => {
                let key = ask_key(params.get("requestId").unwrap_or(&Value::Null));
                if self.asks.remove(&key).is_some() {
                    thread.apply(Incoming::ControlCancel { request_id: key }, now);
                }
            }
            "account/updated" => {
                self.signed_in = Some(params.get("authMode").is_some_and(|mode| !mode.is_null()));
            }
            "account/login/completed" => {
                if !self.login_wanted {
                    return;
                }
                self.login_wanted = false;
                self.login = None;
                if params.get("success").and_then(Value::as_bool) == Some(true) {
                    self.signed_in = Some(true);
                    self.login_events.push(LoginEvent::Succeeded);
                } else {
                    let why = match field("error") {
                        "" => "The sign-in did not finish.",
                        error => error,
                    };
                    self.login_events.push(LoginEvent::Failed(why.to_string()));
                }
            }
            "warning" | "configWarning" => log::warn!("codex: {}", field("message")),
            _ => {}
        }
    }

    /// The server asked something: most of it is the person's to answer.
    fn asked(&mut self, method: &str, id: &Value, params: &Value, thread: &mut Thread) {
        let field = |key: &str| {
            params
                .get(key)
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
        };
        let key = ask_key(id);
        let item = field("itemId").map(str::to_string);
        let (request, kind) = match method {
            "item/commandExecution/requestApproval" => {
                let offered = params.get("availableDecisions").and_then(Value::as_array);
                let offers = |name: &str| {
                    offered.is_none_or(|offered| offered.iter().any(|d| d.as_str() == Some(name)))
                };
                // "Always": the rule Codex proposes, else a yes for the session.
                let always = offered
                    .and_then(|offered| {
                        offered
                            .iter()
                            .find(|d| d.get("acceptWithExecpolicyAmendment").is_some())
                    })
                    .cloned()
                    .or_else(|| {
                        offered
                            .is_some_and(|_| offers("acceptForSession"))
                            .then(|| json!("acceptForSession"))
                    });
                let host = params
                    .get("networkApprovalContext")
                    .and_then(|context| context.get("host"))
                    .and_then(Value::as_str);
                let (tool_name, input) = match (field("command"), host) {
                    (Some(command), _) => (
                        "Bash".to_string(),
                        json!({ "command": items::unwrap_shell(command) }),
                    ),
                    (None, Some(host)) => (MORE_ACCESS.to_string(), json!({ "network": host })),
                    (None, None) => (MORE_ACCESS.to_string(), Value::Null),
                };
                (
                    PermissionRequest {
                        tool_name,
                        input,
                        tool_use_id: item,
                        title: None,
                        description: field("reason")
                            .map(str::to_string)
                            .or_else(|| host.map(|host| format!("Connect to {host}"))),
                        suggestions: always.into_iter().collect(),
                        agent_id: None,
                    },
                    AskKind::Command {
                        decline: offers("decline"),
                    },
                )
            }
            "item/fileChange/requestApproval" => {
                let proposed = item.as_deref().and_then(|item| self.proposed.get(item));
                let ids = proposed.map(items::tool_ids).unwrap_or_default();
                // The prompt shows the first file (its call in the thread has
                // the diff); the others are in the thread above it.
                let first = ids.first().and_then(|id| thread.tool(id));
                let more = ids.len().saturating_sub(1);
                (
                    PermissionRequest {
                        tool_name: first.map_or("Edit".to_string(), |tool| tool.name.clone()),
                        input: first.map_or(Value::Null, |tool| tool.input.clone()),
                        tool_use_id: ids.first().cloned().or(item),
                        title: None,
                        description: field("reason").map(str::to_string).or_else(|| {
                            (more > 0).then(|| {
                                format!("And {more} more file{}.", if more == 1 { "" } else { "s" })
                            })
                        }),
                        suggestions: vec![json!("acceptForSession")],
                        agent_id: None,
                    },
                    AskKind::FileChange,
                )
            }
            "item/permissions/requestApproval" => {
                let requested = params.get("permissions").cloned().unwrap_or(json!({}));
                (
                    PermissionRequest {
                        tool_name: MORE_ACCESS.to_string(),
                        input: requested.clone(),
                        tool_use_id: None,
                        title: None,
                        description: field("reason").map(str::to_string),
                        suggestions: vec![json!("session")],
                        agent_id: None,
                    },
                    AskKind::Access { requested },
                )
            }
            "item/tool/requestUserInput" => {
                let questions: Vec<&Value> = params
                    .get("questions")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .collect();
                let text = |value: &Value, key: &str| {
                    value
                        .get(key)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string()
                };
                let asked: Vec<Value> = questions
                    .iter()
                    .map(|question| {
                        json!({
                            "question": text(question, "question"),
                            "header": text(question, "header"),
                            "multiSelect": false,
                            "options": question.get("options").cloned().unwrap_or(json!([])),
                        })
                    })
                    .collect();
                (
                    PermissionRequest {
                        tool_name: "AskUserQuestion".to_string(),
                        input: json!({ "questions": asked }),
                        tool_use_id: None,
                        title: None,
                        description: None,
                        suggestions: Vec::new(),
                        agent_id: None,
                    },
                    AskKind::Questions {
                        ids: questions
                            .iter()
                            .map(|question| (text(question, "id"), text(question, "question")))
                            .collect(),
                    },
                )
            }
            // An MCP server asks the person: the question card, never declined unseen.
            "mcpServer/elicitation/request" => {
                self.asks.insert(
                    key.clone(),
                    Ask {
                        id: id.clone(),
                        kind: AskKind::Elicitation,
                    },
                );
                thread.push_mcp_question(McpQuestion::new(
                    key,
                    field("serverName").unwrap_or_default(),
                    params
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                    field("mode"),
                    field("url"),
                    params.get("requestedSchema"),
                    None,
                ));
                return;
            }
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
        let question = matches!(kind, AskKind::Questions { .. });
        self.asks.insert(
            key.clone(),
            Ask {
                id: id.clone(),
                kind,
            },
        );
        thread.ask(key, request, question);
    }
}

/// The chat's name for a server request (its JSON-RPC id may be a number or
/// a string).
fn ask_key(id: &Value) -> String {
    match id {
        Value::String(id) => format!("codex-{id}"),
        other => format!("codex-{other}"),
    }
}

/// The models Codex listed last, for chats that have not started theirs yet
/// (a model menu should not wait for the first message).
static LISTED: std::sync::Mutex<Option<(Vec<ModelInfo>, Option<String>)>> =
    std::sync::Mutex::new(None);

fn remember_models(models: &[ModelInfo], recommended: Option<&str>) {
    *LISTED.lock().unwrap_or_else(|error| error.into_inner()) =
        Some((models.to_vec(), recommended.map(str::to_string)));
}

/// The models a Codex server listed last in this run of the app, and the one
/// it recommends.
pub(crate) fn remembered_models() -> Option<(Vec<ModelInfo>, Option<String>)> {
    LISTED
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
}

/// The entry that stands for Codex's own choice of model.
pub(crate) fn default_entry(stands_for: Option<&str>) -> ModelInfo {
    ModelInfo {
        value: "default".into(),
        name: "Default".into(),
        description: match stands_for {
            Some(model) => format!("{model} · The model Codex is set to use"),
            None => "The model Codex is set to use".into(),
        },
        ..ModelInfo::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    // The stand-in server is a shell script.
    #[cfg(unix)]
    use {
        crate::agent::Agent,
        crate::fake::{self, Step, codex as server},
        crate::rewind::ForkPoint,
        crate::test_chat::{Chat, Folder},
        crate::thread::{EntryKind, ToolStatus},
        crate::usage::{ContextFill, LimitStatus, WindowKind},
        crate::worktree::ChatWorktree,
        std::time::UNIX_EPOCH,
    };

    /// A chat with a stand-in server that opens the thread `th-1` (the host's request 4) and
    /// does `steps` from there. `signed_in`: whether an account is.
    #[cfg(unix)]
    fn chat(name: &str, signed_in: bool, steps: Vec<Step>) -> Chat {
        let mut all = server::handshake(signed_in);
        all.extend(server::thread("th-1"));
        all.extend(steps);
        Chat::new(Agent::Codex, &format!("codex-{name}"), &all)
    }

    /// What Codex may do in each of the chat's modes: when it asks, what its sandbox leaves
    /// open, and that the task's folder is open to it only where it may write at all.
    #[test]
    fn what_codex_may_do_in_each_mode() {
        use PermissionMode::*;
        let read = json!({"type": "readOnly"});
        let write = json!({"type": "workspaceWrite", "writableRoots": ["/task"]});
        let all = json!({"type": "dangerFullAccess"});
        for (mode, asks, files, policy) in [
            (Ask, "on-request", "read-only", &read),
            (AcceptEdits, "on-request", "workspace-write", &write),
            (Auto, "on-request", "workspace-write", &write),
            (Plan, "never", "read-only", &read),
            (Bypass, "never", "danger-full-access", &all),
        ] {
            let here = task_policy(mode, Some("/task"));
            let found = (approval(mode), sandbox(mode), &here);
            assert_eq!(found, (asks, files, policy), "{mode:?}");
        }
        let without_a_task = json!({"type": "workspaceWrite"});
        assert_eq!(task_policy(AcceptEdits, None), without_a_task);
    }

    /// A whole turn: the handshake, the thread, the person's message, and what Codex asks
    /// before it acts. A step waits in the chat as it will run, and the answer goes back in the
    /// words its question offers: a yes, "Always" (the rule Codex proposes, or a yes for the
    /// session), a no.
    #[cfg(unix)]
    #[test]
    fn a_turn_with_a_command_that_asks() {
        let rule =
            json!({"acceptWithExecpolicyAmendment": {"execpolicy_amendment": ["cargo", "test"]}});
        let by_rule = json!(["accept", rule, "cancel"]);
        // What a command's question offers (an edit's offers nothing by name), what the person
        // says, and what goes back.
        let asked = [
            (Some(by_rule.clone()), "yes", json!("accept")),
            (Some(by_rule.clone()), "always", rule),
            (
                Some(json!(["accept", "acceptForSession", "decline"])),
                "always",
                json!("acceptForSession"),
            ),
            (
                Some(json!(["accept", "decline", "cancel"])),
                "no",
                json!("decline"),
            ),
            (Some(by_rule), "no", json!("cancel")),
            (None, "yes", json!("accept")),
            (None, "always", json!("acceptForSession")),
            (None, "no", json!("decline")),
        ];
        let mut steps = server::handshake(true);
        steps.extend([
            Step::Read,
            // The configured model is one this account cannot use.
            server::answer(
                4,
                r#"{"thread":{"id":"th-1"},"model":"gpt-5.6-sol","modelProvider":"openai"}"#,
            ),
        ]);
        steps.extend(server::turn(5, "turn-1"));
        steps.extend(server::says("msg-1", "I’ll run the tests."));
        for (index, (offers, says, _)) in asked.iter().enumerate() {
            let id = format!("step-{index}");
            let mut question = json!({"threadId": "th-1", "turnId": "turn-1", "itemId": id});
            let (method, mut item) = match offers {
                Some(offers) => {
                    question["command"] = json!("/bin/zsh -lc 'cargo test'");
                    question["availableDecisions"] = offers.clone();
                    let item = json!({"type": "commandExecution", "id": id, "command": "/bin/zsh -lc 'cargo test'",
                        "commandActions": [{"type": "unknown", "command": "cargo test"}]});
                    ("item/commandExecution/requestApproval", item)
                }
                None => {
                    let change = json!({"path": "/proj/a.rs", "kind": {"type": "update"}, "diff": "@@ -1 +1 @@\n-a\n+b\n"});
                    let item = json!({"type": "fileChange", "id": id, "changes": [change]});
                    ("item/fileChange/requestApproval", item)
                }
            };
            item["status"] = json!("inProgress");
            steps.push(server::item("started", &item.to_string()));
            steps.push(Step::Say(
                json!({"method": method, "id": index, "params": question}).to_string(),
            ));
            // The person's answer.
            steps.push(Step::Read);
            let resolved = json!({"threadId": "th-1", "requestId": index}).to_string();
            steps.push(server::notify("serverRequest/resolved", &resolved));
            item["status"] = json!(if *says == "no" {
                "declined"
            } else {
                "completed"
            });
            item["aggregatedOutput"] = json!("ok. 3 passed");
            steps.push(server::item("completed", &item.to_string()));
        }
        steps.extend(server::says("msg-2", "All three pass."));
        steps.extend(server::turn_ended("turn-1"));

        let mut chat = Chat::new(Agent::Codex, "codex-asks", &steps);
        assert_eq!(chat.agent(), Agent::Codex);
        chat.say("Run the tests");
        assert!(chat.thread().is_running());
        let status = |chat: &Chat, id: &str| chat.thread().tool(id).expect("the step").status;
        for (index, (offers, says, _)) in asked.iter().enumerate() {
            let id = format!("step-{index}");
            let its = |chat: &Chat| {
                let pending = chat.thread().pending_permissions();
                let one = pending
                    .iter()
                    .find(|one| one.request.tool_use_id.as_ref() == Some(&id));
                one.cloned()
            };
            chat.until("the question", |chat| its(chat).is_some());
            let pending = its(&chat).expect("the question");
            let request = pending.request;
            // Without the shell's wrapper; a file with its change.
            let (tool, input) = match offers {
                Some(_) => ("Bash", json!({"command": "cargo test"})),
                None => (
                    "Edit",
                    chat.thread().tool(&id).expect("the edit").input.clone(),
                ),
            };
            assert_eq!(
                (&*request.tool_name, &request.input),
                (tool, &input),
                "{id}"
            );
            assert_eq!(status(&chat, &id), ToolStatus::Running, "{id}");
            let permissions = match *says {
                "always" => request.suggestions,
                _ => Vec::new(),
            };
            let decision = match *says {
                "no" => Decision::Deny {
                    message: "Not now.".into(),
                    interrupt: false,
                },
                _ => Decision::Allow { input, permissions },
            };
            chat.decide(&pending.request_id, decision);
        }
        chat.until("the turn's end", |chat| !chat.thread().is_running());
        let told = [
            "Run the tests",
            "· I’ll run the tests.",
            "· All three pass.",
            "end",
        ];
        assert_eq!(chat.told(), told);
        for (index, (_, says, _)) in asked.iter().enumerate() {
            let ended = match *says {
                "no" => ToolStatus::Denied,
                _ => ToolStatus::Done,
            };
            assert_eq!(status(&chat, &format!("step-{index}")), ended, "{index}");
        }
        let ran = chat.thread().tool("step-0").expect("the first command");
        assert_eq!(
            ran.result.as_ref().expect("its output").text,
            "ok. 3 passed"
        );
        assert_eq!(chat.session_id(), Some("th-1"));
        // The models are Codex's: its own choice first, named for what it stands for here, the
        // recommended one, as the configured one is not for this account.
        let models = chat.models();
        let names: Vec<&str> = models.iter().map(|model| &*model.value).collect();
        assert_eq!(names, ["default", "gpt-6-luna", "gpt-5.6-terra"]);
        assert_eq!(models[0].resolved().as_deref(), Some("GPT-6-Luna"));
        assert_eq!(chat.signed_in(), Some(true));

        // What the host sent, in order.
        let sent = chat.read();
        let (requests, answers) = sent.split_at(6);
        let methods = [
            "initialize",
            "initialized",
            "model/list",
            "account/read",
            "thread/start",
            "turn/start",
        ];
        assert_eq!(chat.methods()[..6], methods);
        let (thread, turn) = (&requests[4]["params"], &requests[5]["params"]);
        assert_eq!(thread["approvalPolicy"], "on-request");
        assert_eq!(thread["sandbox"], "read-only");
        assert_eq!(thread.get("model"), None);
        assert_eq!(turn["threadId"], "th-1");
        assert_eq!(turn["input"][0]["text"], "Run the tests");
        assert_eq!(turn["sandboxPolicy"], json!({"type": "readOnly"}));
        assert_eq!(turn["model"], "gpt-6-luna");
        let answered = asked.iter().enumerate();
        let answered =
            answered.map(|(id, (_, _, back))| json!({"id": id, "result": {"decision": back}}));
        assert_eq!(answers, answered.collect::<Vec<_>>());
    }

    /// A turn that fails for want of a sign-in offers one; signing in sends the message again.
    #[cfg(unix)]
    #[test]
    fn signing_in_sends_the_message_again() {
        let mut steps = server::turn(5, "turn-1");
        steps.extend([
            server::notify(
                "thread/status/changed",
                r#"{"threadId":"th-1","status":{"type":"systemError"}}"#,
            ),
            // The error's words come wrapped in the service's own answer.
            server::notify(
                "error",
                r#"{"error":{"message":"{\"type\":\"error\",\"status\":401,\"error\":{\"message\":\"No token.\"}}","codexErrorInfo":"unauthorized"},"willRetry":false,"threadId":"th-1","turnId":"turn-1"}"#,
            ),
            // `account/login/start`.
            Step::Read,
            server::answer(
                6,
                r#"{"type":"chatgpt","loginId":"login-1","authUrl":"https://auth.example/login"}"#,
            ),
            server::notify(
                "account/login/completed",
                r#"{"loginId":"login-1","success":true,"error":null}"#,
            ),
        ]);
        // The message, again.
        steps.extend(server::turn(7, "turn-2"));
        steps.extend(server::says("msg-1", "Hello."));
        steps.extend(server::turn_ended("turn-2"));
        let mut chat = chat("signs-in", false, steps);
        chat.turn("Hi");
        assert_eq!(chat.signed_in(), Some(false));
        assert!(chat.thread().needs_sign_in());
        let notice = "! Codex is not signed in, or its session has expired. Sign in below and the message is sent again.\n\nNo token.";
        assert_eq!(chat.told(), ["Hi", notice, "end"]);

        chat.sign_in();
        chat.until("the sign-in", |chat| chat.signed_in() == Some(true));
        let page = LoginEvent::Url("https://auth.example/login".into());
        assert_eq!(chat.take_login_events(), [page, LoginEvent::Succeeded]);
        assert!(chat.retry_after_sign_in(Instant::now()));
        chat.until("the second turn's end", |chat| !chat.thread().is_running());
        // The failure went away with the retry.
        assert_eq!(chat.told(), ["Hi", "· Hello.", "end"]);
    }

    /// A message sent while a turn runs joins it; Stop asks the turn to stop. The thread and
    /// the turn run as the chat is set.
    #[cfg(unix)]
    #[test]
    fn a_running_turn_takes_messages_and_stops() {
        let mut steps = server::turn(5, "turn-1");
        steps.extend(server::says("msg-1", "Working on it."));
        steps.extend([
            // `turn/steer`, then `turn/interrupt`.
            Step::Read,
            server::answer(6, r#"{"turnId":"turn-1"}"#),
            Step::Read,
            server::answer(7, "{}"),
            server::notify(
                "turn/completed",
                r#"{"threadId":"th-1","turn":{"id":"turn-1","status":"interrupted","error":null,"durationMs":900}}"#,
            ),
        ]);
        let mut chat = chat("steers", true, steps);
        chat.set_mode(PermissionMode::Bypass);
        chat.set_model("gpt-5.6-terra");
        chat.set_effort(Some("high"));
        chat.say("Refactor it");
        chat.until("the reply", |chat| chat.told().len() == 2);
        chat.say("Keep the tests");
        chat.interrupt();
        chat.until("the turn's end", |chat| !chat.thread().is_running());
        let told = ["Refactor it", "· Working on it.", "Keep the tests", "end"];
        assert_eq!(chat.told(), told);
        let EntryKind::TurnEnd(end) = &chat.thread().entries()[3].kind else {
            panic!("a turn's end")
        };
        assert!(end.stopped);
        assert_eq!(end.duration, Duration::from_millis(900));

        let sent = chat.read();
        assert_eq!(sent[4]["params"]["sandbox"], "danger-full-access");
        assert_eq!(sent[4]["params"]["model"], "gpt-5.6-terra");
        assert_eq!(sent[5]["params"]["approvalPolicy"], "never");
        assert_eq!(sent[5]["params"]["effort"], "high");
        assert_eq!(sent[5]["params"]["model"], "gpt-5.6-terra");
        assert_eq!(chat.methods()[6..], ["turn/steer", "turn/interrupt"]);
        assert_eq!(sent[6]["params"]["expectedTurnId"], "turn-1");
        assert_eq!(sent[6]["params"]["input"][0]["text"], "Keep the tests");
        assert_eq!(sent[7]["params"]["turnId"], "turn-1");
    }

    /// The server says a turn is over twice (`idle`, then `turn/completed`): a message sent between
    /// the two starts a turn that the second news does not end.
    #[cfg(unix)]
    #[test]
    fn late_news_of_a_turn_does_not_end_the_next() {
        let completed = |id: &str, ms: u32| {
            let turn = json!({"id": id, "status": "completed", "durationMs": ms});
            let news = json!({"threadId": "th-1", "turn": turn}).to_string();
            server::notify("turn/completed", &news)
        };
        let mut steps = server::turn(5, "turn-1");
        steps.extend([
            server::notify(
                "thread/status/changed",
                r#"{"threadId":"th-1","status":{"type":"idle"}}"#,
            ),
            server::request_of("turn/start"),
            completed("turn-1", 100),
            server::answer(
                6,
                r#"{"turn":{"id":"turn-2","status":"inProgress","items":[]}}"#,
            ),
        ]);
        steps.extend(server::says("msg-2", "The second."));
        steps.push(completed("turn-2", 900));
        let mut chat = chat("late-news", true, steps);
        chat.turn("One");
        chat.turn("Two");
        assert_eq!(chat.told(), ["One", "end", "Two", "· The second.", "end"]);
        let EntryKind::TurnEnd(end) = &chat.thread().entries()[4].kind else {
            panic!("a turn's end")
        };
        assert_eq!(end.duration, Duration::from_millis(900));
    }

    /// The numbers of a turn. `account/rateLimits/read`'s answer and `account/rateLimits/updated`
    /// become Codex's 5-hour and weekly windows, and a turn the limit fails ends with the limit's
    /// stop. `thread/tokenUsage/updated` gives the context's fill, of the last request and not of
    /// the whole thread, and its window.
    #[cfg(unix)]
    #[test]
    fn a_turn_reports_its_limits_and_context() {
        let mut steps = server::handshake(true);
        steps.push(Step::Say(
            r#"{"id":"glint-rate-limits","result":{"rateLimits":{"primary":{"usedPercent":42.0,"windowDurationMins":300,"resetsAt":1900000000},"secondary":{"usedPercent":12.5,"windowDurationMins":10080,"resetsAt":1900500000}}}}"#.into(),
        ));
        steps.extend(server::thread("th-1"));
        steps.extend(server::turn(5, "turn-1"));
        steps.extend([
            server::notify(
                "thread/tokenUsage/updated",
                r#"{"threadId":"th-1","turnId":"turn-1","tokenUsage":{"total":{"totalTokens":900000},"last":{"totalTokens":48000,"inputTokens":47000},"modelContextWindow":272000}}"#,
            ),
            server::notify(
                "account/rateLimits/updated",
                r#"{"rateLimits":{"primary":{"usedPercent":100.0,"windowDurationMins":300,"resetsAt":1900000000},"secondary":null}}"#,
            ),
            server::notify(
                "error",
                r#"{"threadId":"th-1","turnId":"turn-1","willRetry":false,"error":{"message":"You've hit your usage limit.","codexErrorInfo":"usageLimitExceeded"}}"#,
            ),
            server::notify(
                "turn/completed",
                r#"{"threadId":"th-1","turn":{"id":"turn-1","status":"failed","error":{"message":"You've hit your usage limit."}}}"#,
            ),
        ]);
        let mut chat = Chat::new(Agent::Codex, "codex-numbers", &steps);
        chat.turn("Go");
        assert_eq!(chat.told(), ["Go", "! You've hit your usage limit.", "end"]);
        let thread = chat.thread();
        let fill = ContextFill {
            tokens: 48_000,
            window: Some(272_000),
        };
        assert_eq!(thread.context(), Some(fill));
        let at = |seconds| UNIX_EPOCH + Duration::from_secs(seconds);
        let windows = thread.limits().windows(at(1_800_000_000));
        let windows: Vec<_> = windows
            .iter()
            .map(|one| (one.kind.clone(), one.used, one.status, one.resets_at))
            .collect();
        let five_hours = (
            WindowKind::FiveHour,
            Some(1.0),
            LimitStatus::Rejected,
            Some(at(1_900_000_000)),
        );
        let weekly = (
            WindowKind::Weekly,
            Some(0.125),
            LimitStatus::Allowed,
            Some(at(1_900_500_000)),
        );
        assert_eq!(windows, [five_hours, weekly]);
        let stops = thread.limit_stops().iter();
        let ran_out = stops.map(|stop| stop.window.as_ref().map(|one| one.kind.clone()));
        assert_eq!(ran_out.collect::<Vec<_>>(), [Some(WindowKind::FiveHour)]);
        // The question went under its own name: the conversation's numbers are as before.
        let aside = fake::set_aside(&chat.dir);
        let asked = |line: &String| {
            line.contains(r#""method":"account/rateLimits/read""#)
                && line.contains(r#""id":"glint-rate-limits""#)
        };
        assert!(aside.iter().any(asked), "{aside:?}");
    }

    #[test]
    fn the_model_list() {
        let result = json!({"data": [
            {"id": "gpt-6-luna", "displayName": "GPT-6-Luna", "description": "Everyday work", "isDefault": true, "hidden": false,
             "supportedReasoningEfforts": [{"reasoningEffort": "low", "description": ""}, {"reasoningEffort": "ultra", "description": ""}]},
            {"id": "gpt-old", "displayName": "GPT-Old", "description": "", "isDefault": false, "hidden": true, "supportedReasoningEfforts": []},
        ]});
        let (offered, known, recommended) = listed_models(&result);
        assert_eq!(offered.len(), 1);
        assert_eq!(offered[0].title(), "GPT-6-Luna");
        assert_eq!(offered[0].effort_levels, ["low", "ultra"]);
        assert_eq!(known, ["gpt-6-luna", "gpt-old"]);
        assert_eq!(recommended.as_deref(), Some("gpt-6-luna"));
    }

    /// A chat in a worktree: Codex's server is started there, and `thread/start` and
    /// `turn/start` name it as their `cwd`.
    #[cfg(unix)]
    #[test]
    fn a_thread_in_a_worktree() {
        let project = Folder::new("codex-project");
        let path = project.join(".glint").join("worktrees").join("fix-it");
        std::fs::create_dir_all(&path).expect("the worktree");
        let mut steps = server::turn(5, "turn-1");
        steps.push(Step::Write {
            path: "written.txt".into(),
            text: "by codex".into(),
        });
        steps.extend(server::turn_ended("turn-1"));
        let mut chat = chat("in-a-worktree", true, steps);
        let worktree = ChatWorktree {
            path: path.clone(),
            branch: "glint/fix-it".into(),
        };
        chat.set_folder(&path, Some(worktree));
        chat.turn("Fix it");
        assert_eq!(chat.methods()[4..], ["thread/start", "turn/start"]);
        for request in &chat.read()[4..] {
            assert_eq!(request["params"]["cwd"], json!(path), "{request}");
        }
        assert!(path.join("written.txt").exists());
    }

    /// Going back to a message forks the thread through the turn before it (`thread/fork` with
    /// `lastTurnId`), and the chat goes on in the new thread. Forking the whole chat forks the
    /// whole thread.
    #[cfg(unix)]
    #[test]
    fn going_back_forks_the_thread_through_the_turn_before() {
        let mut steps = server::turn(5, "turn-1");
        steps.extend(server::says("msg-1", "One."));
        steps.extend(server::turn_ended("turn-1"));
        steps.extend(server::turn(6, "turn-2"));
        steps.extend(server::says("msg-2", "Two."));
        steps.extend(server::turn_ended("turn-2"));
        let mut chat = chat("goes-back", true, steps);
        chat.turn("first");
        chat.turn("second");
        let whole = ["first", "· One.", "end", "second", "· Two.", "end"];
        assert_eq!(chat.told(), whole);
        let second = chat.thread().entries()[3].id;
        let point = |at: Option<&str>| ForkPoint::From {
            session: "th-1".into(),
            at: at.map(Into::into),
        };

        let all = chat.plan_fork(second).expect("a point").find();
        let all = all.expect("known");
        assert_eq!((all.keep_before, all.point), (None, point(None)));

        let found = chat.plan_back(second).expect("a point").find();
        let found = found.expect("known");
        assert_eq!(found.point, point(Some("turn-1")));
        let (text, _) = chat.go_back(&found).expect("gone back");
        assert_eq!(text, "second");
        assert_eq!(chat.told(), whole[..3]);
        assert_eq!(chat.session_id(), None);

        // The next message starts the new thread there; the old one is not touched.
        let mut steps = server::handshake(true);
        steps.extend([
            Step::Read,
            server::answer(
                4,
                r#"{"thread":{"id":"th-2","forkedFromId":"th-1"},"model":"gpt-6-luna","modelProvider":"openai"}"#,
            ),
            server::notify(
                "thread/started",
                r#"{"thread":{"id":"th-2","forkedFromId":"th-1"}}"#,
            ),
        ]);
        steps.extend(server::turn(5, "turn-3"));
        steps.extend(server::says("msg-3", "Two, again."));
        steps.extend(server::turn_ended("turn-3"));
        fake::write(&chat.dir, &steps).expect("the script");
        chat.turn("second, better");
        let told = ["second, better", "· Two, again.", "end"];
        assert_eq!(chat.told(), [&whole[..3], &told].concat());
        assert_eq!(chat.methods()[4..], ["thread/fork", "turn/start"]);
        let sent = chat.read();
        assert_eq!(sent[4]["params"]["threadId"], "th-1");
        assert_eq!(sent[4]["params"]["lastTurnId"], "turn-1");
        assert_eq!(sent[5]["params"]["threadId"], "th-2");
        assert_eq!(chat.session_id(), Some("th-2"));
        assert!(!chat.starts_anew());

        // Nothing was said before the first message: that one starts a thread of its own.
        let first = chat.thread().entries()[0].id;
        let found = chat.plan_back(first).expect("a point").find();
        assert_eq!(found.expect("known").point, ForkPoint::Fresh);
    }

    /// A goal whose next turn never comes does not keep the chat at work.
    #[test]
    fn a_goals_next_turn_is_waited_for_so_long() {
        let mut thread = Thread::new();
        let goal = crate::fake::codex::goal("green tests", "active");
        thread.set_goal(crate::goal::Goal::of_codex(
            &serde_json::from_str(&goal).unwrap(),
        ));
        let now = Instant::now();
        assert!(!thread.awaits_goal_turn(now), "no turn has ended yet");
        thread.goal_goes_on(now);
        assert!(thread.awaits_goal_turn(now));
        let later = now + Duration::from_secs(60);
        assert!(!thread.awaits_goal_turn(later) && !thread.is_working(later));
    }
}
