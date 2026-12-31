//! Agents that speak the Agent Client Protocol (ACP, agentclientprotocol.com): JSON-RPC 2.0 over
//! the agent's stdin and stdout, one message a line. Cursor's CLI speaks it as `cursor-agent acp`;
//! any agent of the ACP registry or of `glint.agent.servers` speaks it too ([`AcpAgent`]).
//!
//! - [`Client`]: one chat's agent process — the handshake, the session,
//!   prompts, stopping, and what the agent asks (permissions, and Cursor's own
//!   plans and questions). Signing in: Cursor's is its own command
//!   (`cursor-agent login`, see [`crate::auth`]), after which the client
//!   authenticates with the stored sign-in; any other agent's is one of the
//!   methods it lists ([`Client::sign_in_methods`]): the agent's own
//!   ([`Client::authenticate`]) or a terminal ([`launch::terminal_sign_in`]).
//! - `updates`: the agent's `session/update`s told in the chat's terms.
//! - [`history`]: past sessions of a project, listed and read back.
//! - [`launch`]: how an agent other than Cursor starts, or what it lacks.
//! - [`install`]: downloading a registry agent's build.
//!
//! Glint offers the agent no file system or terminal of its own: the agent
//! reads, writes and runs commands itself, and asks first where it wants to.
//! For Cursor, the modes of the chat's menu map to its modes and to how its
//! permission requests are answered: "ask" shows them all, "auto accept edits"
//! answers edits itself, "bypass" answers everything, and "plan" is its own
//! plan mode. Any other agent's menu is its own modes, by its names
//! ([`Client::modes`]), and Run everything ("bypass": Glint answers each
//! request with its allow option).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::agent::Agent;
use crate::attachment::Attachment;
use crate::effect::Effect;
use crate::mcp::handover::{self, NotGiven};
use crate::mcp::{McpServer, Transport};
use crate::mode::PermissionMode;
use crate::models::{ModelInfo, NoModel, SlashCommand, model_named};
use crate::process::{Launch, Process, ProcessEvent, ProgramError, Signal, find_agent};
use crate::protocol::{
    AssistantMessage, Block, Decision, Incoming, Init, LineError, PermissionRequest, TurnResult,
};
use crate::thread::{EntryId, Level, Thread};

pub mod ask;
pub mod history;
pub mod install;
pub mod launch;
pub mod prepare;
mod updates;

use updates::Translator;

/// The protocol version spoken (ACP numbers its major versions only).
const PROTOCOL_VERSION: u64 = 1;

/// JSON-RPC's "authentication required" in ACP.
const AUTH_REQUIRED: i64 = -32000;

/// How long an agent may take to answer the handshake (npx and uvx fetch a
/// package the first time).
const HANDSHAKE_PATIENCE: Duration = Duration::from_secs(120);

/// What Glint says it can do, in both of its handshakes (a chat's, and the short one of Past
/// Chats): no file system or terminal of its own; a terminal for a sign-in; boolean config options
/// (a Fast mode toggle); fork cursors, the points a chat goes back to or forks at.
pub fn client_capabilities() -> Value {
    json!({
        "fs": { "readTextFile": false, "writeTextFile": false },
        "terminal": false,
        "auth": { "terminal": true },
        "session": { "configOptions": { "boolean": {} }, "cursors": {} },
    })
}

/// The `initialize` request's parameters, the same in both handshakes.
pub(crate) fn initialize_params() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "clientCapabilities": client_capabilities(),
        "clientInfo": {
            "name": "glint",
            "title": "Glint",
            "version": env!("CARGO_PKG_VERSION"),
        },
    })
}

/// An agent that speaks ACP, as a chat knows it: Cursor, or an agent from the
/// ACP registry or `glint.agent.servers`. Who it is comes from Glint's own
/// list, never from what the agent says of itself (`agentInfo` is
/// self-reported).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcpAgent {
    /// `cursor`, or the id in the registry or `glint.agent.servers`.
    pub id: String,
    /// What the chat calls it ("Cursor", "Gemini CLI").
    pub name: String,
    pub start: Start,
}

/// How an ACP agent starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Start {
    /// Cursor's CLI, looked for as it always is; `configured` is
    /// `glint.agent.cursorPath`.
    Cursor { configured: String },
    /// A program [`launch::resolve`] found.
    Launch(launch::Launch),
}

impl AcpAgent {
    /// Cursor, with its path setting (empty: find `cursor-agent`).
    pub fn cursor(configured: &str) -> Self {
        Self {
            id: Agent::Cursor.as_str().into(),
            name: Agent::Cursor.product().into(),
            start: Start::Cursor {
                configured: configured.to_string(),
            },
        }
    }

    /// Whether this is Cursor, whose own methods (`cursor/…`) the chat acts
    /// on.
    pub fn is_cursor(&self) -> bool {
        matches!(self.start, Start::Cursor { .. })
    }

    /// The agent this is, as a chat and the history know it.
    pub fn agent(&self) -> Agent {
        if self.is_cursor() {
            Agent::Cursor
        } else {
            Agent::added(self.id.as_str(), self.name.as_str())
        }
    }
}

/// A way to sign in that an agent lists (`authMethods`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthMethod {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// For a method run in a terminal: what it adds to the agent's launch.
    /// `None`: the agent's own (`authenticate`).
    pub terminal: Option<TerminalMethod>,
}

/// What a terminal sign-in adds to the agent's launch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalMethod {
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

/// The methods of an `initialize` answer.
fn auth_methods(result: &Value) -> Vec<AuthMethod> {
    result
        .get("authMethods")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|method| {
            let id = field(method, "id");
            if id.is_empty() {
                return None;
            }
            // The protocol's: the agent's own (no type, `agent`, and the older
            // `env_var`, which its SDK reads as one) and `terminal`. A custom
            // (`_…`) or unknown type is no button Glint knows how to press.
            let kind = field(method, "type");
            if !matches!(kind, "" | "agent" | "env_var" | "terminal") {
                return None;
            }
            let terminal = (kind == "terminal").then(|| TerminalMethod {
                args: method
                    .get("args")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect(),
                env: method
                    .get("env")
                    .and_then(Value::as_object)
                    .into_iter()
                    .flatten()
                    .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_string())))
                    .collect(),
            });
            Some(AuthMethod {
                id: id.to_string(),
                name: match field(method, "name") {
                    "" => id.to_string(),
                    name => name.to_string(),
                },
                description: Some(field(method, "description").to_string())
                    .filter(|text| !text.is_empty()),
                terminal,
            })
        })
        .collect()
}

/// The arguments that make `agent`'s CLI speak ACP.
pub(crate) fn args(agent: Agent) -> Vec<String> {
    match agent {
        Agent::Cursor => vec!["acp".into()],
        // An added agent's arguments are its launch's (see `launch`).
        Agent::Claude | Agent::Codex | Agent::Added(_) => Vec::new(),
    }
}

/// Whether an ACP agent may start in `folder`: only in one the person trusts
/// ([`crate::program_path::use_trust`]). Started by another program, Gemini CLI, OpenCode and
/// Copilot run a folder's own hooks or MCP servers, Qwen Code's way to leave them out is not
/// checked in its ACP mode, and nothing is known of Cursor's agent; no one flag keeps them out of
/// every agent. So a chat neither starts such an agent there nor asks it for its past chats. Reads
/// files: never on the UI thread ([`starts_anywhere`] does not).
pub fn starts_in(folder: &Path) -> bool {
    crate::program_path::trusted(folder)
}

/// Whether an ACP agent starts in every folder, known without reading anything: no trust rule
/// was given (tests, screenshots), so every folder counts as trusted.
pub fn starts_anywhere() -> bool {
    crate::program_path::every_folder_trusted()
}

fn parse(line: &str) -> Result<Value, LineError> {
    Ok(serde_json::from_str(line)?)
}

fn field<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// What an error says, and whether it asks for a sign-in.
struct Failure {
    message: String,
    auth: bool,
}

/// What an error answer says: its `message`, then its `data` where that is
/// text that adds to it. Grok Build answers every sign-in error with
/// "Authentication required" and puts the reason in `data` ("Sign-in failed:
/// couldn't reach the sign-in server…"). Only the first line of `data` is
/// taken, and at most 300 characters of it, so a trace does not fill the chat.
fn error_text(error: &Value) -> String {
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|message| !message.is_empty())
        .unwrap_or("The request failed.");
    let detail = error
        .get("data")
        .and_then(Value::as_str)
        .and_then(|data| data.lines().map(str::trim).find(|line| !line.is_empty()))
        .filter(|detail| !message.contains(detail));
    match detail {
        Some(detail) => format!(
            "{}. {}",
            message.trim_end_matches('.'),
            detail.chars().take(300).collect::<String>()
        ),
        None => message.to_string(),
    }
}

/// What a request of ours was for.
enum Request {
    Initialize,
    /// `session/new`, `session/load` or `session/resume`.
    Session,
    /// `session/resume` of this session, to give the agent the chat's new MCP servers.
    McpResume(String),
    Prompt,
    /// A setting was changed: a prompt waits for the answer, since an agent may take the
    /// prompt first and run it as it was set before.
    Configure(Change),
    Authenticate,
}

/// What a [`Request::Configure`] changes, with what it was before.
enum Change {
    /// The mode. A turn does not run in another one than the chat shows.
    Mode { was: String },
    /// The model; `named`: the chat runs on this one or not at all.
    Model { was: String, named: bool },
    /// The effort `asked` for.
    Effort { was: String, asked: String },
    /// Fast mode.
    Fast { was: bool },
}

/// What the agent asked and the person has yet to answer.
struct Ask {
    /// The JSON-RPC id to answer with.
    id: Value,
    kind: AskKind,
}

enum AskKind {
    /// `session/request_permission`, with the options it offered.
    Permission { options: Vec<(String, String)> },
    /// Cursor's `cursor/create_plan`.
    Plan,
    /// Cursor's `cursor/ask_question`.
    Questions { questions: Vec<Question> },
}

/// One of Cursor's questions: its id, its text, and its options (id, label).
struct Question {
    id: String,
    prompt: String,
    options: Vec<(String, String)>,
}

/// The answer that stands for "stop", for a request of `kind`.
fn cancelled(kind: &AskKind) -> Value {
    match kind {
        AskKind::Permission { .. } | AskKind::Plan | AskKind::Questions { .. } => {
            json!({ "outcome": { "outcome": "cancelled" } })
        }
    }
}

/// How a chat runs, as its session has it now.
pub(crate) struct Settings<'a> {
    pub cwd: &'a Path,
    pub mode: PermissionMode,
    /// `default`, or a model the agent listed.
    pub model: &'a str,
    /// `model` may be a name instead of an id, or none the agent has: no turn runs then.
    pub model_named: bool,
    /// A recorded session to continue.
    pub resume: Option<&'a str>,
    /// A session to fork instead, at this cursor (`None`: where the agent chooses, its latest),
    /// when the chat went back or was forked.
    pub fork: Option<(&'a str, Option<&'a str>)>,
    /// The mode the chat picked from an agent's own (not Cursor's, whose
    /// menu is `mode`); `None`: as the agent has it.
    pub agent_mode: Option<&'a str>,
    /// The effort picked, where the agent lists a `thought_level` option.
    pub effort: Option<&'a str>,
    /// Fast mode, where the agent lists a boolean `speed` option; `None`: as
    /// the agent has it (a new chat changes nothing it was not asked to).
    pub fast: Option<bool>,
    /// The MCP servers the chat gives the agent, in `mcpServers`.
    pub mcp: &'a [McpServer],
}

/// The chat's MCP servers as its session was given them.
#[derive(Clone, Default)]
struct McpGiven {
    /// The servers, by name.
    names: Vec<String>,
    /// The `Authorization` each remote one was given with, by name: a Glint sign-in refreshed since
    /// is not this chat's until it restarts.
    headers: BTreeMap<String, String>,
    /// The remote ones the agent does not take, with why.
    refused: Vec<NotGiven>,
}

/// A setting the agent offers: a config option (`configId`), or the older
/// dedicated method.
#[derive(Clone, Debug, Default)]
struct Setting {
    /// `session/set_config_option`'s `configId`; none: `session/set_mode` or
    /// `session/set_model`.
    config: Option<String>,
    current: String,
    /// The values it takes.
    values: Vec<ModelInfo>,
}

/// What a running turn's fork cursors are placed by.
#[derive(Default)]
struct TurnPoints {
    /// The message the turn's prompt carried (the first, when several went as one).
    prompt: Option<EntryId>,
    /// The ids of what the agent said and did in the turn (`messageId`s, tool calls).
    said: Vec<String>,
    /// The latest cursor that comes after what the agent said in this turn: placed after
    /// the turn once it ends.
    end: Option<String>,
}

/// One chat's ACP agent.
pub(crate) struct Client {
    agent: AcpAgent,
    process: Process<Value>,
    /// When it was started (the handshake's patience runs from there).
    started: Instant,
    /// It did not answer the handshake in time and was stopped.
    gave_up: bool,
    /// It answered with another version of the protocol (this one): stopped,
    /// and its exit says so with what it printed.
    incompatible: Option<u64>,
    /// The person picked a sign-in method: once it is done, the message that
    /// failed goes again.
    signing_in: bool,
    /// Why the agent turned down the sign-in method picked last.
    sign_in_failure: Option<String>,
    /// The agent's `thought_level` option (Effort).
    effort: Option<Setting>,
    /// The agent's boolean `speed` option (Fast mode): its id and value.
    fast: Option<(String, bool)>,
    /// The agent switched its own mode (an agent other than Cursor).
    agent_mode_changed: Option<String>,
    /// The handshake is answered: requests go out as they are made.
    ready: bool,
    /// Lines held until then.
    backlog: Vec<String>,
    next_id: u64,
    pending: HashMap<u64, Request>,
    /// What the agent can do (from `initialize`).
    load_session: bool,
    resume_session: bool,
    /// It forks a session (`sessionCapabilities.fork`); `None` until it said.
    fork_session: Option<bool>,
    images: bool,
    auth_methods: Vec<AuthMethod>,
    session_id: Option<String>,
    /// A `session/new` (or load) is on its way.
    opening: bool,
    /// The recorded session being continued (its answer may not repeat the
    /// id).
    continuing: Option<String>,
    /// A `session/load` replays the conversation the chat already shows.
    replaying: bool,
    /// A prompt runs (from `session/prompt` until its answer).
    turn_active: bool,
    /// The turn failed, with this to say.
    turn_failed: Option<String>,
    /// The person asked to stop before the prompt went out.
    stop_wanted: bool,
    /// The remote MCP transports the agent takes (`mcpCapabilities`).
    mcp_http: bool,
    mcp_sse: bool,
    /// The MCP servers the session was given.
    mcp: McpGiven,
    /// The chat's MCP servers changed since the session took them.
    mcp_stale: bool,
    /// What the session was given before, while a `session/resume` with new servers is asked.
    mcp_before: Option<McpGiven>,
    /// Why the agent keeps its old servers: "Applies to Cursor's next chat".
    mcp_note: Option<String>,
    /// Messages waiting for the session or for the running turn to end: the message's
    /// entry in the chat, what was said, and what it carries.
    queued: Vec<(Option<EntryId>, String, Vec<Attachment>)>,
    /// The fork cursors of the running turn: the message its prompt carried, what the agent said in
    /// it by id, and the latest cursor after it.
    turn_points: TurnPoints,
    translator: Translator,
    asks: HashMap<String, Ask>,
    /// Cursor's to-do list, merged across its updates.
    todos: Vec<Value>,
    mode: Setting,
    model: Setting,
    /// The model the agent chose itself (what "default" stands for).
    initial_model: Option<String>,
    /// The chat was asked to run on a model the agent does not offer: why its turn ends.
    no_model: Option<NoModel>,
    models_changed: bool,
    /// The agent switched its own mode (leaving plan mode, say).
    mode_changed: Option<PermissionMode>,
    /// The person approved a plan: once the turn ends, the agent builds it.
    build_plan: bool,
    /// The turn that approved it ended.
    build_now: bool,
    commands: Vec<SlashCommand>,
    commands_changed: bool,
    /// The mode and the model last sent to the agent.
    applied_mode: Option<PermissionMode>,
    applied_model: Option<String>,
    /// An agent's own mode, the effort and fast mode last asked of it.
    applied_agent_mode: Option<String>,
    applied_effort: Option<String>,
    applied_fast: Option<bool>,
    /// The model whose effort and fast mode the agent listed last, "" where it lists no models;
    /// `None` before a session's first list.
    options_of: Option<String>,
    /// The effort the agent runs that model with by itself: what Default stands for.
    own_effort: Option<String>,
    signed_in: Option<bool>,
    /// `authenticate` was asked once in this process (an agent may want it
    /// before its first session even when its sign-in is stored).
    authenticated: bool,
}

impl Client {
    /// Starts `agent` for a chat in `cwd`, with `env` beside its launch's own. The handshake
    /// goes out at once.
    pub(crate) fn start_with_env(
        agent: AcpAgent,
        cwd: &Path,
        signal: Arc<Signal>,
        env: &[(String, String)],
    ) -> Self {
        // No flag is known to keep a folder's own configuration out of every ACP agent, so
        // none starts in a folder the person has not trusted. The chat waits for the trust
        // before it gets here; this holds for any start the chat did not hold back. Asked on
        // the starting thread, where the trust rule may read files.
        let (folder, name) = (cwd.to_path_buf(), agent.name.clone());
        let trusted = move || {
            if starts_in(&folder) {
                Ok(())
            } else {
                Err(ProgramError::Untrusted { name })
            }
        };
        let mut launch = match &agent.start {
            Start::Cursor { configured } => {
                let configured = configured.clone();
                Launch {
                    program: Box::new(move || {
                        trusted()?;
                        find_agent(Agent::Cursor, &configured)
                            .ok_or_else(|| ProgramError::not_found(Agent::Cursor, &configured))
                    }),
                    args: args(Agent::Cursor),
                    env: Vec::new(),
                    cwd: cwd.to_path_buf(),
                    without_env: &[],
                    untrusted_args: None,
                    folder_args: None,
                }
            }
            Start::Launch(launch) => {
                let program = launch.program.clone();
                Launch {
                    program: Box::new(move || trusted().map(|()| program)),
                    args: launch.all_args(),
                    env: launch.env.clone(),
                    cwd: cwd.to_path_buf(),
                    without_env: &[],
                    untrusted_args: None,
                    folder_args: None,
                }
            }
        };
        launch.env.extend_from_slice(env);
        let cursor = agent.is_cursor();
        // The chat pumps when the agent says something; one that says nothing
        // would never be given up (see `pump`): this wakes the chat once the
        // handshake's patience is over.
        let alarm = signal.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("glint-agent-handshake".into())
            .spawn(move || {
                std::thread::sleep(HANDSHAKE_PATIENCE + Duration::from_secs(1));
                alarm.notify();
            })
        {
            log::warn!("could not start a thread: {error}");
        }
        let process = Process::launch(launch, parse, signal);
        let mut client = Self {
            agent,
            process,
            started: Instant::now(),
            gave_up: false,
            incompatible: None,
            signing_in: false,
            sign_in_failure: None,
            effort: None,
            fast: None,
            agent_mode_changed: None,
            ready: false,
            backlog: Vec::new(),
            next_id: 0,
            pending: HashMap::new(),
            load_session: false,
            fork_session: None,
            resume_session: false,
            images: false,
            auth_methods: Vec::new(),
            session_id: None,
            opening: false,
            continuing: None,
            replaying: false,
            turn_active: false,
            turn_failed: None,
            stop_wanted: false,
            queued: Vec::new(),
            turn_points: TurnPoints::default(),
            translator: Translator::for_agent(cwd, cursor),
            asks: HashMap::new(),
            todos: Vec::new(),
            mode: Setting::default(),
            model: Setting::default(),
            initial_model: None,
            no_model: None,
            models_changed: false,
            mode_changed: None,
            build_plan: false,
            build_now: false,
            commands: Vec::new(),
            commands_changed: false,
            applied_mode: None,
            applied_model: None,
            applied_agent_mode: None,
            applied_effort: None,
            applied_fast: None,
            options_of: None,
            own_effort: None,
            signed_in: None,
            authenticated: false,
            mcp_http: false,
            mcp_sse: false,
            mcp: McpGiven::default(),
            mcp_stale: false,
            mcp_before: None,
            mcp_note: None,
        };
        let id = client.new_id(Request::Initialize);
        client.process.send(
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "initialize",
                "params": initialize_params(),
            })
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
        if self.ready {
            self.process.send(line);
        } else {
            self.backlog.push(line);
        }
    }

    fn request(&mut self, request: Request, method: &str, params: Value) {
        let id = self.new_id(request);
        self.line(
            json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string(),
        );
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.line(json!({ "jsonrpc": "2.0", "method": method, "params": params }).to_string());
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
        let line = json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string();
        if self.ready {
            self.process.try_send(line, report)
        } else {
            self.line(line);
            true
        }
    }

    fn refuse(&mut self, id: &Value, method: &str) {
        self.line(
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("{method} is not supported") },
            })
            .to_string(),
        );
    }

    /// The models the menu offers, once the agent listed them.
    pub fn models(&self) -> Option<&[ModelInfo]> {
        (!self.model.values.is_empty()).then_some(self.model.values.as_slice())
    }

    /// The model "default" stands for: the one the agent chose itself.
    pub fn default_model(&self) -> Option<&str> {
        self.initial_model.as_deref()
    }

    /// Whether the models changed since the last call.
    pub fn take_models_changed(&mut self) -> bool {
        std::mem::take(&mut self.models_changed)
    }

    /// The mode the agent switched to by itself since the last call.
    pub fn take_mode_changed(&mut self) -> Option<PermissionMode> {
        self.mode_changed.take()
    }

    /// Whether a plan the person approved is to be built now (its turn
    /// ended): the chat leaves plan mode and asks for it.
    pub fn take_build(&mut self) -> bool {
        std::mem::take(&mut self.build_now)
    }

    /// The slash commands, when they changed since the last call.
    pub fn take_commands(&mut self) -> Option<Vec<SlashCommand>> {
        std::mem::take(&mut self.commands_changed).then(|| self.commands.clone())
    }

    /// Whether an account is signed in (`None` until the agent said).
    pub fn signed_in(&self) -> Option<bool> {
        self.signed_in
    }

    /// The ways to sign in the agent lists, for the sign-in card.
    pub fn sign_in_methods(&self) -> &[AuthMethod] {
        &self.auth_methods
    }

    /// Signs in with the agent's own method `id` (`authenticate`; the agent
    /// opens the browser itself); once it is done, the message that failed for
    /// want of a sign-in goes again. A terminal method is not the agent's to
    /// run ([`launch::terminal_sign_in`]): `false`, as for an unknown one.
    pub fn authenticate(&mut self, id: &str) -> bool {
        let known = self
            .auth_methods
            .iter()
            .any(|method| method.id == id && method.terminal.is_none());
        if !known {
            return false;
        }
        self.signing_in = true;
        self.sign_in_failure = None;
        self.authenticated = true;
        self.request(
            Request::Authenticate,
            "authenticate",
            json!({ "methodId": id }),
        );
        true
    }

    /// Why the agent turned down the sign-in method picked last, once it did.
    pub fn sign_in_failure(&self) -> Option<&str> {
        self.sign_in_failure.as_deref()
    }

    /// The agent's own modes and the current one's id, once it listed them
    /// (an agent other than Cursor; the menu shows them by their names).
    pub fn modes(&self) -> Option<(&[ModelInfo], &str)> {
        (!self.mode.values.is_empty())
            .then_some((self.mode.values.as_slice(), self.mode.current.as_str()))
    }

    /// The mode an agent other than Cursor switched to by itself since the
    /// last call.
    pub fn take_agent_mode_changed(&mut self) -> Option<String> {
        self.agent_mode_changed.take()
    }

    /// The efforts the agent offers (its `thought_level` option, in its
    /// words) and the current one.
    pub fn efforts(&self) -> Option<(&[ModelInfo], &str)> {
        self.effort
            .as_ref()
            .filter(|effort| !effort.values.is_empty())
            .map(|effort| (effort.values.as_slice(), effort.current.as_str()))
    }

    /// Fast mode, where the agent offers it (a boolean `speed` option).
    pub fn fast(&self) -> Option<bool> {
        self.fast.as_ref().map(|(_, on)| *on)
    }

    /// Whether a prompt runs or is about to.
    pub fn is_busy(&self) -> bool {
        self.turn_active || self.opening || !self.queued.is_empty()
    }

    /// Sends a message, the chat's `entry`: as a prompt now, once the session is open, or
    /// after the running prompt (ACP has no way into a running one).
    pub fn send(
        &mut self,
        entry: Option<EntryId>,
        text: &str,
        attachments: &[Attachment],
        settings: &Settings,
    ) {
        self.queued
            .push((entry, text.to_string(), attachments.to_vec()));
        self.flush(settings);
    }

    /// Whether the agent forks a session (`None`: it has not said yet).
    pub fn forks(&self) -> Option<bool> {
        self.fork_session
    }

    /// Whether the agent opens a chat again in a new process, as `session/load` or
    /// `session/resume` does (`None`: it has not said yet). One that does not keeps a
    /// session only in the process that made it.
    pub fn reopens(&self) -> Option<bool> {
        self.fork_session
            .map(|_| self.load_session || self.resume_session)
    }

    fn flush(&mut self, settings: &Settings) {
        // The handshake says how to open the session and what a prompt takes.
        if self.queued.is_empty() || self.turn_active || !self.ready {
            return;
        }
        if self.mcp_stale
            && let Some(session) = self.session_id.take()
        {
            // The new MCP servers go with `session/resume`, which does not replay the
            // conversation; the message waits for its answer.
            self.mcp_stale = false;
            self.opening = true;
            // What the agent has until it answers: put back if it refuses the resume.
            self.mcp_before = Some(self.mcp.clone());
            let servers = self.mcp_servers(settings);
            self.continuing = Some(session.clone());
            self.request(
                Request::McpResume(session.clone()),
                "session/resume",
                json!({ "cwd": settings.cwd, "sessionId": session, "mcpServers": servers }),
            );
            return;
        }
        let Some(session) = self.session_id.clone() else {
            if !self.opening {
                self.opening = true;
                self.open_session(settings);
            }
            return;
        };
        let asks_for = Some(settings.model).filter(|model| !matches!(*model, "" | "default"));
        if settings.model_named
            && let Some(name) = asks_for
            && model_named(&self.model.values, name).is_none()
        {
            self.no_model = Some(NoModel::new(&self.agent.name, name, &self.model.values));
            return;
        }
        self.configure(settings);
        if self.configuring() {
            return;
        }
        // Messages sent meanwhile go as one prompt.
        let mut prompt: Vec<Value> = Vec::new();
        let queued = std::mem::take(&mut self.queued);
        self.turn_points = TurnPoints {
            prompt: queued.first().and_then(|(entry, _, _)| *entry),
            ..TurnPoints::default()
        };
        for (_, text, attachments) in queued {
            for block in updates::prompt(&text, &attachments, settings.cwd, self.images) {
                let joined = match (prompt.last_mut(), &block) {
                    (Some(last), block)
                        if field(last, "type") == "text" && field(block, "type") == "text" =>
                    {
                        let joined = format!("{}\n\n{}", field(last, "text"), field(block, "text"));
                        last["text"] = json!(joined);
                        true
                    }
                    _ => false,
                };
                if !joined {
                    prompt.push(block);
                }
            }
        }
        self.turn_active = true;
        self.turn_failed = None;
        self.request(
            Request::Prompt,
            "session/prompt",
            json!({ "sessionId": session, "prompt": prompt }),
        );
    }

    /// Whether the agent has yet to answer a changed setting.
    fn configuring(&self) -> bool {
        let mut pending = self.pending.values();
        pending.any(|request| matches!(request, Request::Configure(_)))
    }

    /// The chat's MCP servers this agent takes: every local one, and a remote one where
    /// `mcpCapabilities` allows its transport. Their names are kept for the statuses.
    fn mcp_servers(&mut self, settings: &Settings) -> Value {
        let taken: Vec<McpServer> = settings
            .mcp
            .iter()
            .filter(|server| match server.transport {
                Transport::Stdio => true,
                Transport::Http => self.mcp_http,
                Transport::Sse => self.mcp_sse,
            })
            .cloned()
            .collect();
        let names: Vec<String> = taken.iter().map(|server| server.name.clone()).collect();
        let headers = taken
            .iter()
            .filter_map(|server| {
                let value = server
                    .headers
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))?
                    .1;
                Some((server.name.clone(), value.clone()))
            })
            .collect();
        let name = &self.agent.name;
        let refused = settings
            .mcp
            .iter()
            .filter(|server| !names.contains(&server.name))
            .map(|server| NotGiven {
                server: server.name.clone(),
                reason: handover::refusal(name, server.transport, self.mcp_http, self.mcp_sse),
                needs: None,
            })
            .collect();
        self.mcp = McpGiven {
            names,
            headers,
            refused,
        };
        handover::acp_servers(&taken)
    }

    /// The chat's MCP servers changed: the next message resumes the session with the new
    /// list, where the agent can resume one; otherwise the agent keeps the list it has
    /// and the menu says the change applies to its next chat.
    pub fn mcp_changed(&mut self) {
        if self.session_id.is_none() && !self.opening {
            // Not open yet: it opens with the new list.
            return;
        }
        if self.resume_session {
            self.mcp_stale = true;
        } else {
            self.mcp_note = Some(format!("Applies to {}'s next chat", self.agent.name));
        }
    }

    /// The names of the MCP servers the session was given.
    pub fn mcp_given(&self) -> &[String] {
        &self.mcp.names
    }

    /// The `Authorization` value server `name` was given with, if any.
    pub fn mcp_header_given(&self, name: &str) -> Option<&str> {
        self.mcp.headers.get(name).map(String::as_str)
    }

    /// Whether the agent takes a new list of servers into its session (it resumes one, and
    /// did not refuse the last list): a refreshed sign-in reaches it with the next message.
    pub fn takes_new_servers(&self) -> bool {
        self.resume_session && self.mcp_note.is_none()
    }

    /// Whether a session is open.
    pub fn session_open(&self) -> bool {
        self.session_id.is_some()
    }

    /// The chat's remote MCP servers this agent does not take, with why.
    pub fn mcp_refused(&self) -> &[NotGiven] {
        &self.mcp.refused
    }

    /// Why the agent keeps its old MCP servers, if it does.
    pub fn mcp_pending_note(&self) -> Option<String> {
        self.mcp_note.clone()
    }

    fn open_session(&mut self, settings: &Settings) {
        let servers = self.mcp_servers(settings);
        let mut params = json!({ "cwd": settings.cwd, "mcpServers": servers });
        // A session of its own with the conversation up to the cursor, the old one left as it is.
        if let Some((session, cursor)) = settings.fork {
            params["sessionId"] = json!(session);
            if let Some(cursor) = cursor {
                params["cursorId"] = json!(cursor);
            }
            self.request(Request::Session, "session/fork", params);
            return;
        }
        let method = match settings.resume.filter(|id| !id.is_empty()) {
            Some(id) if self.resume_session || self.load_session => {
                params["sessionId"] = json!(id);
                self.continuing = Some(id.to_string());
                if self.resume_session {
                    "session/resume"
                } else {
                    // It replays what the chat already shows.
                    self.replaying = true;
                    "session/load"
                }
            }
            _ => "session/new",
        };
        self.request(Request::Session, method, params);
    }

    /// Sends the mode and the model where they differ from what the agent
    /// has.
    fn configure(&mut self, settings: &Settings) {
        let Some(session) = self.session_id.clone() else {
            return;
        };
        if self.applied_mode != Some(settings.mode) {
            self.applied_mode = Some(settings.mode);
            // Cursor's menu maps to its modes; another agent's mode is its
            // own pick (below), and "bypass" is only how requests are answered.
            if let Some(mode) = self
                .mode_for(settings.mode)
                .filter(|_| self.agent.is_cursor())
                && mode != self.mode.current
            {
                let was = std::mem::replace(&mut self.mode.current, mode.clone());
                let change = Request::Configure(Change::Mode { was });
                match self.mode.config.clone() {
                    Some(config) => self.request(
                        change,
                        "session/set_config_option",
                        json!({ "sessionId": session, "configId": config, "value": mode }),
                    ),
                    None => self.request(
                        change,
                        "session/set_mode",
                        json!({ "sessionId": session, "modeId": mode }),
                    ),
                }
            }
        }
        // One picked is sent once though the agent says that it runs on it already: Cursor may
        // say so of a model its own settings no longer have.
        let picked = !matches!(settings.model, "" | "default");
        let wanted = match settings.model {
            "" | "default" => self.initial_model.clone(),
            model if settings.model_named => {
                model_named(&self.model.values, model).map(|model| model.value.clone())
            }
            model => Some(model.to_string()),
        };
        if let Some(model) = wanted
            && self.applied_model.as_deref() != Some(model.as_str())
        {
            self.applied_model = Some(model.clone());
            if (picked || model != self.model.current)
                && self.model.values.iter().any(|known| known.value == model)
            {
                let was = std::mem::replace(&mut self.model.current, model.clone());
                let named = settings.model_named;
                let change = Request::Configure(Change::Model { was, named });
                match self.model.config.clone() {
                    Some(config) => self.request(
                        change,
                        "session/set_config_option",
                        json!({ "sessionId": session, "configId": config, "value": model }),
                    ),
                    None => self.request(
                        change,
                        "session/set_model",
                        json!({ "sessionId": session, "modelId": model }),
                    ),
                }
            }
        }
        self.configure_options(&session, settings);
    }

    /// Sends an agent's own mode, the effort and fast mode where they changed
    /// and the agent offers them (see [`Client::configure`]).
    fn configure_options(&mut self, session: &str, settings: &Settings) {
        let wanted_mode = settings.agent_mode.map(str::to_string);
        if !self.agent.is_cursor() && self.applied_agent_mode != wanted_mode {
            self.applied_agent_mode = wanted_mode.clone();
            if let Some(mode) = wanted_mode
                && mode != self.mode.current
                && self.mode.values.iter().any(|known| known.value == mode)
            {
                let was = std::mem::replace(&mut self.mode.current, mode.clone());
                let change = Request::Configure(Change::Mode { was });
                match self.mode.config.clone() {
                    Some(config) => self.request(
                        change,
                        "session/set_config_option",
                        json!({ "sessionId": session, "configId": config, "value": mode }),
                    ),
                    None => self.request(
                        change,
                        "session/set_mode",
                        json!({ "sessionId": session, "modeId": mode }),
                    ),
                }
            }
        }
        // Another model comes with an effort and a fast mode of its own, so they are asked for
        // once the agent has answered it.
        let mut pending = self.pending.values();
        if pending.any(|request| matches!(request, Request::Configure(Change::Model { .. }))) {
            return;
        }
        let wanted_effort = settings
            .effort
            .map(str::to_string)
            .or_else(|| self.own_effort.clone());
        if self.applied_effort != wanted_effort {
            self.applied_effort = wanted_effort.clone();
            if let (Some(effort), Some(option)) = (wanted_effort, self.effort.as_mut())
                && effort != option.current
                && option.values.iter().any(|known| known.value == effort)
                && let Some(config) = option.config.clone()
            {
                let was = std::mem::replace(&mut option.current, effort.clone());
                let asked = effort.clone();
                self.request(
                    Request::Configure(Change::Effort { was, asked }),
                    "session/set_config_option",
                    json!({ "sessionId": session, "configId": config, "value": effort }),
                );
            }
        }
        if self.applied_fast != settings.fast {
            self.applied_fast = settings.fast;
            if let Some(wanted) = settings.fast
                && let Some((config, on)) = self.fast.as_mut()
                && *on != wanted
            {
                let was = std::mem::replace(on, wanted);
                let config = config.clone();
                self.request(
                    Request::Configure(Change::Fast { was }),
                    "session/set_config_option",
                    json!({ "sessionId": session, "configId": config, "value": wanted }),
                );
            }
        }
    }

    /// The person picked an effort: it is asked for even if it was before, since the agent
    /// may have switched it by itself.
    pub fn effort_picked(&mut self) {
        self.applied_effort = None;
    }

    /// The person picked Fast mode on or off (see [`effort_picked`](Self::effort_picked)).
    pub fn fast_picked(&mut self) {
        self.applied_fast = None;
    }

    /// Applies a changed mode or model now, if the session is open.
    pub fn reconfigure(&mut self, settings: &Settings) {
        self.configure(settings);
    }

    /// The agent's mode for one of the chat's.
    fn mode_for(&self, mode: PermissionMode) -> Option<String> {
        let ids: Vec<&str> = self
            .mode
            .values
            .iter()
            .map(|value| value.value.as_str())
            .collect();
        // Cursor's own three: Agent, Ask (answers, changes nothing), Plan;
        // "run everything" is Agent answering every request itself.
        let wanted: &[&str] = match mode {
            PermissionMode::Plan => &["plan", "architect"],
            PermissionMode::AcceptEdits => &["ask"],
            // Cursor has no auto mode: Agent is the nearest.
            PermissionMode::Ask | PermissionMode::Auto | PermissionMode::Bypass => {
                &["agent", "code", "default"]
            }
        };
        wanted
            .iter()
            .find(|id| ids.contains(id))
            .map(|id| id.to_string())
    }

    /// Asks the running turn to stop. Returns whether there was one.
    pub fn interrupt(&mut self) -> bool {
        if !self.turn_active {
            self.stop_wanted = self.is_busy();
            return self.stop_wanted;
        }
        if let Some(session) = self.session_id.clone() {
            // What waits for the person is answered first: the agent ends
            // the turn once nothing blocks it.
            for (_, ask) in std::mem::take(&mut self.asks) {
                let answer = cancelled(&ask.kind);
                self.respond(&ask.id, answer);
            }
            self.notify("session/cancel", json!({ "sessionId": session }));
        }
        true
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

    /// Answers what the agent asked, if the process still takes messages.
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
            (AskKind::Permission { options }, Decision::Allow { permissions, .. }) => {
                let always = permissions
                    .first()
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let chosen = always.or_else(|| option(options, &["allow_once", "allow_always"]));
                match chosen {
                    Some(id) => json!({ "outcome": { "outcome": "selected", "optionId": id } }),
                    None => json!({ "outcome": { "outcome": "cancelled" } }),
                }
            }
            (AskKind::Permission { options }, Decision::Deny { interrupt, .. }) => {
                match option(options, &["reject_once", "reject_always"]).filter(|_| !interrupt) {
                    Some(id) => json!({ "outcome": { "outcome": "selected", "optionId": id } }),
                    None => json!({ "outcome": { "outcome": "cancelled" } }),
                }
            }
            (AskKind::Plan, Decision::Allow { .. }) => {
                // Cursor keeps the plan and ends the turn; "go ahead" is then
                // its agent mode building it (as its own Build button does).
                self.build_plan = true;
                json!({ "outcome": { "outcome": "accepted" } })
            }
            (AskKind::Plan, Decision::Deny { message, .. }) => {
                let mut outcome = json!({ "outcome": "rejected" });
                if !message.trim().is_empty() {
                    outcome["reason"] = json!(message);
                }
                json!({ "outcome": outcome })
            }
            (AskKind::Questions { questions }, Decision::Allow { input, .. }) => {
                let answered = input.get("answers");
                let answers: Vec<Value> = questions
                    .iter()
                    .map(|question| {
                        let said = answered
                            .and_then(|answers| answers.get(&question.prompt))
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        // Several answers come joined by commas.
                        let selected: Vec<&str> = said
                            .split(", ")
                            .filter_map(|label| {
                                question
                                    .options
                                    .iter()
                                    .find(|(_, known)| known == label.trim())
                                    .map(|(option, _)| option.as_str())
                            })
                            .collect();
                        json!({ "questionId": question.id, "selectedOptionIds": selected })
                    })
                    .collect();
                json!({ "outcome": { "outcome": "answered", "answers": answers } })
            }
            (AskKind::Questions { .. }, Decision::Deny { .. }) => {
                json!({ "outcome": { "outcome": "skipped" } })
            }
        };
        let stop = matches!(
            decision,
            Decision::Deny {
                interrupt: true,
                ..
            }
        );
        // Keep the question's protocol metadata for a retry until the
        // process confirms the write. The thread holds its ticket meanwhile.
        let held = report.is_some();
        let queued = self.try_respond(&ask.id, result, report);
        if !queued || held {
            self.asks.insert(request_id.to_owned(), ask);
            return queued;
        }
        if stop {
            self.interrupt();
        }
        true
    }

    /// Applies what the agent sent. Returns whether anything happened, and
    /// whether the agent is gone.
    pub fn pump(&mut self, thread: &mut Thread, settings: &Settings, now: Instant) -> (bool, bool) {
        if !self.ready
            && !self.gave_up
            && now.saturating_duration_since(self.started) >= HANDSHAKE_PATIENCE
        {
            // Its exit says why (below), with what it printed.
            self.gave_up = true;
            self.process.kill();
        }
        // A turn waits for the handshake: npx and uvx fetch a package the
        // first time, which can take a minute.
        if !self.ready && !self.gave_up && self.incompatible.is_none() && thread.is_running() {
            thread.set_status(Some(format!("Starting {}", self.agent.name)));
        }
        let events = self.process.drain();
        let changed = !events.is_empty();
        let mut gone = false;
        for event in events {
            match event {
                ProcessEvent::Message(message) => self.message(message, thread, settings, now),
                // No ACP agent runs on another machine.
                ProcessEvent::Link(_) => {}
                ProcessEvent::Failed(error) => {
                    gone = true;
                    thread.process_exited(Some(error), now);
                }
                ProcessEvent::Exited { code, stderr } => {
                    gone = true;
                    let product = self.agent.name.clone();
                    if self.gave_up {
                        let said = format!("{product} did not answer in 2 minutes.");
                        let error = if stderr.is_empty() {
                            said
                        } else {
                            format!("{said}\n{stderr}")
                        };
                        thread.process_exited(Some(error), now);
                        continue;
                    }
                    if let Some(version) = self.incompatible {
                        let said = format!(
                            "Glint speaks ACP {PROTOCOL_VERSION}; {product} answered {version}."
                        );
                        let error = if stderr.is_empty() {
                            said
                        } else {
                            format!("{said}\n{stderr}")
                        };
                        thread.process_exited(Some(error), now);
                        continue;
                    }
                    let error = (code != Some(0) || thread.is_running()).then(|| {
                        let code = code.map_or("signal".to_string(), |code| format!("code {code}"));
                        if stderr.is_empty() {
                            format!("{product} exited ({code}).")
                        } else {
                            format!("{product} exited ({code}).\n{stderr}")
                        }
                    });
                    thread.process_exited(error, now);
                }
            }
        }
        self.refuse_the_model(thread, now);
        self.stop_unsent(thread, now);
        (changed, gone)
    }

    fn message(&mut self, message: Value, thread: &mut Thread, settings: &Settings, now: Instant) {
        let method = message.get("method").and_then(Value::as_str);
        let params = message.get("params").unwrap_or(&Value::Null);
        match (method, message.get("id")) {
            (Some(method), Some(id)) => self.asked(method, id, params, thread, settings),
            (Some(method), None) => self.notified(method, params, thread, now),
            (None, Some(id)) => {
                let Some(request) = id.as_u64().and_then(|id| self.pending.remove(&id)) else {
                    return;
                };
                let result = match message.get("error") {
                    Some(error) => Err(Failure {
                        message: error_text(error),
                        auth: error.get("code").and_then(Value::as_i64) == Some(AUTH_REQUIRED),
                    }),
                    None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                };
                self.answered(request, result, thread, settings, now);
            }
            (None, None) => {}
        }
    }

    fn apply(&mut self, effects: Vec<Effect>, thread: &mut Thread, now: Instant) {
        for effect in effects {
            match effect {
                Effect::Message(message) => thread.apply(message, now),
                Effect::Denied(id) => thread.deny_tool(&id),
                Effect::Revise(id, input) => thread.revise_tool(&id, input),
                Effect::Retool(id, name, input) => thread.retool_tool(&id, name, input),
                // A live turn's cursors are placed as they come (see `cursor`).
                Effect::Point { .. } => {}
                Effect::Joined => thread.last_message_joined(),
            }
        }
    }

    /// The agent answered a request of ours.
    fn answered(
        &mut self,
        request: Request,
        result: Result<Value, Failure>,
        thread: &mut Thread,
        settings: &Settings,
        now: Instant,
    ) {
        let product = self.agent.name.clone();
        match (request, result) {
            (Request::Initialize, Ok(result)) => {
                if let Some(version) = result.get("protocolVersion").and_then(Value::as_u64)
                    && version != PROTOCOL_VERSION
                {
                    // Its exit says so, with what it printed (see `pump`).
                    self.incompatible = Some(version);
                    self.queued.clear();
                    self.process.kill();
                    return;
                }
                let capabilities = result.get("agentCapabilities").unwrap_or(&Value::Null);
                let flag = |value: Option<&Value>| value.and_then(Value::as_bool) == Some(true);
                self.load_session = flag(capabilities.get("loadSession"));
                self.fork_session = Some(
                    capabilities
                        .get("sessionCapabilities")
                        .and_then(|session| session.get("fork"))
                        .is_some_and(Value::is_object),
                );
                let mcp = capabilities.get("mcpCapabilities");
                self.mcp_http = flag(mcp.and_then(|mcp| mcp.get("http")));
                self.mcp_sse = flag(mcp.and_then(|mcp| mcp.get("sse")));
                self.resume_session = capabilities
                    .get("sessionCapabilities")
                    .and_then(|session| session.get("resume"))
                    .is_some_and(|resume| !resume.is_null());
                self.images = flag(
                    capabilities
                        .get("promptCapabilities")
                        .and_then(|prompt| prompt.get("image")),
                );
                self.auth_methods = auth_methods(&result);
                self.ready = true;
                thread.set_status(None);
                for line in std::mem::take(&mut self.backlog) {
                    self.process.send(line);
                }
                self.flush(settings);
            }
            (Request::Initialize, Err(failure)) => {
                self.fail(
                    thread,
                    &format!("{product} refused the connection: {}", failure.message),
                    false,
                    now,
                );
            }
            (Request::Session, Ok(result)) => {
                self.opening = false;
                self.replaying = false;
                let id = result
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| self.continuing.take())
                    .filter(|id| !id.is_empty());
                self.signed_in = Some(true);
                let (mode, model) = (self.mode.current.clone(), self.model.current.clone());
                if result.get("configOptions").is_some() {
                    self.options_of = None;
                }
                self.read_settings(&result);
                // A session that was resumed may be as the agent starts one: what the chat
                // had asked for is asked for again.
                if self.mode.current != mode {
                    self.applied_mode = None;
                    self.applied_agent_mode = None;
                }
                if self.model.current != model {
                    self.applied_model = None;
                }
                thread.apply(
                    Incoming::Init(Init {
                        session_id: id.clone().unwrap_or_default(),
                        model: self.model.current.clone(),
                        ..Init::default()
                    }),
                    now,
                );
                self.session_id = id;
                if self.session_id.is_some() {
                    self.go_on(thread, settings, now);
                } else {
                    self.fail(
                        thread,
                        &format!("{product} did not open a session."),
                        false,
                        now,
                    );
                }
            }
            (Request::Session, Err(failure))
                if failure.auth
                    && !self.authenticated
                    && self.agent.is_cursor()
                    && self
                        .auth_methods
                        .iter()
                        .any(|method| method.terminal.is_none()) =>
            {
                // Cursor wants `authenticate` with its stored sign-in first:
                // once, then the session again. Another agent's method may
                // open a browser: it waits for the person to pick it.
                self.authenticated = true;
                self.replaying = false;
                let method = self
                    .auth_methods
                    .iter()
                    .find(|method| method.terminal.is_none())
                    .map(|method| method.id.clone())
                    .unwrap_or_default();
                self.request(
                    Request::Authenticate,
                    "authenticate",
                    json!({ "methodId": method }),
                );
            }
            (Request::McpResume(_), Ok(result)) => {
                self.mcp_note = None;
                self.mcp_before = None;
                self.answered(Request::Session, Ok(result), thread, settings, now);
            }
            (Request::McpResume(session), Err(failure)) => {
                // Refused: the agent keeps the servers it has, and the chat goes on.
                log::info!(
                    "acp: {product} did not resume with new MCP servers: {}",
                    failure.message
                );
                self.opening = false;
                self.continuing = None;
                self.session_id = Some(session);
                // The statuses say what the agent runs: the list it had.
                if let Some(before) = self.mcp_before.take() {
                    self.mcp = before;
                }
                self.mcp_note = Some(format!("Applies to {product}'s next chat"));
                self.go_on(thread, settings, now);
            }
            (Request::Session, Err(failure)) => {
                self.opening = false;
                self.replaying = false;
                if failure.auth {
                    self.signed_in = Some(false);
                }
                let message = if failure.auth {
                    format!("Sign in to {product} to chat. ({})", failure.message)
                } else {
                    failure.message
                };
                self.fail(thread, &message, failure.auth, now);
            }
            (Request::Prompt, Ok(result)) => {
                let stop = field(&result, "stopReason").to_string();
                self.end_turn(thread, &stop, now);
            }
            (Request::Prompt, Err(failure)) => {
                if failure.auth {
                    self.signed_in = Some(false);
                }
                self.say_error(thread, &failure.message, failure.auth, now);
                self.end_turn(thread, "", now);
            }
            (Request::Configure(change), Ok(result)) => {
                if result.get("configOptions").is_some() {
                    self.read_settings(&result);
                }
                // The effort and fast mode waited for it.
                if matches!(change, Change::Model { .. }) {
                    self.configure(settings);
                }
            }
            (Request::Configure(change), Err(failure)) => {
                // Put back, so that the next message asks for it again.
                let needed = match change {
                    Change::Mode { was } => {
                        self.mode.current = was;
                        self.applied_mode = None;
                        self.applied_agent_mode = None;
                        true
                    }
                    Change::Model { was, named: true } => {
                        self.model.current = was;
                        self.applied_model = None;
                        true
                    }
                    // The effort and fast mode are asked of the model it stays on.
                    Change::Model { named: false, .. } => {
                        self.configure(settings);
                        false
                    }
                    // The menu shows what the agent runs with: as before, or as it said since.
                    Change::Effort { was, asked } => {
                        if let Some(effort) = &mut self.effort
                            && effort.current == asked
                        {
                            effort.current = was;
                        }
                        false
                    }
                    Change::Fast { was } => {
                        if let Some((_, on)) = &mut self.fast {
                            *on = was;
                        }
                        false
                    }
                };
                let waits = !self.turn_active && !self.queued.is_empty();
                if needed && waits {
                    self.fail(thread, &failure.message, false, now);
                } else {
                    thread.push_notice(Level::Error, failure.message);
                }
            }
            (Request::Authenticate, Ok(_)) => {
                if std::mem::take(&mut self.signing_in) {
                    // The person signed in: the message that failed goes again.
                    self.signed_in = Some(true);
                    if let Some((text, attachments)) = thread.retry_last_user(now) {
                        self.queued.push((thread.last_message(), text, attachments));
                    }
                }
                // The session, again.
                self.opening = false;
                self.flush(settings);
            }
            (Request::Authenticate, Err(failure)) if self.signing_in => {
                self.signing_in = false;
                self.signed_in = Some(false);
                self.sign_in_failure = Some(failure.message.clone());
                self.say_error(
                    thread,
                    &format!("Sign in to {product} to chat. ({})", failure.message),
                    true,
                    now,
                );
            }
            (Request::Authenticate, Err(failure)) => {
                self.opening = false;
                self.signed_in = Some(false);
                self.fail(
                    thread,
                    &format!("Sign in to {product} to chat. ({})", failure.message),
                    true,
                    now,
                );
            }
        }
        self.after_turn(thread, settings, now);
    }

    /// Sends what waits for the session that is open now, or ends the turn that the person
    /// stopped while it was being opened.
    fn go_on(&mut self, thread: &mut Thread, settings: &Settings, now: Instant) {
        if self.stop_wanted {
            self.stop_wanted = false;
            self.queued.clear();
            self.turn_active = true;
            self.end_turn(thread, "cancelled", now);
            return;
        }
        self.flush(settings);
    }

    /// The modes and the models a session answer (or a config update) lists.
    fn read_settings(&mut self, result: &Value) {
        let options = result.get("configOptions").and_then(Value::as_array);
        let by_category = |category: &str| {
            options.into_iter().flatten().find(|option| {
                field(option, "category") == category && field(option, "type") != "boolean"
            })
        };
        let values = |option: &Value| -> Vec<ModelInfo> {
            let mut out = Vec::new();
            for entry in option
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                // Grouped options: each group's in turn.
                let inner: Vec<&Value> = match entry.get("options").and_then(Value::as_array) {
                    Some(grouped) => grouped.iter().collect(),
                    None => vec![entry],
                };
                for value in inner {
                    let id = field(value, "value");
                    if id.is_empty() {
                        continue;
                    }
                    out.push(ModelInfo {
                        value: id.to_string(),
                        name: match field(value, "name") {
                            "" => id.to_string(),
                            name => name.to_string(),
                        },
                        description: field(value, "description").to_string(),
                        ..ModelInfo::default()
                    });
                }
            }
            out
        };
        if let Some(option) = by_category("mode") {
            self.mode = Setting {
                config: Some(field(option, "id").to_string()),
                current: field(option, "currentValue").to_string(),
                values: values(option),
            };
        } else if let Some(modes) = result.get("modes").filter(|modes| !modes.is_null()) {
            self.mode = Setting {
                config: None,
                current: field(modes, "currentModeId").to_string(),
                values: modes
                    .get("availableModes")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|mode| ModelInfo {
                        value: field(mode, "id").to_string(),
                        name: field(mode, "name").to_string(),
                        description: field(mode, "description").to_string(),
                        ..ModelInfo::default()
                    })
                    .filter(|mode| !mode.value.is_empty())
                    .collect(),
            };
        }
        let model = if let Some(option) = by_category("model") {
            Some(Setting {
                config: Some(field(option, "id").to_string()),
                current: field(option, "currentValue").to_string(),
                values: values(option),
            })
        } else {
            // The earlier `models` field, before config options.
            result
                .get("models")
                .filter(|models| !models.is_null())
                .map(|models| Setting {
                    config: None,
                    current: field(models, "currentModelId").to_string(),
                    values: models
                        .get("availableModels")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .map(|model| ModelInfo {
                            value: field(model, "modelId").to_string(),
                            name: field(model, "name").to_string(),
                            description: field(model, "description").to_string(),
                            ..ModelInfo::default()
                        })
                        .filter(|model| !model.value.is_empty())
                        .collect(),
                })
        };
        // A list of config options is the whole of them: what it no longer
        // lists (another model takes no effort) leaves the menu.
        if options.is_some() {
            let effort = by_category("thought_level").map(|option| Setting {
                config: Some(field(option, "id").to_string()),
                current: field(option, "currentValue").to_string(),
                values: values(option),
            });
            let fast = options.into_iter().flatten().find_map(|option| {
                (field(option, "category") == "speed" && field(option, "type") == "boolean").then(
                    || {
                        let on = option.get("currentValue").and_then(Value::as_bool) == Some(true);
                        (field(option, "id").to_string(), on)
                    },
                )
            });
            // Another model's are as the agent starts it: what the person picked is asked for
            // again. Cursor names an effort in a model's id: "kimi-k3[reasoning=medium]".
            let now_on = model.as_ref().unwrap_or(&self.model).current.as_str();
            let now_on = crate::bare_model_id(now_on);
            let anew = self.options_of.as_deref() != Some(now_on);
            if anew || self.effort.is_none() {
                // Where the agent kept the pick, its own is the one it had before.
                let listed = effort.as_ref().map(|effort| effort.current.clone());
                if self.applied_effort.take() != listed {
                    self.own_effort = listed;
                }
            }
            if anew || self.fast.is_none() {
                self.applied_fast = None;
            }
            self.options_of = Some(now_on.to_owned());
            self.effort = effort;
            self.fast = fast;
        }
        if let Some(model) = model {
            if self.initial_model.is_none() && !model.current.is_empty() {
                self.initial_model = Some(model.current.clone());
            }
            if !model.values.is_empty() {
                remember_models(&self.agent.id, &model.values, self.initial_model.as_deref());
            }
            self.model = model;
            self.models_changed = true;
        }
    }

    /// Ends the turn whose model the agent does not offer: nothing was sent to it.
    pub fn refuse_the_model(&mut self, thread: &mut Thread, now: Instant) {
        if let Some(why) = self.no_model.take() {
            self.fail(thread, &why.to_string(), false, now);
        }
    }

    /// Ends the turn the person stopped while its message waited for a changed setting.
    fn stop_unsent(&mut self, thread: &mut Thread, now: Instant) {
        if self.stop_wanted && !self.turn_active && !self.opening && self.configuring() {
            self.queued.clear();
            self.turn_active = true;
            self.end_turn(thread, "cancelled", now);
        }
    }

    /// The turn in flight cannot go on: says why and ends it.
    fn fail(&mut self, thread: &mut Thread, why: &str, sign_in: bool, now: Instant) {
        self.queued.clear();
        self.say_error(thread, why, sign_in, now);
        self.turn_active = true;
        self.end_turn(thread, "", now);
    }

    /// An error as a notice in the thread (once).
    fn say_error(&mut self, thread: &mut Thread, why: &str, sign_in: bool, now: Instant) {
        if self.turn_failed.as_deref() == Some(why) {
            return;
        }
        thread.apply(
            Incoming::Assistant(AssistantMessage {
                id: String::new(),
                blocks: vec![Block::Text(why.to_string())],
                parent_tool_use_id: None,
                error: Some(
                    if sign_in {
                        "authentication_failed"
                    } else {
                        "api_error"
                    }
                    .into(),
                ),
                context_tokens: None,
            }),
            now,
        );
        self.turn_failed = Some(why.to_string());
    }

    /// The running prompt ended with `stop` (`end_turn`, `cancelled`, …;
    /// empty: it failed, and said why).
    fn end_turn(&mut self, thread: &mut Thread, stop: &str, now: Instant) {
        if !self.turn_active {
            return;
        }
        self.turn_active = false;
        self.stop_wanted = false;
        for (key, ask) in std::mem::take(&mut self.asks) {
            let answer = cancelled(&ask.kind);
            self.respond(&ask.id, answer);
            thread.apply(Incoming::ControlCancel { request_id: key }, now);
        }
        let effects = self.translator.close();
        self.apply(effects, thread, now);
        // The point after the turn, where the agent named one.
        if let (Some(cursor), Some(session)) =
            (self.turn_points.end.take(), self.session_id.as_deref())
        {
            thread.add_mark(thread.last_entry(), session, &cursor);
        }
        if std::mem::take(&mut self.build_plan) && stop != "cancelled" {
            self.build_now = true;
        }
        let product = self.agent.name.clone();
        let error = self.turn_failed.take().or(match stop {
            "max_tokens" => Some("The reply reached its length limit.".to_string()),
            "max_turn_requests" => Some(format!(
                "{product} reached its limit of steps for one turn."
            )),
            "refusal" => Some(format!("{product} declined to go on.")),
            _ => None,
        });
        thread.apply(
            Incoming::Result(TurnResult {
                subtype: if error.is_some() {
                    "error_during_execution".into()
                } else {
                    "success".into()
                },
                is_error: error.is_some(),
                text: error.unwrap_or_default(),
                ..TurnResult::default()
            }),
            now,
        );
    }

    /// A message that waited for the turn starts a turn of its own.
    fn after_turn(&mut self, thread: &mut Thread, settings: &Settings, now: Instant) {
        if !self.turn_active && !self.queued.is_empty() && self.session_id.is_some() {
            thread.begin_turn(now);
            self.flush(settings);
        }
    }

    /// The agent told something.
    fn notified(&mut self, method: &str, params: &Value, thread: &mut Thread, now: Instant) {
        match method {
            "session/update" => {
                let Some(update) = params.get("update") else {
                    return;
                };
                if self.replaying {
                    return;
                }
                self.note_said(update);
                match field(update, "sessionUpdate") {
                    "cursor_update" => self.cursor(update, thread),
                    "available_commands_update" => {
                        self.commands = update
                            .get("availableCommands")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .map(|command| SlashCommand {
                                name: field(command, "name").trim_start_matches('/').to_string(),
                                description: field(command, "description").to_string(),
                                argument_hint: command
                                    .get("input")
                                    .map(|input| field(input, "hint").to_string())
                                    .unwrap_or_default(),
                            })
                            .filter(|command| !command.name.is_empty())
                            .collect();
                        self.commands_changed = true;
                    }
                    "current_mode_update" => {
                        let current = field(update, "currentModeId").to_string();
                        self.agent_switched_mode(current);
                    }
                    "config_option_update" => {
                        let before = self.mode.current.clone();
                        self.read_settings(update);
                        if self.mode.current != before {
                            let current = self.mode.current.clone();
                            self.agent_switched_mode(current);
                        }
                    }
                    _ => {
                        let effects = self.translator.update(update);
                        self.apply(effects, thread, now);
                    }
                }
            }
            "cursor/update_todos" if self.agent.is_cursor() => {
                let incoming: Vec<Value> = params
                    .get("todos")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if params.get("merge").and_then(Value::as_bool) == Some(true) {
                    for todo in incoming {
                        let id = field(&todo, "id").to_string();
                        match self
                            .todos
                            .iter_mut()
                            .find(|known| !id.is_empty() && field(known, "id") == id)
                        {
                            Some(known) => *known = todo,
                            None => self.todos.push(todo),
                        }
                    }
                } else {
                    self.todos = incoming;
                }
                let entries: Vec<Value> = self
                    .todos
                    .iter()
                    .filter(|todo| field(todo, "status") != "cancelled")
                    .cloned()
                    .collect();
                let effects = self.translator.plan(Some(&Value::Array(entries)));
                self.apply(effects, thread, now);
            }
            _ => log::debug!("{}: {method}", self.agent.id),
        }
    }

    /// Keeps the id of what the agent said or did in the running turn, which a cursor after it
    /// names.
    fn note_said(&mut self, update: &Value) {
        let id = match field(update, "sessionUpdate") {
            "agent_message_chunk" | "agent_thought_chunk" => field(update, "messageId"),
            "tool_call" | "tool_call_update" => field(update, "toolCallId"),
            _ => return,
        };
        // Said, even without an id: a cursor named after this comes after it.
        let id = if id.is_empty() { "-" } else { id };
        if !self.turn_points.said.iter().any(|said| said == id) {
            self.turn_points.said.push(id.to_string());
        }
    }

    /// A fork cursor the agent named during a turn: the point before the message the turn's prompt
    /// carried, or after what the agent said in the turn, placed once the turn ends. A cursor no
    /// fork can start from is not kept.
    fn cursor(&mut self, update: &Value, thread: &mut Thread) {
        let Some(cursor) = updates::fork_cursor(update) else {
            return;
        };
        let Some(session) = self.session_id.clone() else {
            return;
        };
        // After something the agent said in this turn (or, naming nothing, once it said
        // anything): the turn's end. Otherwise the point is before the turn's message: the
        // person's message itself, or what came before it (the turn before).
        let said = !self.turn_points.said.is_empty();
        let in_turn = match &cursor.message {
            Some(message) => self.turn_points.said.contains(message),
            None => said,
        };
        if cursor.after_message {
            // Just after the turn's message: its end only while the agent said nothing
            // (a later cursor after its reply takes its place); otherwise a point between
            // the message and its reply, which no going back keeps.
            if !said {
                self.turn_points.end = Some(cursor.id);
            }
        } else if !cursor.before_message && in_turn {
            self.turn_points.end = Some(cursor.id);
        } else if let Some(prompt) = self.turn_points.prompt {
            let before = thread.entry_before(prompt);
            thread.add_mark(before, &session, &cursor.id);
        }
    }

    fn agent_switched_mode(&mut self, current: String) {
        if current.is_empty() {
            return;
        }
        self.mode.current = current.clone();
        if !self.agent.is_cursor() {
            self.agent_mode_changed = Some(current.clone());
            self.applied_agent_mode = Some(current);
            return;
        }
        let mode = match current.as_str() {
            "plan" | "architect" => PermissionMode::Plan,
            "ask" => PermissionMode::AcceptEdits,
            // Agent mode, asking or not as the chat had it.
            _ if self.applied_mode == Some(PermissionMode::Bypass) => return,
            _ => PermissionMode::Ask,
        };
        if self.applied_mode == Some(mode) {
            return;
        }
        self.applied_mode = Some(mode);
        self.mode_changed = Some(mode);
    }

    /// The agent asked something: most of it is the person's to answer.
    fn asked(
        &mut self,
        method: &str,
        id: &Value,
        params: &Value,
        thread: &mut Thread,
        settings: &Settings,
    ) {
        let key = ask_key(id);
        let (request, kind) = match method {
            "session/request_permission" => {
                let tool_call = params.get("toolCall").unwrap_or(&Value::Null);
                let options: Vec<(String, String)> = params
                    .get("options")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|option| {
                        (
                            field(option, "optionId").to_string(),
                            field(option, "kind").to_string(),
                        )
                    })
                    .filter(|(id, _)| !id.is_empty())
                    .collect();
                // "Run everything" answers every request itself.
                let unasked = settings.mode == PermissionMode::Bypass;
                if unasked && let Some(allow) = option(&options, &["allow_once", "allow_always"]) {
                    self.respond(
                        id,
                        json!({ "outcome": { "outcome": "selected", "optionId": allow } }),
                    );
                    return;
                }
                let (tool_name, input) = self.translator.requested(tool_call);
                let always = option(&options, &["allow_always"]);
                // Why it asks ("Not in allowlist: sed, wc").
                let why: Vec<&str> = tool_call
                    .get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|item| item.get("content"))
                    .filter_map(|block| block.get("text").and_then(Value::as_str))
                    .filter(|text| !text.trim().is_empty())
                    .collect();
                (
                    PermissionRequest {
                        tool_name,
                        input,
                        tool_use_id: Some(field(tool_call, "toolCallId").to_string())
                            .filter(|id| !id.is_empty()),
                        title: Some(field(tool_call, "title").to_string())
                            .filter(|title| !title.is_empty()),
                        description: Some(why.join("\n")).filter(|why| !why.is_empty()),
                        suggestions: always.map(Value::String).into_iter().collect(),
                        agent_id: None,
                    },
                    AskKind::Permission { options },
                )
            }
            "cursor/create_plan" if self.agent.is_cursor() => {
                let mut plan = String::new();
                if !field(params, "name").is_empty() {
                    plan.push_str(&format!("## {}\n\n", field(params, "name")));
                }
                if !field(params, "overview").is_empty() {
                    plan.push_str(&format!("{}\n\n", field(params, "overview")));
                }
                plan.push_str(field(params, "plan"));
                (
                    PermissionRequest {
                        tool_name: "ExitPlanMode".into(),
                        input: json!({ "plan": plan.trim_end() }),
                        // The plan's own step in the thread.
                        tool_use_id: Some(field(params, "toolCallId").to_string())
                            .filter(|id| !id.is_empty()),
                        title: None,
                        description: None,
                        suggestions: Vec::new(),
                        agent_id: None,
                    },
                    AskKind::Plan,
                )
            }
            "cursor/ask_question" if self.agent.is_cursor() => {
                let asked: Vec<&Value> = params
                    .get("questions")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .collect();
                let questions: Vec<Question> = asked
                    .iter()
                    .map(|question| Question {
                        id: field(question, "id").to_string(),
                        prompt: field(question, "prompt").to_string(),
                        options: question
                            .get("options")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .map(|option| {
                                (
                                    field(option, "id").to_string(),
                                    field(option, "label").to_string(),
                                )
                            })
                            .collect(),
                    })
                    .collect();
                let shown: Vec<Value> = asked
                    .iter()
                    .zip(&questions)
                    .map(|(question, known)| {
                        json!({
                            "question": known.prompt,
                            "header": field(params, "title"),
                            "multiSelect": question.get("allowMultiple").and_then(Value::as_bool) == Some(true),
                            "options": known
                                .options
                                .iter()
                                .map(|(_, label)| json!({ "label": label, "description": "" }))
                                .collect::<Vec<_>>(),
                        })
                    })
                    .collect();
                (
                    PermissionRequest {
                        tool_name: "AskUserQuestion".into(),
                        input: json!({ "questions": shown }),
                        tool_use_id: None,
                        title: None,
                        description: None,
                        suggestions: Vec::new(),
                        agent_id: None,
                    },
                    AskKind::Questions { questions },
                )
            }
            _ => {
                self.refuse(id, method);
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

/// The first offered option of the first of `kinds` there is.
fn option(options: &[(String, String)], kinds: &[&str]) -> Option<String> {
    kinds.iter().find_map(|kind| {
        options
            .iter()
            .find(|(_, offered)| offered == kind)
            .map(|(id, _)| id.clone())
    })
}

/// The chat's name for an agent request (its JSON-RPC id may be a number or
/// a string).
fn ask_key(id: &Value) -> String {
    match id {
        Value::String(id) => format!("acp-{id}"),
        other => format!("acp-{other}"),
    }
}

/// The models each ACP agent listed last, by its id, for chats that have not
/// opened a session yet (a model menu should not wait for the first message):
/// an agent's models, and the one it chose itself.
type Listed = (String, Vec<ModelInfo>, Option<String>);

static LISTED: Mutex<Vec<Listed>> = Mutex::new(Vec::new());

fn remember_models(id: &str, models: &[ModelInfo], current: Option<&str>) {
    let mut listed = LISTED.lock().unwrap_or_else(|error| error.into_inner());
    listed.retain(|(other, _, _)| other != id);
    listed.push((id.to_string(), models.to_vec(), current.map(str::to_string)));
}

/// The models `agent` listed last in this run of the app, and the one it
/// chose itself.
pub(crate) fn remembered_models(agent: Agent) -> Option<(Vec<ModelInfo>, Option<String>)> {
    remembered_models_of(agent.as_str())
}

/// The models the agent `id` listed last in this run of the app, and the one
/// it chose itself.
pub fn remembered_models_of(id: &str) -> Option<(Vec<ModelInfo>, Option<String>)> {
    LISTED
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .iter()
        .find(|(other, _, _)| other == id)
        .map(|(_, models, current)| (models.clone(), current.clone()))
}

/// The entry that stands for the agent's own choice of model.
pub(crate) fn default_entry(agent: Agent, stands_for: Option<&str>) -> ModelInfo {
    default_entry_named(agent.product(), stands_for)
}

/// [`default_entry`] for an agent by its name ("Gemini CLI").
pub fn default_entry_named(product: &str, stands_for: Option<&str>) -> ModelInfo {
    ModelInfo {
        value: "default".into(),
        name: "Default".into(),
        description: match stands_for {
            Some(model) => format!("{model} · The model {product} is set to use"),
            None => format!("The model {product} is set to use"),
        },
        ..ModelInfo::default()
    }
}

#[cfg(test)]
mod tests;
