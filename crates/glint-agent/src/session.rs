//! One chat: a [`Thread`] and the agent's process behind it — Claude Code's
//! CLI, Codex's server ([`crate::codex`]), or an ACP agent such as Cursor's
//! ([`crate::acp`]).
//!
//! The process starts with the first message (opening the chat costs nothing)
//! and is restarted, resuming the same session, if it ended. Everything here is
//! cheap enough for the UI thread; the process works on its own threads and
//! wakes the UI through [`Session::signal`].

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::acp;
use crate::agent::Agent;
use crate::attachment::{self, Attachment};
use crate::auth::LoginEvent;
use crate::codex;
use crate::goal::{CommandNote, GoalLine};
use crate::mcp::handover::{self, Given};
use crate::mcp::question::Answer;
use crate::mcp::status::{self, ServerStatus, State};
use crate::mcp::{McpSignIn, McpSignInStep};
use crate::mode::PermissionMode;
use crate::models::{
    ModelInfo, NoModel, SlashCommand, bare_model_id, claude_models, default_models, model_named,
    name_from_id,
};
use crate::process::{Process, ProcessEvent, Signal, SpawnOptions};
use crate::protocol::{self, Control, Decision, Incoming, Refusal};
use crate::queue::{FollowUp, Queue, Queued, Went};
use crate::rewind::{FilesAnswer, FilesError, ForkPoint, Found, How, Plan, Rewound, WhyNot};
use crate::side::Side;
use crate::skills::{self, Skill};
use crate::thread::{EntryId, Level, Thread};
use crate::ultracode::{self, Applied, NoUltracode, Ultracode};
use crate::worktree::ChatWorktree;

/// The models Claude Code listed last in this run of the app, for chats that
/// have not started theirs yet (a model menu should not wait for the first
/// message).
static LISTED: std::sync::Mutex<Option<Vec<ModelInfo>>> = std::sync::Mutex::new(None);

/// The model `model` names among `models` (what the agent listed) and, for
/// Claude Code, its catalogue.
fn model_info(agent: Agent, models: &[ModelInfo], model: &str) -> Option<ModelInfo> {
    // The catalogue is Claude's.
    let catalogue = match agent {
        Agent::Claude => {
            let (current, more) = claude_models(models);
            [current, more].concat()
        }
        Agent::Codex | Agent::Cursor | Agent::Added(_) => Vec::new(),
    };
    models
        .iter()
        .cloned()
        .chain(catalogue)
        .find(|info| info.value == model)
}

/// The id of the model `name` names for `agent`, as far as this run of the app knows its
/// models. A name nothing is known of comes back as it is: Claude Code and Codex refuse a wrong
/// one themselves, and an ACP agent that has listed no models yet is asked when its session
/// opens ([`Session::set_named_model`]). An ACP agent that has listed them has no other.
pub fn choose_model(agent: Agent, name: &str) -> Result<String, NoModel> {
    let name = name.trim();
    if name.is_empty() || name.eq_ignore_ascii_case("default") {
        return Ok("default".into());
    }
    if agent.speaks_acp() {
        let Some((models, _)) = acp::remembered_models(agent) else {
            return Ok(name.to_owned());
        };
        return match model_named(&models, name) {
            Some(model) => Ok(model.value.clone()),
            None => Err(NoModel::new(agent.product(), name, &models)),
        };
    }
    let mut models = known_models(agent);
    if agent == Agent::Claude {
        let (current, more) = claude_models(&models);
        models.extend(current);
        models.extend(more);
    }
    Ok(model_named(&models, name).map_or_else(|| name.to_owned(), |model| model.value.clone()))
}

/// What `model` (an alias or an id `agent` takes) is called: "Opus 5.5",
/// "GPT-5.5"; "Default" for the agent's own choice. A Codex or Cursor model
/// is named as their CLI listed it last in this run of the app, else by its
/// id.
pub fn model_title(agent: Agent, model: &str) -> String {
    if model.is_empty() || model == "default" {
        return "Default".into();
    }
    model_info(agent, &known_models(agent), model)
        .map(|info| info.title())
        .unwrap_or_else(|| name_from_id(model))
}

/// The models `agent` offers as far as this run of the app knows: the ones
/// Claude Code, Codex's server or an ACP agent listed last (before they listed
/// any: Claude Code's usual aliases, only the others' Default).
pub fn known_models(agent: Agent) -> Vec<ModelInfo> {
    match agent {
        Agent::Claude => LISTED
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
            .unwrap_or_else(default_models),
        Agent::Codex => codex_models(codex::remembered_models()),
        Agent::Cursor | Agent::Added(_) => acp_models(agent, acp::remembered_models(agent)),
    }
}

/// What a Codex chat offers before (and after) its server listed the models:
/// Codex's own choice, then the models of the last list.
fn codex_models(listed: Option<(Vec<ModelInfo>, Option<String>)>) -> Vec<ModelInfo> {
    let (models, stands_for) = listed.unwrap_or_default();
    // The default's row names the model it stands for.
    let name = stands_for.and_then(|id| {
        models
            .iter()
            .find(|model| model.value == id)
            .map(|model| model.name.clone())
            .or(Some(id))
    });
    std::iter::once(codex::default_entry(name.as_deref()))
        .chain(models)
        .collect()
}

/// What the chat says to an ACP agent whose plan the person approved.
const BUILD_PLAN: &str = "Build the plan.";

/// What an ACP agent's chat offers: the agent's own choice, then the models
/// it listed (in this session, or last in this run of the app).
fn acp_models(agent: Agent, listed: Option<(Vec<ModelInfo>, Option<String>)>) -> Vec<ModelInfo> {
    let (models, stands_for) = listed.unwrap_or_default();
    let name = stands_for.as_ref().and_then(|id| {
        models
            .iter()
            .find(|model| &model.value == id)
            .map(|model| model.name.clone())
            .or(Some(id.clone()))
    });
    // Default is the agent's own choice ("Auto"): not listed twice.
    std::iter::once(acp::default_entry(agent, name.as_deref()))
        .chain(
            models
                .into_iter()
                .filter(|model| Some(&model.value) != stands_for.as_ref()),
        )
        .collect()
}

/// One reply reserved in its thread while the process writes the line.
pub struct QuestionWrite {
    receipt: std::sync::Arc<crate::process::WriteReceipt>,
    ticket: u64,
    allowed: bool,
}

/// The result of writing a reserved question, tied to the original ticket.
pub struct WrittenQuestion {
    ticket: u64,
    allowed: bool,
    written: bool,
}

impl QuestionWrite {
    /// Waits for the process thread without blocking the UI.
    pub async fn wait(self) -> WrittenQuestion {
        WrittenQuestion {
            ticket: self.ticket,
            allowed: self.allowed,
            written: self.receipt.written().await,
        }
    }
}

pub struct Session {
    task_env: Vec<(String, String)>,
    /// `task_env` names a folder on the chat's other machine ([`Session::set_task_there`]).
    task_there: bool,
    agent: Agent,
    thread: Thread,
    /// Claude Code's CLI.
    process: Option<Process>,
    /// Codex's server.
    codex: Option<codex::Client>,
    /// An ACP agent (Cursor's).
    acp: Option<acp::Client>,
    signal: Arc<Signal>,
    program: String,
    cwd: PathBuf,
    mode: PermissionMode,
    /// The request that switches a running Claude Code to `mode`, and the
    /// mode to go back to if it is refused.
    mode_request: Option<(String, PermissionMode)>,
    model: String,
    /// `model` was named by whoever started the chat, not picked from the menu: an ACP agent
    /// that does not offer it runs no turn ([`Session::set_named_model`]).
    model_named: bool,
    models: Vec<ModelInfo>,
    /// The mode picked from an ACP agent's own (not Cursor's, whose menu is
    /// `mode`); `None`: as the agent has it.
    agent_mode: Option<String>,
    commands: Vec<SlashCommand>,
    /// A recorded session to continue (before this process has its own id).
    resume: Option<String>,
    next_request: u64,
    initialize_request: Option<String>,
    /// Claude Code could not be started (not installed, a bad path): asking
    /// for its commands does not try again; a message does.
    start_failed: bool,
    effort: Option<String>,
    /// Ultracode: what the chat asks for, and what Claude Code confirmed.
    ultracode: Ultracode,
    /// The subagents the running Claude Code works with, by their tasks: Stop ends those too.
    agents: std::collections::BTreeSet<String>,
    /// Those of them that work in the background, when this Claude Code says so (an older one
    /// does not).
    background: Option<Vec<String>>,
    /// The `stop_task` requests under way, each with the `Workflow` call it is for.
    stops: Vec<(String, String)>,
    /// Fast mode (the CLI's `fastMode`, for this session) as picked in this chat; `None`: as
    /// the agent has it.
    fast: Option<bool>,
    /// A setting changed that only a new process takes.
    restart_when_idle: bool,
    /// How an added agent starts, once the chat found it ([`Session::set_launch`]).
    launch: Option<acp::launch::Launch>,
    /// The git worktree the chat works in; `None`: the project folder.
    worktree: Option<ChatWorktree>,
    /// What a project's main chat, or a chat it started, is told besides.
    told: Option<crate::main_chat::Told>,
    /// Rules the person chose Always Allow for in this chat, given to each later start of
    /// Claude Code ([`SpawnOptions::allowed`]).
    allowed: Vec<String>,
    /// Folders the person chose Always Allow for in this chat ([`SpawnOptions::allowed_dirs`]).
    allowed_dirs: Vec<String>,
    /// MCP servers: what this chat gives its agent, what the agent reports, and a sign-in under
    /// way.
    mcp: McpState,
    /// Where the chat's next session starts, once it went back or was forked: let go of when the
    /// agent reports the new session.
    fork: Option<ForkPoint>,
    /// The `rewind_files` request Claude Code has yet to answer, and whether it was a dry run.
    files_request: Option<(String, bool)>,
    /// Its answer, for [`Session::take_files_answer`].
    files_answer: Option<FilesAnswer>,
    /// The person's messages sent while a turn ran, waiting for it to end.
    queue: Queue,
    /// Another chat's history to go in front of the person's first message here, and the message it
    /// went with once it went (a retry after a sign-in sends it again with it).
    carried: Option<String>,
    /// The skills read for this chat, for the commands its agent does not know.
    skills: Vec<Skill>,
    carried_sent: Option<(EntryId, String)>,
    /// The account the agent runs with; `None`: its default profile.
    profile: Option<crate::Profile>,
    /// Codex's rollout file of the chat's thread, as its server last named it.
    rollout: Option<PathBuf>,
    /// The rollout file the next `thread/resume` names, after the chat moved to another account.
    resume_path: Option<PathBuf>,
    /// A session the chat no longer resumes: it moved to another account whose folder could not
    /// take it, and starts a new one there with the history carried.
    abandoned: Option<String>,
    /// Another machine the agent runs on; `None`: this one.
    remote: Option<crate::remote::Remote>,
    /// The connection to that machine was lost: its `ssh` ended with 255.
    lost: bool,
    /// What `/review` compares with in a worktree chat, and the git that is asked.
    review_base: Option<String>,
    git: crate::checkpoint::Git,
    /// The questions asked beside the chat, and the request that Claude Code has yet to answer: its
    /// id, and the question's number.
    side: Side,
    side_request: Option<(String, u64)>,
    /// What is done about the goal's end.
    goal: goal::GoalWork,
    /// How the agent of an ordinary chat on another machine stands there; `None` for a chat here,
    /// and for a task's, wherever it runs.
    link: Option<Box<link::Link>>,
}

/// How a Codex chat runs now, with the thread it continues: a macro, so that it borrows only
/// the fields it names and the client and the thread can change beside it.
macro_rules! codex_settings {
    ($session:expr, $resume:expr) => {
        codex::Settings {
            cwd: codex_cwd(&$session.cwd, $session.remote.as_ref()),
            mode: $session.mode,
            model: &$session.model,
            effort: $session.effort.as_deref(),
            resume: $resume,
            resume_path: $session.resume_path.as_deref(),
            fork: fork_of(&$session.fork),
            worktree: $session.worktree.as_ref(),
            told: $session.told.as_ref(),
            mcp: codex_servers(&$session.mcp.given.servers, $session.remote.as_ref()),
        }
    };
}

mod goal;
mod link;
// After the macro it uses.
mod side;

pub use goal::GoalClearing;

/// A chat's MCP servers.
#[derive(Default)]
struct McpState {
    /// The servers this chat gives its agent, and those it does not, with why
    /// ([`Session::set_mcp`]).
    given: Given,
    /// What the agent last reported about each server.
    statuses: Vec<ServerStatus>,
    /// Claude Code requests about MCP servers awaiting its answer, by request id.
    requests: Vec<(String, McpRequest)>,
    /// A sign-in to a server under way, or how the last one failed.
    sign_in: Option<McpSignIn>,
    /// Pages for the app to open.
    open: Vec<String>,
    /// When Claude Code was last asked for the servers' states.
    status_asked: Option<Instant>,
    /// Servers shown as expired in this chat without an agent (scenes).
    expired_stand_in: Vec<String>,
    /// Restart Chat was asked while a turn ran: the ACP agent is ended before the next
    /// message.
    restart_acp: bool,
}

/// What a Claude Code request about MCP servers was for.
#[derive(Clone, Debug, PartialEq)]
enum McpRequest {
    SetServers,
    Status,
    Authenticate(String),
    ClearAuth(String),
}

/// How often Claude Code is asked again for the servers' states while a sign-in waits for
/// the person to finish it in the browser (the CLI says nothing by itself when it ends).
const SIGN_IN_POLL: Duration = Duration::from_secs(2);

impl Session {
    /// A new, empty chat with Claude Code in `cwd`. `program` is the
    /// configured CLI path (empty: find `claude`).
    pub fn new(cwd: &Path, program: &str) -> Self {
        Self {
            agent: Agent::Claude,
            thread: Thread::new(),
            process: None,
            codex: None,
            acp: None,
            signal: Signal::new(),
            task_env: Vec::new(),
            task_there: false,
            program: program.to_string(),
            // Without the `\\?\` prefix a canonical Windows path has: the
            // CLI is started in this folder and told its name, and neither
            // `cmd.exe` nor the CLIs' own records take the prefixed form.
            cwd: crate::paths::plain(cwd),
            mode: PermissionMode::default(),
            mode_request: None,
            model: "default".into(),
            model_named: false,
            models: known_models(Agent::Claude),
            agent_mode: None,
            commands: Vec::new(),
            resume: None,
            next_request: 0,
            initialize_request: None,
            start_failed: false,
            effort: None,
            ultracode: Ultracode::default(),
            agents: Default::default(),
            background: None,
            stops: Vec::new(),
            fast: None,
            restart_when_idle: false,
            launch: None,
            worktree: None,
            told: None,
            allowed: Vec::new(),
            allowed_dirs: Vec::new(),
            mcp: McpState::default(),
            fork: None,
            files_request: None,
            files_answer: None,
            queue: Queue::default(),
            carried: None,
            skills: Vec::new(),
            carried_sent: None,
            profile: None,
            rollout: None,
            resume_path: None,
            abandoned: None,
            remote: None,
            lost: false,
            review_base: None,
            git: Default::default(),
            side: Side::default(),
            side_request: None,
            goal: goal::GoalWork::default(),
            link: None,
        }
    }

    /// A new, empty chat with `agent` in `cwd`. `program` is that agent's
    /// configured path (empty: find it).
    pub fn with_agent(agent: Agent, cwd: &Path, program: &str) -> Self {
        let mut session = Self::new(cwd, program);
        session.agent = agent;
        session.thread = Thread::with_agent(agent);
        if agent == Agent::Codex {
            session.models = codex_models(codex::remembered_models());
            session.commands = codex::commands::listed();
        }
        if agent.speaks_acp() {
            session.models = acp_models(agent, acp::remembered_models(agent));
        }
        session
    }

    /// A chat continuing a recorded session: `thread` holds what was said, and
    /// the next message resumes `session_id`.
    pub fn resumed(cwd: &Path, program: &str, session_id: &str, thread: Thread) -> Self {
        Self::resumed_with(Agent::Claude, cwd, program, session_id, thread)
    }

    /// A chat continuing a session `agent` recorded.
    pub fn resumed_with(
        agent: Agent,
        cwd: &Path,
        program: &str,
        session_id: &str,
        mut thread: Thread,
    ) -> Self {
        thread.set_agent(agent);
        Self {
            thread,
            resume: Some(session_id.to_string()),
            ..Self::with_agent(agent, cwd, program)
        }
    }

    /// The agent this chat talks to.
    pub fn agent(&self) -> Agent {
        self.agent
    }

    /// The account the agent runs with; `None`: the agent's default profile.
    pub fn profile(&self) -> Option<&crate::Profile> {
        self.profile.as_ref()
    }

    /// Runs the agent with `profile`'s account from its next start on. A profile of another agent
    /// is not taken. A running agent is ended: its next message starts it with the account (a
    /// chat's profile is chosen before it says anything).
    pub fn set_profile(&mut self, profile: Option<crate::Profile>) {
        if profile
            .as_ref()
            .is_some_and(|profile| profile.agent != self.agent)
        {
            return;
        }
        if profile == self.profile {
            return;
        }
        self.profile = profile;
        self.thread.forget_limits();
        self.drop_process();
        self.drop_codex();
    }

    /// The limits its agent told are of an account that is no longer signed in.
    pub fn forget_limits(&mut self) {
        self.thread.forget_limits();
    }

    /// Codex's rollout file of this chat's thread, once its server named it.
    pub fn rollout_path(&self) -> Option<&Path> {
        self.codex
            .as_ref()
            .and_then(|client| client.thread_path())
            .or(self.rollout.as_deref())
    }

    /// Goes on with another account of the same agent after a usage limit: the agent is ended and
    /// its next start runs with `profile`, resuming the same session — Claude Code by its id, from
    /// the transcript copied into the new folder; Codex by its id and its rollout file's `path`
    /// (`rollout`), which the new account reads. A profile of another agent is not taken (`false`),
    /// nor is a move while a turn or a workflow runs.
    pub fn move_to_profile(
        &mut self,
        profile: Option<crate::Profile>,
        rollout: Option<PathBuf>,
    ) -> bool {
        // A workflow would end with its Claude Code.
        if self.thread.is_working(Instant::now())
            || profile
                .as_ref()
                .is_some_and(|profile| profile.agent != self.agent)
        {
            return false;
        }
        if self.agent == Agent::Codex {
            self.resume_path = rollout.or_else(|| self.rollout_path().map(Path::to_path_buf));
        }
        self.profile = profile;
        self.thread.forget_limits();
        self.drop_process();
        self.drop_codex();
        self.initialize_request = None;
        self.mode_request = None;
        self.start_failed = false;
        true
    }

    /// Goes on with another account of the same agent when its session could not be carried there:
    /// the agent is ended and its next start runs with `profile` in a session of its own, `history`
    /// ([`crate::handoff::Handoff::history`]) in front of the next message. Refused (`false`) as
    /// [`move_to_profile`] refuses.
    ///
    /// [`move_to_profile`]: Self::move_to_profile
    pub fn move_to_profile_afresh(
        &mut self,
        profile: Option<crate::Profile>,
        history: String,
    ) -> bool {
        if !self.move_to_profile(profile, None) {
            return false;
        }
        self.abandoned = self.session_id().map(str::to_string);
        self.resume = None;
        self.resume_path = None;
        self.rollout = None;
        self.fork = None;
        self.carry_history(history);
        true
    }

    /// Runs the agent on another machine from its next start on, `None`: on this one. A running
    /// agent is ended, as a new profile ends it.
    pub fn set_remote(&mut self, remote: Option<crate::remote::Remote>) {
        if remote == self.remote {
            return;
        }
        self.remote = remote;
        self.drop_process();
        self.drop_codex();
    }

    /// The other machine the agent runs on, if it runs on one.
    pub fn remote(&self) -> Option<&crate::remote::Remote> {
        self.remote.as_ref()
    }

    /// Whether the connection to the other machine was lost and the agent has not started again
    /// since.
    pub fn lost_machine(&self) -> bool {
        self.lost
    }

    pub fn thread(&self) -> &Thread {
        &self.thread
    }

    /// Notified when [`Session::pump`] has something to do.
    pub fn signal(&self) -> Arc<Signal> {
        self.signal.clone()
    }

    /// How much Claude Code has reported that no [`Self::pump`] has applied yet. A test that
    /// needs all of a reply to be here waits for this, not for a time that a loaded machine
    /// may not keep.
    pub fn waiting(&self) -> usize {
        self.process.as_ref().map_or(0, |process| process.waiting())
    }

    /// The folder the chat works in: the project's, or its worktree.
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// The git worktree the chat works in, if it works in one.
    pub fn worktree(&self) -> Option<&ChatWorktree> {
        self.worktree.as_ref()
    }

    /// What the chat's agent is told beside Glint's other instructions from its next start on: the
    /// role of a project's main chat, and the project's memory. Only Claude Code and Codex take
    /// instructions; other agents are told nothing.
    pub fn set_told(&mut self, told: Option<crate::main_chat::Told>) {
        self.told = told;
    }

    /// Moves the chat to `cwd`, the folder of `worktree` when it is one, before it starts working
    /// there: a Worktree chat's worktree is made when its first message is sent. An agent already
    /// started for the chat (Codex and ACP agents start early, to list their models) is stopped,
    /// and the next message starts it in `cwd`. Refused (`false`) while a turn runs: the turn would
    /// never end.
    pub fn set_folder(&mut self, cwd: &Path, worktree: Option<ChatWorktree>) -> bool {
        if self.thread.is_running() {
            return false;
        }
        let cwd = crate::paths::plain(cwd);
        if cwd == self.cwd && worktree == self.worktree {
            return true;
        }
        self.cwd = cwd;
        self.worktree = worktree;
        self.drop_process();
        self.drop_codex();
        self.acp = None;
        self.initialize_request = None;
        self.mcp.statuses.clear();
        self.mcp.requests.clear();
        // A switch asked of the agent that was stopped: the next one starts in the mode.
        self.mode_request = None;
        self.start_failed = false;
        true
    }

    /// Stops the chat's agent without ending the conversation, which stays to read: its
    /// worktree is about to be removed, and no program may hold the folder (Windows
    /// refuses to delete one). A turn that runs ends as stopped.
    pub fn end_agent(&mut self) {
        let now = Instant::now();
        if self.thread.is_working(now) {
            self.thread.process_exited(None, now);
        }
        self.drop_process();
        self.goal_let_be();
        self.drop_codex();
        self.acp = None;
        self.initialize_request = None;
        self.mode_request = None;
        self.side.clear();
    }

    pub fn mode(&self) -> PermissionMode {
        self.mode
    }

    /// The chosen model (`default`, an alias or an id).
    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn models(&self) -> &[ModelInfo] {
        &self.models
    }

    pub fn commands(&self) -> &[SlashCommand] {
        &self.commands
    }

    /// The skills [`skills::read_for`] found for this chat: a message that calls one the agent does
    /// not know goes with its text.
    pub fn set_skills(&mut self, skills: Vec<Skill>) {
        self.skills = skills;
    }

    /// The skills the agent does not know itself, which Glint sends as text.
    pub fn skills(&self) -> impl Iterator<Item = &Skill> {
        self.skills.iter().filter(|skill| !self.knows(skill))
    }

    /// Whether `text` calls a command the agent has not listed: a skill, maybe, to be read
    /// ([`skills::read_for`]) before it goes.
    pub fn calls_unknown(&self, text: &str) -> bool {
        skills::called(text).is_some_and(|(name, _)| !self.lists(name))
    }

    fn lists(&self, name: &str) -> bool {
        self.commands.iter().any(|command| command.name == name)
    }

    /// Whether the agent takes `skill`'s name as a command of its own: it lists it, or it is
    /// Claude Code, which has yet to list its own (it starts with the first message). On
    /// another machine that one is started without the project's skills.
    fn knows(&self, skill: &Skill) -> bool {
        let will_list = self.agent == Agent::Claude
            && self.commands.is_empty()
            && self.remote.is_none()
            && skill.claudes;
        will_list || self.lists(&skill.name)
    }

    /// `text`, the person's message, as it goes to the agent: with the skill it calls, where
    /// the agent does not know that command itself.
    fn with_skill<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let called = skills::called(text).filter(|(name, _)| !self.lists(name));
        called
            .and_then(|(name, arguments)| {
                let skill = skills::find(&self.skills, name).filter(|skill| !self.knows(skill))?;
                Some(skill.message(text, arguments, self.remote.is_none()))
            })
            .map_or(Cow::Borrowed(text), Cow::Owned)
    }

    /// Asks the agent for its slash commands: Claude Code, which otherwise
    /// starts with the first message, starts now, as its handshake lists them.
    /// (Codex's server has none; an ACP agent lists its own as it starts.)
    pub fn list_commands(&mut self) {
        if self.agent == Agent::Claude && self.process.is_none() && !self.start_failed {
            self.ensure_started();
        }
    }

    /// Whether the agent has yet to list its slash commands: Claude Code until
    /// its handshake's answer.
    pub fn commands_pending(&self) -> bool {
        self.agent == Agent::Claude
            && self.commands.is_empty()
            && !self.start_failed
            && (self.process.is_none() || self.initialize_request.is_some())
    }

    /// The session's id on disk, once known.
    pub fn session_id(&self) -> Option<&str> {
        self.thread
            .session_id()
            .filter(|id| Some(*id) != self.abandoned.as_deref())
            .or(self.resume.as_deref())
    }

    fn request_id(&mut self) -> String {
        self.next_request += 1;
        format!("glint_{}", self.next_request)
    }

    fn control(&mut self, control: Control) -> Option<String> {
        // Only a request that goes takes a number.
        self.process.as_ref()?;
        let id = self.request_id();
        self.tell(protocol::control_line(&id, &control), None);
        // What is in effect may change with it: an answer still under way says how it was before,
        // and it is read again once this one is answered.
        if matches!(
            control,
            Control::ApplySettings(_) | Control::SetModel(_) | Control::SetPermissionMode(_)
        ) {
            self.ultracode.reading = None;
            self.ultracode.changing.push(id.clone());
        }
        Some(id)
    }

    /// Lets go of Claude Code: what it ran and what it said end with it.
    fn drop_process(&mut self) {
        if let Some(process) = self.process.take() {
            self.side_lost();
            self.ends_there(Box::new(process.ended()));
        }
        self.goal_process_ended();
        self.ultracode.process_ended();
        self.agents.clear();
        self.background = None;
        self.stops.clear();
        self.thread.workflows_ended(Instant::now());
    }

    /// Lets go of Codex's server, and of the thread beside the chat's with it.
    fn drop_codex(&mut self) {
        if let Some(client) = self.codex.take() {
            self.side_lost();
            self.ends_there(Box::new(client.into_process().ended()));
        }
    }

    /// Asks a running Claude Code what is in effect: whenever that can have changed, and when the
    /// model menu opens. The answer to this read counts, not one still under way.
    pub fn read_settings(&mut self) {
        if self.ultracode.refused
            || !self.ultracode.changing.is_empty()
            || self.initialize_request.is_some()
        {
            return;
        }
        if self.process.is_none() {
            return;
        }
        // A number of its own: a session taken up on another machine answers what an earlier Glint
        // asked it, too.
        let id = format!("glint_settings_{}", protocol::message_uuid());
        self.tell(protocol::control_line(&id, &Control::GetSettings), None);
        self.ultracode.reading = Some(id);
    }

    /// Claude Code said what is in effect, or refused: it is too old then.
    fn settings_read(&mut self, result: Result<Value, Refusal>) {
        let shown = self.ultracode();
        let installation = self.installation();
        let applied = result.ok().and_then(|answer| Applied::read(&answer));
        ultracode::note_too_old(&installation, applied.is_none());
        let Some(applied) = applied else {
            self.ultracode.refused = true;
            self.ultracode.applied = None;
            let picked = self.ultracode.picked.take();
            if shown {
                let said = match picked {
                    Some(true) => "did not turn on",
                    _ => "is off",
                };
                self.thread.push_notice(
                    Level::Info,
                    format!("Ultracode {said}: {}", NoUltracode::TooOld.because()),
                );
            }
            // An older one takes the effort only when it starts.
            if std::mem::take(&mut self.ultracode.effort_waits) {
                self.restart_when_idle = true;
            }
            return;
        };
        let why_not = self.not_applied(&applied);
        if applied.available || why_not == Some(NoUltracode::Workflows) {
            ultracode::note_workflows_off(&installation, !applied.available);
        }
        if let Some(said) = self.ultracode.read(applied, shown, why_not) {
            self.thread.push_notice(Level::Info, said);
        }
        if std::mem::take(&mut self.ultracode.effort_waits) {
            self.apply_effort();
        }
    }

    /// What keeps ultracode off where Claude Code says it is not available.
    fn not_applied(&self, applied: &Applied) -> Option<NoUltracode> {
        if applied.available {
            return None;
        }
        let model = applied.model.as_deref().unwrap_or(&self.model);
        let known = self
            .listed_model(model)
            .is_some_and(|info| info.effort_levels.iter().any(|level| level == "xhigh"));
        Some(if known {
            // The model could have it: the workflows are what is missing.
            NoUltracode::Workflows
        } else {
            // One Glint knows nothing of says nothing of the workflows either.
            let title = self.model_without_ultracode(model);
            NoUltracode::Model(title.unwrap_or_else(|| model_title(self.agent, model)))
        })
    }

    /// What is known of `model` (an alias or an id).
    fn listed_model(&self, model: &str) -> Option<ModelInfo> {
        let bare = bare_model_id(model);
        let named = |info: &&ModelInfo| {
            info.value == model
                || info
                    .resolved_id
                    .as_deref()
                    .is_some_and(|id| bare_model_id(id) == bare)
        };
        self.models
            .iter()
            .find(named)
            .cloned()
            .or_else(|| model_info(self.agent, &self.models, bare))
    }

    /// The title of `model` (an alias or an id) when its effort levels are known and lack
    /// `xhigh`, which ultracode needs.
    fn model_without_ultracode(&self, model: &str) -> Option<String> {
        let info = self.listed_model(model)?;
        if info.effort_levels.is_empty() && info.resolved_id.is_none()
            || info.effort_levels.iter().any(|level| level == "xhigh")
        {
            return None;
        }
        // "Default" says nothing of which model it is.
        Some(match (info.value.as_str(), &info.resolved_id) {
            ("default", Some(id)) => model_title(self.agent, id),
            _ => info.title(),
        })
    }

    /// Which Claude Code this chat runs, and with which account: what one says of itself
    /// holds for the chats that run the same.
    fn installation(&self) -> String {
        format!(
            "{}\n{:?}\n{:?}",
            self.program,
            self.profile.as_ref().map(|profile| &profile.id),
            self.remote.as_ref().map(|remote| &remote.name)
        )
    }

    /// Whether the chat shows ultracode on: what the running Claude Code confirmed, and before that
    /// what its start will ask for, where nothing known stops it.
    pub fn ultracode(&self) -> bool {
        if self.agent != Agent::Claude {
            return false;
        }
        match &self.ultracode.applied {
            Some(applied) => applied.ultracode,
            None => {
                self.ultracode
                    .choice
                    .or(self.ultracode.confirmed)
                    .unwrap_or(false)
                    && self.no_ultracode().is_none()
            }
        }
    }

    /// What the chat asks for: `None` leaves it to Claude Code's own settings.
    pub fn ultracode_choice(&self) -> Option<bool> {
        self.ultracode.choice
    }

    /// Why ultracode cannot be on in this chat; `None` where it can. Only a Claude Code chat
    /// has it at all.
    pub fn no_ultracode(&self) -> Option<NoUltracode> {
        if let Some(applied) = &self.ultracode.applied {
            return self.not_applied(applied);
        }
        if self.ultracode.refused {
            return Some(NoUltracode::TooOld);
        }
        if let Some(title) = self.model_without_ultracode(&self.model) {
            return Some(NoUltracode::Model(title));
        }
        ultracode::kept_off(&self.installation())
    }

    /// Sets what the chat asks for, without a pick of the person's: a chat that starts with
    /// the setting, or takes after another. A running Claude Code is told.
    pub fn set_ultracode_choice(&mut self, choice: Option<bool>) {
        self.changed_now();
        if self.agent != Agent::Claude || self.ultracode.choice == choice {
            return;
        }
        self.ultracode.choice = choice;
        if let Some(on) = choice {
            self.apply_ultracode(on);
        }
    }

    /// The person turned ultracode on or off. The chat shows it once Claude Code confirms,
    /// where one runs; unlike [`set_fast`](Self::set_fast) it is always sent, since a
    /// settings file may have turned on what the chat never chose.
    pub fn pick_ultracode(&mut self, on: bool) {
        self.changed_now();
        if self.agent != Agent::Claude {
            return;
        }
        self.ultracode.choice = Some(on);
        if self.apply_ultracode(on) {
            self.ultracode.picked = Some(on);
        }
    }

    /// Tells a running Claude Code; returns whether one runs that takes it.
    fn apply_ultracode(&mut self, on: bool) -> bool {
        !self.ultracode.refused
            && self
                .control(Control::ApplySettings(
                    serde_json::json!({ "ultracode": on }),
                ))
                .is_some()
    }

    /// Tells a running Claude Code the effort: with ultracode as it is, which an effort alone
    /// turns off.
    fn apply_effort(&mut self) {
        let mut settings = serde_json::json!({ "effortLevel": self.effort });
        if let Some(keep) = self.ultracode.to_keep() {
            settings["ultracode"] = keep.into();
        }
        self.control(Control::ApplySettings(settings));
    }

    /// Stops the workflow the call `tool_use_id` started (its block's Stop): its block says so
    /// until Claude Code reports the end. Returns whether it was asked.
    pub fn stop_workflow(&mut self, tool_use_id: &str) -> bool {
        if self.process.is_none() {
            return false;
        }
        let Some(task) = self.thread.stopping_workflow(tool_use_id) else {
            return false;
        };
        let Some(request) = self.control(Control::StopTask(task)) else {
            return false;
        };
        self.stops.push((request, tool_use_id.to_string()));
        true
    }

    /// Stops every workflow of the chat that runs ("Stop Workflow", and whatever stops the
    /// chat's whole work). Returns whether any was asked.
    pub fn stop_workflows(&mut self) -> bool {
        let running: Vec<String> = self
            .thread
            .running_workflows()
            .map(|(tool, _)| tool.tool_use_id.clone())
            .collect();
        let mut asked = false;
        for call in &running {
            asked |= self.stop_workflow(call);
        }
        asked
    }

    /// Whether the chat still works: a turn runs, or a workflow of it does
    /// ([`Thread::is_working`]), or subagents in the background do for its goal.
    pub fn is_working(&self) -> bool {
        self.thread.is_working(Instant::now()) || self.goal_works_behind()
    }

    /// Whether subagents of the chat work in the background: Claude Code goes on by itself
    /// when they end, though its turn is over.
    pub fn has_background_agents(&self) -> bool {
        match &self.background {
            Some(tasks) => !tasks.is_empty(),
            None => !self.agents.is_empty(),
        }
    }

    /// How the chat's ACP agent starts: Cursor by its path setting, an added
    /// agent by the launch the chat found for it (`None` until then).
    pub fn acp_agent(&self) -> Option<acp::AcpAgent> {
        match self.agent {
            Agent::Cursor => Some(acp::AcpAgent::cursor(&self.program)),
            Agent::Added(added) => self.launch.clone().map(|launch| acp::AcpAgent {
                id: added.id().to_string(),
                name: added.name().to_string(),
                start: acp::Start::Launch(launch),
            }),
            Agent::Claude | Agent::Codex => None,
        }
    }

    /// How the added agent of this chat starts ([`crate::acp::launch::resolve`]
    /// found it, its build downloaded): the next start runs it. A running
    /// agent started another way is let go, so the next message starts this.
    pub fn set_launch(&mut self, launch: acp::launch::Launch) {
        if self.launch.as_ref() == Some(&launch) {
            return;
        }
        if self.launch.is_some() && self.acp.is_some() {
            self.acp = None;
        }
        self.launch = Some(launch);
    }

    /// How the chat's added agent starts, once the chat found it.
    pub fn launch(&self) -> Option<&acp::launch::Launch> {
        self.launch.as_ref()
    }

    /// Whether the chat holds a running ACP agent: a test waits for the chat to let go
    /// of one that quit, rather than for a pause to pass (the stand-in agents are shell
    /// scripts, so only on Unix).
    #[cfg(test)]
    #[cfg(unix)]
    pub(crate) fn acp_running(&self) -> bool {
        self.acp.is_some()
    }

    /// Says `text` in the chat as an error note, which leaves a chat with no
    /// conversation blank (a chat that could not be opened again says why).
    pub fn note_error(&mut self, text: impl Into<String>) {
        self.changed_now();
        self.thread.push_notice(Level::Error, text);
    }

    /// Whether the chat's agent can start: an added agent once its launch is
    /// known; the others always (a missing CLI says so when it starts).
    pub fn can_start(&self) -> bool {
        !matches!(self.agent, Agent::Added(_)) || self.launch.is_some()
    }

    /// Bind a task to this chat only. Other projects may launch agents concurrently.
    pub fn set_task_env(&mut self, folder: &Path, role: &str) {
        let glint = glint_platform::process::task_program();
        self.set_task(folder.display().to_string(), role, false);
        self.task_env
            .push(("GLINT".into(), glint.display().to_string()));
    }

    /// Binds a chat on another machine to its task's copy there, in the folder `folder` as that
    /// machine writes it. Which program `GLINT` is there only that machine knows: it says it itself.
    pub fn set_task_there(&mut self, folder: &str, role: &str) {
        self.set_task(folder.to_owned(), role, true);
    }

    fn set_task(&mut self, folder: String, role: &str, there: bool) {
        // Picking an agent can prepare its server before the first turn. A
        // process that started without this environment must be prepared again.
        if !self.thread.is_running() {
            self.drop_codex();
            self.acp = None;
        }
        self.task_there = there;
        self.task_env = vec![
            ("GLINT_TASK".into(), folder),
            ("GLINT_ROLE".into(), role.into()),
            ("GLINT_AGENT".into(), self.agent.as_str().into()),
        ];
    }

    /// The task's variables for the machine the agent runs on; none when they are of another one.
    fn started_env(&self) -> &[(String, String)] {
        if self.remote.is_some() == self.task_there {
            &self.task_env
        } else {
            &[]
        }
    }
    fn ensure_started(&mut self) {
        if self.agent.speaks_acp() {
            if self.mcp.restart_acp && !self.thread.is_running() {
                self.mcp.restart_acp = false;
                self.acp = None;
            }
            if self.acp.is_none()
                && let Some(agent) = self.acp_agent()
            {
                self.acp = Some(acp::Client::start_with_env(
                    agent,
                    &self.cwd,
                    self.signal.clone(),
                    self.started_env(),
                ));
            }
            return;
        }
        // A chat whose machine Glint no longer knows starts nothing here in its place.
        if self.link.is_some() && self.remote.is_none() {
            return;
        }
        if self.agent == Agent::Codex {
            if self.codex.is_none() {
                let after = self.begins_there();
                self.codex = Some(codex::Client::start_on(
                    &self.program,
                    &self.cwd,
                    self.profile.as_ref(),
                    self.remote.as_ref(),
                    self.started_env(),
                    after,
                    self.signal.clone(),
                ));
            }
            return;
        }
        self.lost = false;
        if self.process.is_some() {
            return;
        }
        let after = self.begins_there();
        let options = self.spawn_options();
        self.restart_when_idle = false;
        self.process = Some(Process::start_with_env(
            options,
            self.signal.clone(),
            self.started_env(),
            after,
        ));
        // The handshake's answer lists the slash commands and the models.
        self.initialize_request = self.control(Control::Initialize);
        // Glint's MCP servers go over stdin, where no other program can read their secrets.
        // They name programs on this machine: a chat on another one runs without them.
        if !self.mcp.given.servers.is_empty() && self.remote.is_none() {
            self.send_mcp_servers();
        }
    }

    /// How Claude Code is started for this chat.
    fn spawn_options(&self) -> SpawnOptions {
        // A chat that went back or was forked starts a session of its own from the point.
        let (resume, fork_session, resume_at) = match fork_of(&self.fork) {
            Some((session, at)) => (Some(session.to_string()), true, at.map(str::to_string)),
            None => (self.session_id().map(str::to_string), false, None),
        };
        let mut allowed = self.allowed.clone();
        let mut allowed_dirs = self.allowed_dirs.clone();
        if let Some((_, dir)) = self.started_env().iter().find(|(k, _)| k == "GLINT_TASK") {
            allowed_dirs.push(dir.clone());
            allowed.push(r#"Bash("$GLINT" task:*)"#.into());
        }
        allowed.extend(handover::claude_code_allow_rules(&self.mcp.given.servers));
        SpawnOptions {
            program: self.program.clone(),
            cwd: self.cwd.clone(),
            model: Some(self.model.clone()),
            permission_mode: Some(self.mode.as_str().to_string()),
            resume,
            fork_session,
            resume_at,
            effort: self.effort.clone(),
            ultracode: self.ultracode.choice,
            fast: self.fast(),
            worktree: self.worktree.clone(),
            told: self.told.clone(),
            allowed,
            allowed_dirs,
            denied: handover::claude_code_deny_rules(&self.mcp.given.servers),
            profile: self.profile.clone(),
            remote: self.remote.clone(),
        }
    }

    /// Gets the agent ready before the first message, where that tells the
    /// chat something: Codex's server lists its models and says whether an
    /// account is signed in. (Claude Code starts with the first message.)
    pub fn prepare(&mut self) {
        if self.agent == Agent::Codex || self.agent.speaks_acp() {
            self.ensure_started();
        }
    }

    /// Sends a message to Codex's server (see [`Session::send`]).
    fn send_to_codex(&mut self, text: &str, attachments: &[Attachment]) {
        let input = codex::input(text, attachments, &self.cwd, self.remote.is_none());
        let resume = self.codex_thread();
        let settings = codex_settings!(self, resume.as_deref());
        if let Some(client) = &mut self.codex {
            client.send(input, &settings);
        }
    }

    /// Sends a message to an ACP agent (see [`Session::send`]).
    fn send_to_acp(&mut self, text: &str, attachments: &[Attachment]) {
        let settings = acp::Settings {
            cwd: &self.cwd,
            mode: self.mode,
            model: &self.model,
            model_named: self.model_named,
            resume: self.thread.session_id().or(self.resume.as_deref()),
            fork: fork_of(&self.fork),
            agent_mode: self.agent_mode.as_deref(),
            effort: self.effort.as_deref(),
            fast: self.fast,
            mcp: &self.mcp.given.servers,
        };
        let entry = self.thread.last_message();
        if let Some(client) = &mut self.acp {
            client.send(entry, text, attachments, &settings);
            client.refuse_the_model(&mut self.thread, Instant::now());
        }
    }

    /// Takes up the agent that still runs in this chat's session on another machine: starts the
    /// CLI's carrier, which finds the session there and gives what it wrote since this machine last
    /// had it, and counts that as the turn in flight. `note` says so in the chat. Only a Claude
    /// Code chat with a session there; `false` otherwise.
    pub fn take_up(&mut self, note: &str, now: Instant) -> bool {
        let has_session = self
            .remote
            .as_ref()
            .is_some_and(|remote| remote.session.is_some());
        if self.agent != Agent::Claude || !has_session || self.process.is_some() {
            return false;
        }
        // The existing session already completed its handshake. Sending a
        // second initialize would inject a new control request into its turn.
        self.process = Process::take_up(self.spawn_options(), self.signal.clone());
        self.push_note(Level::Info, note);
        self.thread.take_up_turn(now);
        true
    }

    /// Sends the person's message (starting the CLI if needed).
    /// Pictures the API reads go inline; other attachments as `@path`
    /// references Claude Code resolves.
    ///
    /// A machine that does not answer gets it once it does: it waits in the queue.
    pub fn send(&mut self, text: &str, attachments: &[Attachment], now: Instant) {
        if self.waits_for_machine() {
            self.send_when_back(text, attachments);
            return;
        }
        if let Some(command) = self.codex_command(text) {
            self.run_command(command, text, attachments, now, None);
            return;
        }
        if self.clears_goal(text) {
            self.clear_goal_shown(None, now);
            return;
        }
        self.send_message(text, attachments, now, None);
    }

    /// Shows the person's message in the thread before it goes (see [`Thread::show_user`]);
    /// [`send_shown`](Self::send_shown) sends it. It is named at once ([`Thread::message_uuid`]),
    /// whatever the agent, and Claude Code gets it under that name: what the host keeps of the
    /// message meanwhile (a worktree's snapshot) goes by it, also once the chat is read back from
    /// Claude Code's record.
    pub fn show_message(&mut self, text: &str, attachments: &[Attachment]) -> EntryId {
        let entry = self.thread.show_user(text, attachments.to_vec());
        self.thread.name_message(entry, protocol::message_uuid());
        entry
    }

    /// Sends a message [`show_message`](Self::show_message) put in the thread already
    /// (`shown` is the entry it returned).
    pub fn send_shown(
        &mut self,
        shown: EntryId,
        text: &str,
        attachments: &[Attachment],
        now: Instant,
    ) {
        if self.waits_for_machine() {
            self.thread.remove_entry(shown);
            self.send_when_back(text, attachments);
            return;
        }
        if let Some(command) = self.codex_command(text) {
            self.run_command(command, text, attachments, now, Some(shown));
            return;
        }
        if self.clears_goal(text) {
            self.clear_goal_shown(Some(shown), now);
            return;
        }
        self.send_message(text, attachments, now, Some(shown));
    }

    // ----- Codex's commands -----

    /// The command of Codex's `text` calls; `None` in another agent's chat, whose commands go
    /// as text.
    pub fn codex_command(&self, text: &str) -> Option<codex::Command> {
        (self.agent == Agent::Codex)
            .then(|| codex::Command::of(text))
            .flatten()
    }

    /// What `/review` alone compares with (`base`: the branch or the commit the chat's
    /// worktree was made from; `None`: it reviews what is not committed), and the git that
    /// tells a branch's name from instructions.
    pub fn set_review_source(&mut self, base: Option<String>, git: crate::checkpoint::Git) {
        self.review_base = base;
        self.git = git;
    }

    /// The recorded thread Codex continues.
    fn codex_thread(&self) -> Option<String> {
        self.session_id().map(str::to_string)
    }

    /// Runs a command: at once, or, when it waits for the running turn, from the queue.
    fn run_command(
        &mut self,
        command: codex::Command,
        text: &str,
        attachments: &[Attachment],
        now: Instant,
        shown: Option<EntryId>,
    ) {
        use codex::Command;
        let waits = command.waits() && self.thread.is_running();
        let refusal = match command {
            Command::CompactWith => Some(CommandNote::CompactAlone),
            Command::Compact if !waits && self.session_id().is_none() && self.fork.is_none() => {
                Some(CommandNote::NothingToCompact)
            }
            Command::AskGoal
            | Command::ClearGoal
            | Command::PauseGoal
            | Command::ResumeGoal
            | Command::EditGoal
                if self.session_id().is_none() =>
            {
                Some(CommandNote::NoGoal)
            }
            _ => None,
        };
        if refusal.is_some() || waits || !command.starts_turn() {
            // It leaves no message of the person's, only what comes of it.
            if let Some(shown) = shown {
                self.thread.remove_entry(shown);
            }
        }
        if let Some(note) = refusal {
            self.thread.push_command_note(note);
            return;
        }
        if waits {
            self.queue.push(text, attachments);
            return;
        }
        self.start_failed = false;
        self.ensure_started();
        let entry = command.starts_turn().then(|| match shown {
            Some(entry) => {
                self.thread.begin_shown_turn(entry, now);
                entry
            }
            None => self.thread.push_user(text, attachments.to_vec(), now),
        });
        self.given_to_codex(entry);
        self.start_command(command, attachments, entry, now);
    }

    /// Hands `command` to Codex's server; `entry` is its message, whose turn has begun.
    fn start_command(
        &mut self,
        command: codex::Command,
        attachments: &[Attachment],
        entry: Option<EntryId>,
        now: Instant,
    ) {
        use codex::Command;
        let here = self.remote.is_none();
        let named =
            |words: &str| codex::commands::with_mentions(words, attachments, &self.cwd, here);
        let command = match command {
            Command::Review(words) => Command::Review(named(&words)),
            Command::SetGoal(words) => Command::SetGoal(named(&words)),
            other => other,
        };
        let finding = match &command {
            Command::Review(words) => {
                let ask = codex::commands::ReviewAsk {
                    words: words.clone(),
                    attached: !attachments.is_empty(),
                    base: self.review_base.clone(),
                    cwd: self.cwd.clone(),
                    git: self.git.clone(),
                    remote: self.remote.is_some(),
                };
                let signal = self.signal.clone();
                Some(codex::commands::Finding::start(ask, signal))
            }
            _ => None,
        };
        let resume = self.codex_thread();
        let settings = codex_settings!(self, resume.as_deref());
        if let Some(client) = &mut self.codex {
            client.command(command, entry, finding, &mut self.thread, &settings, now);
        }
    }

    /// Codex hears of the chat's mode, model and effort at once while its goal is set.
    fn tell_codex(&mut self) {
        let resume = self.codex_thread();
        let settings = codex_settings!(self, resume.as_deref());
        if let Some(client) = &mut self.codex {
            client.settings_changed(&self.thread, &settings);
        }
    }

    /// The goal starts no turn before the messages that wait for the running one.
    fn hold_goal(&mut self, now: Instant) {
        let waits = self.queue.waits();
        if let Some(client) = &mut self.codex {
            client.hold_goal(waits, &mut self.thread, now);
        }
    }

    // ----- a chat carried over from another agent -----

    /// Puts another chat's history ([`crate::handoff::Handoff::history`]) in front of the
    /// person's next message, once: the thread shows their words only.
    pub fn carry_history(&mut self, history: String) {
        self.changed_now();
        self.carried = Some(history);
    }

    /// The history still waiting for the person's first message.
    pub fn carried_history(&self) -> Option<&str> {
        self.carried.as_deref()
    }

    // ----- messages sent while a turn runs -----

    /// Whether the agent takes a message into a running turn: Claude Code reads its input between
    /// steps, and Codex's server has `turn/steer`. The Agent Client Protocol has no way into a
    /// running prompt: an ACP agent's messages queue.
    pub fn can_steer(&self) -> bool {
        !self.agent.speaks_acp()
    }

    /// A message sent while a turn runs, as `how` says: queued, or steered into the turn
    /// where the agent can take it (else queued). With no turn running it is queued all the
    /// same, and [`take_due`](Self::take_due) hands it back at once.
    pub fn follow_up(
        &mut self,
        text: &str,
        attachments: &[Attachment],
        how: FollowUp,
        now: Instant,
    ) -> Went {
        if self.waits_for_machine() {
            return self.send_when_back(text, attachments);
        }
        if let Some(command) = self.codex_command(text)
            && !command.waits()
        {
            self.run_command(command, text, attachments, now, None);
            return Went::Ran;
        }
        if self.clears_goal(text) {
            self.clear_goal_shown(None, now);
            return Went::Ran;
        }
        // Codex would interrupt the turn for one that waits, whichever way it was sent.
        let how = match self.codex_command(text) {
            Some(_) => FollowUp::Queue,
            None => how,
        };
        if how == FollowUp::Steer && self.can_steer() && self.thread.is_running() {
            return Went::Steered(self.steer(text, attachments, now));
        }
        let id = self.queue.push(text, attachments);
        self.hold_goal(now);
        self.changed_now();
        Went::Queued(id)
    }

    /// Sends a message into the running turn: shown at once with its mark, at the point it
    /// went in.
    fn steer(&mut self, text: &str, attachments: &[Attachment], now: Instant) -> EntryId {
        let entry = self.send_message(text, attachments, now, None);
        self.thread.mark_steered(entry);
        entry
    }

    /// The messages waiting for the running turn to end, oldest first.
    pub fn queued(&self) -> &[Queued] {
        self.queue.waiting()
    }

    /// Takes the queued message `id` out of the queue (to edit it, or to drop it).
    pub fn take_queued(&mut self, id: u64) -> Option<Queued> {
        self.changed_now();
        self.queue.take(id)
    }

    /// Sends the queued message `id` now: the running turn stops, as Stop does, and the
    /// message goes as soon as it has ended ([`take_due`](Self::take_due)); the others stay
    /// queued. Returns whether there was such a message.
    pub fn send_queued_now(&mut self, id: u64) -> bool {
        if !self.queue.send_now(id) {
            return false;
        }
        self.changed_now();
        self.interrupt();
        true
    }

    /// Queues `text` to go as soon as the turn that is being stopped has ended: that it was
    /// stopped does not hold it. Another stop does ([`hold_queue`](Self::hold_queue)).
    pub fn send_after_the_stop(&mut self, text: &str) {
        self.changed_now();
        self.queue.push_unheld(text, &[]);
    }

    /// Whoever stops the turn stops what was to go right after it too: it stays queued.
    /// Returns whether something was to.
    pub fn hold_queue(&mut self) -> bool {
        self.changed_now();
        self.queue.hold()
    }

    /// The queued message that goes now, if one does: nothing runs, and either the person
    /// asked to send it now, or it is the oldest and the last turn ended well. A turn the
    /// person stopped, or that failed, holds the queue (Stop means stop): the rows stay, and
    /// sending one now is the way on. The caller sends it as any message of the person's.
    pub fn take_due(&mut self) -> Option<Queued> {
        let held = self
            .codex
            .as_ref()
            .is_none_or(|client| !client.is_holding_goal());
        if self.thread.is_running() || !held || self.goal_holds_queue() || self.waits_for_machine()
        {
            return None;
        }
        let go_on = self.thread.last_turn_went_well();
        self.queue.next(go_on)
    }

    /// Sends the queued message that goes now, if one does (see
    /// [`take_due`](Self::take_due)), for a host with nothing of its own to do first.
    /// Returns whether one went.
    pub fn send_due(&mut self, now: Instant) -> bool {
        match self.take_due() {
            Some(message) => {
                self.send(&message.text, &message.attachments, now);
                true
            }
            None => false,
        }
    }

    /// The person answered the permission request `request_id` by writing to the agent:
    /// it is denied, and `text` goes with it. Claude Code gets `text` as the reason it was
    /// denied; another agent gets the denial, then `text` as the person's next message:
    /// into the running turn where it can take one, else first in the queue.
    pub fn deny_with(&mut self, request_id: &str, text: &str, now: Instant) {
        if self.agent == Agent::Claude {
            self.decide(
                request_id,
                Decision::Deny {
                    message: text.to_string(),
                    interrupt: false,
                },
            );
            return;
        }
        self.decide(
            request_id,
            Decision::Deny {
                message: String::new(),
                interrupt: false,
            },
        );
        if self.codex_command(text).is_some() {
            self.follow_up(text, &[], FollowUp::Queue, now);
        } else if self.can_steer() && self.thread.is_running() {
            self.steer(text, &[], now);
        } else {
            // The person answered: the reply goes next even if the agent ends the denied
            // turn as cancelled or failed, which holds the rest of the queue.
            let id = self.queue.push_front(text, &[]);
            self.queue.send_now(id);
        }
    }

    /// A note from the host in the thread, returning its id to change it later.
    pub fn push_note(&mut self, level: Level, text: impl Into<String>) -> EntryId {
        self.changed_now();
        self.thread.push_note(level, text)
    }

    /// Changes the host's note `id`.
    pub fn set_note(&mut self, id: EntryId, level: Level, text: impl Into<String>) {
        self.changed_now();
        self.thread.set_note(id, level, text);
    }

    /// Takes back an entry the host added (a shown message that could not go).
    pub fn remove_entry(&mut self, id: EntryId) {
        self.changed_now();
        self.thread.remove_entry(id);
    }

    // ----- going back and forking -----

    /// What the chat keeps, and how to find where its new session starts, to go back to
    /// just before the message `entry` (Edit, Rewind): [`Plan::find`] finds the point off
    /// the UI thread, [`go_back`](Self::go_back) goes.
    pub fn plan_back(&self, entry: EntryId) -> Result<Plan, WhyNot> {
        self.check_back(entry)?;
        Ok(Plan {
            keep_before: Some(entry),
            how: self.how(Some(entry))?,
        })
    }

    /// Why the chat cannot go back to the message `entry` now (`None`: it can).
    pub fn why_not_back(&self, entry: EntryId) -> Option<WhyNot> {
        match self.check_back(entry) {
            Err(why) => Some(why),
            Ok(()) => self.point_missing(Some(entry)),
        }
    }

    /// What a fork from `entry` (a message, a reply or a step) keeps — the conversation up
    /// to and including that entry's turn — and how to find where its session starts:
    /// [`Plan::find`], then [`forked`](Self::forked).
    pub fn plan_fork(&self, entry: EntryId) -> Result<Plan, WhyNot> {
        let keep_before = self.check_fork(entry)?;
        Ok(Plan {
            keep_before,
            how: self.how(keep_before)?,
        })
    }

    /// Why the chat cannot be forked from `entry` now (`None`: it can).
    pub fn why_not_fork(&self, entry: EntryId) -> Option<WhyNot> {
        match self.check_fork(entry) {
            Err(why) => Some(why),
            Ok(keep_before) => self.point_missing(keep_before),
        }
    }

    /// Whether the chat waits to start a session of its own: it went back or was forked
    /// and has sent nothing since.
    pub fn starts_anew(&self) -> bool {
        self.fork.is_some()
    }

    /// Where the chat's next session starts, while it waits to start one
    /// ([`starts_anew`](Self::starts_anew)): what a restart keeps of a chat that went back or
    /// was forked and has sent nothing since.
    pub fn starts_at(&self) -> Option<&ForkPoint> {
        self.fork.as_ref()
    }

    /// Goes back to just before the message `found.keep_before`: it and what followed leave the
    /// chat, the agent is let go, and the next message starts a session of its own at
    /// `found.point`; the old session stays as it was. Returns what the message said and carried,
    /// for the field (Rewind) or to send again changed (Edit).
    pub fn go_back(&mut self, found: &Found) -> Result<(String, Vec<Attachment>), WhyNot> {
        let entry = found.keep_before.ok_or(WhyNot::NotAMessage)?;
        self.check_back(entry)?;
        let old = self.session_id().map(str::to_string);
        self.end_agent();
        let message = self.thread.go_back_to(entry).ok_or(WhyNot::NotAMessage)?;
        if let Some(old) = old {
            self.thread.add_origin(&old);
        }
        self.resume = None;
        self.start_failed = false;
        self.restart_when_idle = false;
        self.mcp.statuses.clear();
        self.mcp.requests.clear();
        self.files_request = None;
        self.files_answer = None;
        self.fork = match &found.point {
            ForkPoint::Fresh => {
                self.thread.costs_from_nothing();
                None
            }
            point => Some(point.clone()),
        };
        Ok(message)
    }

    /// A new chat with the same agent, in the same folder, with this chat's conversation before
    /// `found.keep_before` (all of it: `None`); its first message starts its session at
    /// `found.point`. This chat is not changed.
    pub fn forked(&self, found: &Found) -> Result<Session, WhyNot> {
        match found.keep_before {
            Some(entry) if !self.thread.starts_turn(entry) => return Err(WhyNot::NotAMessage),
            None if self.thread.is_running() => return Err(WhyNot::TurnRunning),
            _ => {}
        }
        let mut thread = self.thread.copy_before(found.keep_before);
        if let Some(current) = self.session_id() {
            thread.add_origin(current);
        }
        let mut fork = Session::with_agent(self.agent, &self.cwd, &self.program);
        fork.mode = self.mode;
        fork.model = self.model.clone();
        fork.models = self.models.clone();
        fork.agent_mode = self.agent_mode.clone();
        fork.effort = self.effort.clone();
        fork.ultracode.choice = self.ultracode.choice;
        fork.ultracode.confirmed = self.ultracode.confirmed;
        fork.fast = self.fast;
        fork.launch = self.launch.clone();
        fork.task_env = self.task_env.clone();
        fork.task_there = self.task_there;
        // The fork's session is the same account's.
        fork.profile = self.profile.clone();
        fork.worktree = self.worktree.clone();
        fork.allowed = self.allowed.clone();
        fork.allowed_dirs = self.allowed_dirs.clone();
        fork.mcp.given = self.mcp.given.clone();
        fork.fork = match &found.point {
            ForkPoint::Fresh => {
                thread.costs_from_nothing();
                None
            }
            point => Some(point.clone()),
        };
        fork.thread = thread;
        Ok(fork)
    }

    /// Asks Claude Code to put the files its tools changed back to how they were when the message
    /// `entry` was sent, from its own checkpoints; with `dry_run`, only to say what that would
    /// change. It is started for this, continuing the chat's session, if it is not running.
    /// `false`: not a Claude Code chat, or a message it cannot name. The answer comes with a later
    /// [`pump`](Self::pump): [`take_files_answer`](Self::take_files_answer).
    pub fn rewind_files(&mut self, entry: EntryId, dry_run: bool) -> bool {
        if self.agent != Agent::Claude || self.fork.is_some() || self.session_id().is_none() {
            return false;
        }
        let Some(message) = self.thread.message_uuid(entry).map(str::to_string) else {
            return false;
        };
        self.ensure_started();
        let Some(id) = self.control(Control::RewindFiles { message, dry_run }) else {
            return false;
        };
        self.files_request = Some((id, dry_run));
        self.files_answer = None;
        true
    }

    /// Claude Code's answer to [`rewind_files`](Self::rewind_files), once it came.
    pub fn take_files_answer(&mut self) -> Option<FilesAnswer> {
        self.files_answer.take()
    }

    /// Whether `rewind_files` waits for Claude Code's answer.
    pub fn files_pending(&self) -> bool {
        self.files_request.is_some()
    }

    /// Claude Code is gone with `rewind_files` unanswered: the answer is that, with `why`,
    /// so nothing waits for one that cannot come.
    fn files_unanswered(&mut self, why: &str) {
        if let Some((_, dry_run)) = self.files_request.take() {
            self.files_answer = Some(FilesAnswer {
                dry_run,
                result: Err(FilesError::Gone(why.to_string())),
            });
        }
    }

    /// What keeps the chat from going back to the message `entry`, the point aside.
    fn check_back(&self, entry: EntryId) -> Result<(), WhyNot> {
        let thread = &self.thread;
        if self.link.is_some() {
            return Err(WhyNot::OtherMachine);
        }
        if !thread.is_message(entry) {
            return Err(WhyNot::NotAMessage);
        }
        if !thread.is_running() && thread.has_running_workflow() {
            return Err(WhyNot::WorkflowRuns);
        }
        if self.is_working() {
            return Err(WhyNot::Running);
        }
        if !thread.starts_turn(entry) {
            return Err(WhyNot::SentDuringTurn);
        }
        if thread.compacted_since(Some(entry)) {
            return Err(WhyNot::Compacted);
        }
        Ok(())
    }

    /// What a fork from `entry` keeps (the entry it leaves first, `None`: all), or what
    /// keeps it from forking there, the point aside.
    fn check_fork(&self, entry: EntryId) -> Result<Option<EntryId>, WhyNot> {
        let thread = &self.thread;
        if self.link.is_some() {
            return Err(WhyNot::OtherMachine);
        }
        // The fork keeps the turn of the entry whole: up to the next turn's message.
        thread.turn_start(entry).ok_or(WhyNot::NotAMessage)?;
        let keep_before = thread.next_turn_start(entry);
        if keep_before.is_none() && thread.is_running() {
            return Err(WhyNot::TurnRunning);
        }
        if thread.compacted_since(keep_before) {
            return Err(WhyNot::Compacted);
        }
        Ok(keep_before)
    }

    /// Whether a session that keeps the conversation before `keep_before` (all of it:
    /// `None`) has a point to start from: one the agent named, or one Claude Code's
    /// transcript can tell. Allocates nothing: the chat asks for each message it draws.
    fn has_point(&self, keep_before: Option<EntryId>) -> bool {
        if !self.thread.said_before(keep_before) {
            return true;
        }
        let current = self.session_id().is_some() || self.fork.is_some();
        match (self.agent, keep_before) {
            (Agent::Claude, Some(entry)) => {
                self.thread.message_uuid(entry).is_some()
                    && (self.session_id().is_some() || !self.thread.origins().is_empty())
            }
            (Agent::Claude, None) => current,
            (Agent::Codex, Some(_)) => self.thread.mark_for(keep_before).is_some(),
            (Agent::Codex, None) => current || self.thread.mark_for(None).is_some(),
            // An ACP agent forks only where it says it can.
            (_, _) if self.acp_forks() == Some(false) => false,
            (_, Some(_)) => self.thread.mark_for(keep_before).is_some(),
            (_, None) => current,
        }
    }

    /// How to find where a session that keeps the conversation before `keep_before` (all
    /// of it: `None`) starts.
    fn how(&self, keep_before: Option<EntryId>) -> Result<How, WhyNot> {
        if let Some(why) = self.point_missing(keep_before) {
            return Err(why);
        }
        if !self.thread.said_before(keep_before) {
            return Ok(How::Known(ForkPoint::Fresh));
        }
        let known = |session: &str, at: &str| {
            How::Known(ForkPoint::From {
                session: session.to_string(),
                at: Some(at.to_string()),
            })
        };
        match (self.agent, keep_before) {
            (_, None) => match self.session_id() {
                Some(session) => Ok(How::Known(ForkPoint::From {
                    session: session.to_string(),
                    at: None,
                })),
                // Gone back, and nothing sent since: where it went back to.
                None => match &self.fork {
                    Some(point) => Ok(How::Known(point.clone())),
                    None => self
                        .thread
                        .mark_for(None)
                        .map(|(session, at)| known(session, at))
                        .ok_or(WhyNot::NoPoint),
                },
            },
            (Agent::Claude, Some(entry)) => {
                let uuid = self
                    .thread
                    .message_uuid(entry)
                    .ok_or(WhyNot::NoPoint)?
                    .to_string();
                // The chat's session first, then those it came from, the latest first.
                let mut sessions: Vec<String> =
                    self.session_id().map(str::to_string).into_iter().collect();
                sessions.extend(self.thread.origins().iter().rev().cloned());
                Ok(How::Parent {
                    uuid,
                    sessions,
                    cwd: self.cwd.clone(),
                })
            }
            (_, Some(entry)) => self
                .thread
                .mark_for(Some(entry))
                .map(|(session, at)| known(session, at))
                .ok_or(WhyNot::NoPoint),
        }
    }

    /// Whether the chat's ACP agent can fork a session (`None`: not known yet, or not an
    /// ACP agent).
    fn acp_forks(&self) -> Option<bool> {
        self.acp.as_ref().and_then(acp::Client::forks)
    }

    /// Why a session that keeps the conversation before `keep_before` (all of it: `None`)
    /// has no point to start from (`None`: it has one). Allocates nothing, as
    /// [`has_point`](Self::has_point).
    fn point_missing(&self, keep_before: Option<EntryId>) -> Option<WhyNot> {
        if !self.has_point(keep_before) {
            return Some(WhyNot::NoPoint);
        }
        // An ACP agent forks the session in a new process (the chat's next one, or the
        // fork's): one that cannot open a chat again would not find it there. A session
        // that keeps nothing starts empty, from no session.
        let reopens = self.acp.as_ref().and_then(acp::Client::reopens);
        (self.agent.speaks_acp() && reopens == Some(false) && self.thread.said_before(keep_before))
            .then_some(WhyNot::NotReopened)
    }

    fn send_message(
        &mut self,
        text: &str,
        attachments: &[Attachment],
        now: Instant,
        shown: Option<EntryId>,
    ) -> EntryId {
        // Puts the message in the thread (unless it is there already) and starts its
        // turn; returns its entry.
        let show_and_begin = |thread: &mut Thread| match shown {
            Some(entry) => {
                thread.begin_shown_turn(entry, now);
                entry
            }
            None => thread.push_user(text, attachments.to_vec(), now),
        };
        self.start_failed = false;
        // A chat carried over from another agent: its first message goes with the history in front
        // of it; the thread shows the person's words only. A skill's text goes the same way.
        let carried = self.carried.take();
        let sent = self.with_skill(text);
        let sent = match carried.as_deref() {
            Some(history) => Cow::Owned(crate::handoff::prompt(history, &sent)),
            None => sent,
        };
        let text = sent.as_ref();
        if self.agent.speaks_acp() {
            self.ensure_started();
            let entry = show_and_begin(&mut self.thread);
            if let Some(history) = carried {
                self.carried_sent = Some((entry, history));
            }
            self.send_to_acp(text, attachments);
            return entry;
        }
        if self.agent == Agent::Codex {
            self.ensure_started();
            let entry = show_and_begin(&mut self.thread);
            if let Some(history) = carried {
                self.carried_sent = Some((entry, history));
            }
            self.given_to_codex(Some(entry));
            self.send_to_codex(text, attachments);
            return entry;
        }
        // A setting that only a new process takes (an older CLI's effort) waits for the turn in
        // flight to end. So does a CLI that was too old: the one that runs is still the old one,
        // whatever was installed since. A workflow ends with its CLI, so a replacement waits for it
        // too.
        let stale = self.restart_when_idle || self.thread.needs_update().is_some();
        let mut beside = None;
        if stale && !self.thread.is_working(now) {
            beside = self.waits_beside();
            self.drop_process();
        }
        self.ensure_started();
        let entry = show_and_begin(&mut self.thread);
        if let Some(history) = carried {
            self.carried_sent = Some((entry, history));
        }
        // Named, the message can be told in the CLI's reports: which turn answered it
        // (a message sent while a turn runs may be answered by that turn or by its own). A
        // message shown before it went keeps the name it was given then.
        let uuid = match self.thread.message_uuid(entry) {
            Some(uuid) => uuid.to_string(),
            None => {
                let uuid = protocol::message_uuid();
                self.thread.name_message(entry, uuid.clone());
                uuid
            }
        };
        let (prompt, images) =
            attachment::compose(text, attachments, &self.cwd, self.remote.is_none());
        self.tell(protocol::user_line(&prompt, &images, &uuid), Some(entry));
        self.goes_again(beside);
        entry
    }

    /// Sends the last message again with a new process, after the CLI was
    /// updated: the one that failed is the old version still running.
    /// Returns whether there was a message to send.
    pub fn retry_after_update(&mut self, now: Instant) -> bool {
        self.retry_after_sign_in(now)
    }

    /// Sends the last message again in a fresh process, which reads the
    /// credentials a sign-in has just stored. Returns whether there was a
    /// message to retry.
    pub fn retry_after_sign_in(&mut self, now: Instant) -> bool {
        let Some((text, attachments)) = self.thread.retry_last_user(now) else {
            return false;
        };
        if let Some(command) = self.codex_command(&text) {
            let entry = self.thread.last_message();
            self.ensure_started();
            self.start_command(command, &attachments, entry, now);
            return true;
        }
        let text = self.with_skill(&text).into_owned();
        // The first message of a chat carried over goes again with the history.
        let last = self.thread.entries().last().map(|entry| entry.id);
        let text = match &self.carried_sent {
            Some((entry, history)) if Some(*entry) == last => {
                crate::handoff::prompt(history, &text)
            }
            _ => text,
        };
        if self.agent == Agent::Codex {
            // The server that signed in sends it again.
            self.ensure_started();
            self.send_to_codex(&text, &attachments);
            return true;
        }
        if self.agent.speaks_acp() {
            // An agent that refused the session read its sign-in when it
            // started: a new one reads the one just stored.
            if self
                .acp
                .as_ref()
                .is_some_and(|client| client.signed_in() == Some(false))
            {
                self.acp = None;
            }
            self.ensure_started();
            self.send_to_acp(&text, &attachments);
            return true;
        }
        // Dropping the process ends it; a failed first message leaves nothing
        // worth resuming.
        let beside = self.waits_beside();
        self.drop_process();
        if self.thread.entries().len() <= 1 {
            self.resume = None;
            self.thread.clear_session();
        }
        self.ensure_started();
        // The message goes again, under a new name: the new process answers it.
        let uuid = protocol::message_uuid();
        let entry = self.thread.entries().last().map(|entry| entry.id);
        if let Some(entry) = entry {
            self.thread.name_message(entry, uuid.clone());
        }
        let (prompt, images) =
            attachment::compose(&text, &attachments, &self.cwd, self.remote.is_none());
        self.tell(protocol::user_line(&prompt, &images, &uuid), entry);
        self.goes_again(beside);
        true
    }

    /// The configured CLI path (empty: find `claude`).
    pub fn program(&self) -> &str {
        &self.program
    }

    /// Stops the current turn; the chat goes on.
    pub fn interrupt(&mut self) {
        if !self.thread.is_running() {
            // Between two turns of a goal: the next one stops as it starts.
            if self.thread.goes_on_until().is_some()
                && let Some(client) = &mut self.codex
            {
                client.stop_next();
                self.thread.goal_waits();
            }
            // Claude Code starts none: Glint only looks how the goal stands.
            self.let_go_of_goal();
            return;
        }
        if self.stop_unsent(Instant::now()) {
            return;
        }
        let asked = match (&mut self.codex, &mut self.acp) {
            (Some(client), _) if self.agent == Agent::Codex => client.interrupt(),
            (_, Some(client)) if self.agent.speaks_acp() => client.interrupt(),
            _ => self.control(Control::Interrupt).is_some(),
        };
        if asked {
            self.thread.interrupt_requested();
            if let Some(client) = &mut self.codex {
                client.stop_awaiting(&mut self.thread, Instant::now());
            }
        }
        // Glint tells Claude Code that a workflow has a stop of its own, and an interrupt then
        // spares background subagents too. Those have none here, so they stop with the turn, as
        // they always did.
        for agent in std::mem::take(&mut self.agents) {
            self.control(Control::StopTask(agent));
        }
    }

    /// Starts signing in to Codex with ChatGPT (its server opens a local
    /// page to return to; [`Session::take_login_events`] has the address to
    /// open and the outcome). Claude Code signs in through [`crate::auth`].
    pub fn sign_in(&mut self) {
        if self.agent == Agent::Codex {
            self.ensure_started();
            if let Some(client) = &mut self.codex {
                client.sign_in();
            }
        }
    }

    /// Signs in to Codex with an OpenAI API key (see
    /// [`Session::sign_in`]): Codex stores it, Glint keeps nothing.
    pub fn sign_in_with_api_key(&mut self, key: &str) {
        if self.agent == Agent::Codex {
            self.ensure_started();
            if let Some(client) = &mut self.codex {
                client.sign_in_with_key(key);
            }
        }
    }

    /// Who Codex says is signed in: the email and the plan, or "API key". `None` for another agent,
    /// or until Codex answered.
    pub fn account(&self) -> Option<&str> {
        self.codex.as_ref().and_then(codex::Client::account)
    }

    /// Signs Codex's account out: with a profile, only that profile's. Claude Code signs out
    /// through [`crate::auth::sign_out`].
    pub fn sign_out(&mut self) {
        if self.agent == Agent::Codex {
            self.ensure_started();
            if let Some(client) = &mut self.codex {
                client.sign_out();
            }
        }
    }

    /// Gives up on the sign-in under way.
    pub fn cancel_sign_in(&mut self) {
        if let Some(client) = &mut self.codex {
            client.cancel_sign_in();
        }
    }

    /// Sign-in news since the last call (Codex).
    pub fn take_login_events(&mut self) -> Vec<LoginEvent> {
        self.codex
            .as_mut()
            .map(codex::Client::take_login_events)
            .unwrap_or_default()
    }

    /// Whether an account is signed in to Codex or an ACP agent, once it said
    /// (`None` before, and for Claude Code: see [`crate::auth::status`]).
    pub fn signed_in(&self) -> Option<bool> {
        self.codex
            .as_ref()
            .and_then(codex::Client::signed_in)
            .or_else(|| self.acp.as_ref().and_then(acp::Client::signed_in))
    }

    /// The ways to sign in an ACP agent lists (its `authMethods`), for the
    /// sign-in card; empty for the other agents, or before it answered.
    pub fn sign_in_methods(&self) -> &[acp::AuthMethod] {
        self.acp
            .as_ref()
            .map_or(&[], |client| client.sign_in_methods())
    }

    /// Signs in to an ACP agent with its own method `id` (the agent opens the
    /// browser itself); the message that failed for want of a sign-in goes
    /// again once it is done. `false`: no such method of the agent's own (a
    /// terminal method runs in a terminal, see
    /// [`acp::launch::terminal_sign_in`]).
    pub fn authenticate(&mut self, id: &str) -> bool {
        self.acp
            .as_mut()
            .is_some_and(|client| client.authenticate(id))
    }

    /// An ACP agent's own modes and the current one's id, once it listed them.
    pub fn agent_modes(&self) -> Option<(&[ModelInfo], &str)> {
        self.acp.as_ref().and_then(acp::Client::modes)
    }

    /// The mode picked from an ACP agent's own (see [`Session::agent_modes`]).
    pub fn agent_mode(&self) -> Option<&str> {
        self.agent_mode.as_deref()
    }

    /// Picks one of an ACP agent's own modes (an agent other than Cursor).
    pub fn set_agent_mode(&mut self, mode: Option<&str>) {
        let mode = mode.map(str::to_string);
        if self.agent_mode == mode {
            return;
        }
        self.agent_mode = mode;
        self.reconfigure_acp();
    }

    /// Why an ACP agent turned down the sign-in method picked last.
    pub fn sign_in_failure(&self) -> Option<&str> {
        self.acp.as_ref().and_then(acp::Client::sign_in_failure)
    }

    /// The efforts an ACP agent offers (its `thought_level` option, in its
    /// words) and the current one.
    pub fn agent_efforts(&self) -> Option<(&[ModelInfo], &str)> {
        self.acp.as_ref().and_then(acp::Client::efforts)
    }

    /// Fast mode, where an ACP agent offers it (a boolean `speed` option).
    pub fn agent_fast(&self) -> Option<bool> {
        self.acp.as_ref().and_then(acp::Client::fast)
    }

    /// Whether an ACP agent has opened the chat's session. Until then the chat has what was
    /// picked; from then on an effort or Fast mode that the agent does not list is not there.
    pub fn agent_has_opened(&self) -> bool {
        self.acp.as_ref().is_some_and(acp::Client::session_open)
    }

    /// Hands a changed mode or model to a running ACP agent.
    fn reconfigure_acp(&mut self) {
        let settings = acp::Settings {
            cwd: &self.cwd,
            mode: self.mode,
            model: &self.model,
            model_named: self.model_named,
            resume: self.thread.session_id().or(self.resume.as_deref()),
            fork: fork_of(&self.fork),
            agent_mode: self.agent_mode.as_deref(),
            effort: self.effort.as_deref(),
            fast: self.fast,
            mcp: &self.mcp.given.servers,
        };
        if let Some(client) = &mut self.acp {
            client.reconfigure(&settings);
        }
    }

    pub fn set_mode(&mut self, mode: PermissionMode) {
        let mode = mode.for_agent(self.agent);
        if self.mode == mode {
            return;
        }
        let previous = std::mem::replace(&mut self.mode, mode);
        // A running CLI switches at once; otherwise the next start uses it.
        if let Some(id) = self.control(Control::SetPermissionMode(mode.as_str().to_string())) {
            self.mode_request = Some((id, previous));
        }
        self.reconfigure_acp();
        self.tell_codex();
        self.changed_now();
    }

    /// Takes a model as whoever starts the chat for someone names it. One from the menu was listed
    /// by the agent; this one may be a name instead of an id, or wrong: an ACP agent, which says
    /// what it has only once its session opens, then fails the turn and says what it has, instead
    /// of going on with another model.
    pub fn set_named_model(&mut self, model: &str) {
        self.set_model(model);
        self.model_named = self.agent.speaks_acp() && model != "default";
    }

    pub fn set_model(&mut self, model: &str) {
        self.model_named = false;
        if self.model == model {
            return;
        }
        self.model = model.to_string();
        self.control(Control::SetModel(model.to_string()));
        self.reconfigure_acp();
        self.tell_codex();
        self.changed_now();
    }

    /// Fast mode: faster output where the model has it.
    pub fn fast(&self) -> bool {
        self.fast.unwrap_or(false)
    }

    /// Fast mode as it was picked in this chat; `None`: as the agent has it.
    pub fn fast_choice(&self) -> Option<bool> {
        self.fast
    }

    /// Takes what was picked in another chat, for one that runs as that one does.
    pub fn set_fast_choice(&mut self, choice: Option<bool>) {
        if choice.is_some() || !self.agent.speaks_acp() {
            self.set_fast(choice.unwrap_or(false));
        }
    }

    /// Turns fast mode on or off: a running CLI switches at once (its flag
    /// settings), otherwise the next start takes it.
    pub fn set_fast(&mut self, fast: bool) {
        // What an ACP agent says goes first: it may have switched by itself.
        let is_so = self.agent_fast().unwrap_or(self.fast()) == fast;
        self.fast = Some(fast);
        if is_so {
            return;
        }
        self.control(Control::ApplySettings(
            serde_json::json!({ "fastMode": fast }),
        ));
        if let Some(client) = &mut self.acp {
            client.fast_picked();
        }
        self.reconfigure_acp();
        self.changed_now();
    }

    /// Gives the chat's agent these MCP servers: the servers that are on for this chat, resolved
    /// and handed over for its agent ([`crate::mcp::handover`]), and those that are not given, with
    /// why. A running Claude Code is told at once with `mcp_set_servers` (never `mcp_toggle`, which
    /// writes the person's own settings for the whole folder), and its tool rules through its flag
    /// settings; Codex and an ACP agent take the new list before the next message.
    ///
    /// A chat on another machine has none of them: they name programs here.
    pub fn set_mcp(&mut self, given: Given) {
        if self.mcp.given == given || self.link.is_some() {
            return;
        }
        let rules = |given: &Given| {
            (
                handover::claude_code_deny_rules(&given.servers),
                handover::claude_code_allow_rules(&given.servers),
            )
        };
        let before = rules(&self.mcp.given);
        self.mcp.given = given;
        if self.process.is_some() {
            self.send_mcp_servers();
            if rules(&self.mcp.given) != before {
                let permissions = self.spawn_options().permissions();
                self.control(Control::ApplySettings(
                    serde_json::json!({ "permissions": permissions }),
                ));
            }
        }
        if let Some(client) = &mut self.codex {
            client.mcp_changed();
        }
        if let Some(client) = &mut self.acp {
            client.mcp_changed();
        }
    }

    /// The chat's MCP servers whose `Authorization` header changed since its ACP agent's session
    /// opened, where the agent cannot take a new list into the session, each with the header the
    /// session was given: when that one expires, the chat says "Linear's sign-in expired in this
    /// chat". A stand-in (scenes) has no header: `None`.
    pub fn mcp_replaced_headers(&self) -> Vec<(String, Option<String>)> {
        if !self.mcp.expired_stand_in.is_empty() {
            return self
                .mcp
                .expired_stand_in
                .iter()
                .map(|name| (name.clone(), None))
                .collect();
        }
        let Some(client) = &self.acp else {
            return Vec::new();
        };
        if self.mcp.restart_acp || !client.session_open() || client.takes_new_servers() {
            return Vec::new();
        }
        self.mcp
            .given
            .servers
            .iter()
            .filter_map(|server| {
                let now = server
                    .headers
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))?
                    .1;
                let given = client.mcp_header_given(&server.name)?;
                (given != now).then(|| (server.name.clone(), Some(given.to_owned())))
            })
            .collect()
    }

    /// Shows `servers` as expired in this chat, with no agent running (glint-shot scenes).
    pub fn stand_in_expired(&mut self, servers: Vec<String>) {
        self.mcp.expired_stand_in = servers;
    }

    /// Restart Chat: the ACP agent is ended and its next message starts it again, continuing the
    /// conversation's session with the servers as they are now. While a turn runs, the agent is
    /// ended before the next message instead.
    pub fn restart_acp(&mut self) {
        if self.acp.is_some() && !self.thread.is_running() {
            self.acp = None;
        } else if self.acp.is_some() {
            self.mcp.restart_acp = true;
        }
        self.mcp.expired_stand_in.clear();
    }

    /// The `Authorization` header the ACP agent's session was given for `server`, while
    /// that session is open.
    pub fn mcp_header_given(&self, server: &str) -> Option<&str> {
        self.acp
            .as_ref()
            .filter(|client| client.session_open())?
            .mcp_header_given(server)
    }

    /// The MCP servers the chat gives its agent, and those it does not, with why.
    pub fn mcp(&self) -> &Given {
        &self.mcp.given
    }

    /// The chat's MCP servers its agent is not given, each with why: those the hand-over
    /// left out, and an ACP agent's remote ones its `mcpCapabilities` do not allow.
    pub fn mcp_not_given(&self) -> Vec<handover::NotGiven> {
        let mut out = self.mcp.given.not_given.clone();
        if let Some(client) = &self.acp {
            out.extend(client.mcp_refused().iter().cloned());
        }
        out
    }

    /// What the agent last reported about each MCP server: Glint's and its own. An ACP
    /// agent reports nothing, so each server given to it reads as given.
    pub fn mcp_statuses(&self) -> Vec<ServerStatus> {
        if self.agent.speaks_acp() {
            let given: Vec<String> = self
                .acp
                .as_ref()
                .map(|client| client.mcp_given().to_vec())
                .unwrap_or_else(|| {
                    self.mcp
                        .given
                        .servers
                        .iter()
                        .map(|s| s.name.clone())
                        .collect()
                });
            return status::given(&given);
        }
        if let Some(client) = &self.codex {
            return client.mcp_statuses().to_vec();
        }
        self.mcp.statuses.clone()
    }

    /// Asks the agent again for its MCP servers' states and tools (the "+" menu opening):
    /// Claude Code's `mcp_status`, Codex's `mcpServerStatus/list`. An ACP agent has none.
    pub fn refresh_mcp(&mut self, now: Instant) {
        if let Some(client) = &mut self.codex {
            client.refresh_mcp();
        } else if self.process.is_some() {
            self.ask_mcp_status(now);
        }
    }

    /// Why an ACP agent keeps the servers it started with although the chat's switches
    /// changed ("Applies to Cursor's next chat"), if it does.
    pub fn mcp_pending_note(&self) -> Option<String> {
        self.acp.as_ref().and_then(acp::Client::mcp_pending_note)
    }

    /// Asks the agent to sign in to the MCP server `server` (Claude Code:
    /// `mcp_authenticate`; Codex: `mcpServer/oauth/login` in this chat's thread). The page
    /// it returns comes from [`Session::take_mcp_pages`] for the app to open; the sign-in
    /// ends when the agent reports the server connected. An ACP agent cannot be asked.
    pub fn mcp_sign_in(&mut self, server: &str) {
        self.mcp.sign_in = Some(McpSignIn {
            server: server.to_owned(),
            step: McpSignInStep::Asking,
        });
        if self.agent == Agent::Codex {
            self.ensure_started();
            if let Some(client) = &mut self.codex {
                client.mcp_sign_in(server);
            }
            return;
        }
        if let Some(id) = self.control(Control::McpAuthenticate(server.to_owned())) {
            self.mcp
                .requests
                .push((id, McpRequest::Authenticate(server.to_owned())));
        } else {
            self.mcp.sign_in = Some(McpSignIn {
                server: server.to_owned(),
                step: McpSignInStep::Failed(format!(
                    "{} could not sign you in to {server}: it is not running",
                    self.agent.product()
                )),
            });
        }
    }

    /// Shows what an agent would report about its MCP servers, a sign-in waiting for the
    /// browser and a server's question, with no CLI running (screenshots and tests).
    pub fn stand_in_mcp(
        &mut self,
        statuses: Vec<ServerStatus>,
        waiting_for: Option<&str>,
        question: Option<crate::mcp::question::McpQuestion>,
    ) {
        self.mcp.statuses = statuses;
        self.mcp.sign_in = waiting_for.map(|server| McpSignIn {
            server: server.to_owned(),
            step: McpSignInStep::Waiting,
        });
        if let Some(question) = question {
            self.thread.push_mcp_question(question);
        }
    }

    /// The sign-in to an MCP server under way, or how the last one failed.
    pub fn mcp_sign_in_state(&self) -> Option<&McpSignIn> {
        match (&self.codex, &self.mcp.sign_in) {
            (Some(client), _) => client.mcp_sign_in_state(),
            (None, sign_in) => sign_in.as_ref(),
        }
    }

    /// Gives up waiting for the sign-in under way (Cancel): the card shows its buttons
    /// again. The agent's own page stays open in the browser.
    pub fn mcp_cancel_sign_in(&mut self) {
        self.mcp.sign_in = None;
        if let Some(client) = &mut self.codex {
            client.mcp_cancel_sign_in();
        }
    }

    /// Signs Claude Code out of the MCP server `server` (`mcp_clear_auth`). Codex's
    /// app-server offers no sign-out: the window tells the person the command instead.
    pub fn mcp_sign_out(&mut self, server: &str) {
        if let Some(id) = self.control(Control::McpClearAuth(server.to_owned())) {
            self.mcp
                .requests
                .push((id, McpRequest::ClearAuth(server.to_owned())));
        }
    }

    /// Pages to open in the browser since the last call: an MCP server's sign-in.
    pub fn take_mcp_pages(&mut self) -> Vec<String> {
        let mut pages = std::mem::take(&mut self.mcp.open);
        if let Some(client) = &mut self.codex {
            pages.extend(client.take_mcp_pages());
        }
        pages
    }

    /// Answers an MCP server's question ([`Thread::pending_mcp_questions`]) as the person
    /// did: Submit with the form's values, Decline or Cancel.
    pub fn answer_mcp_question(&mut self, request_id: &str, answer: &Answer) {
        if self.agent == Agent::Codex {
            if let Some(client) = &mut self.codex {
                client.answer_mcp_question(request_id, answer);
            }
        } else if self.process.is_some() {
            self.tell(protocol::answer_line(request_id, &answer.to_value()), None);
        }
        self.thread.mcp_question_resolved(request_id);
    }

    /// Asks Claude Code again for its servers' states while a sign-in waits on the person
    /// in the browser: call it while [`Session::mcp_sign_in_state`] is waiting. Returns
    /// whether it asked.
    pub fn poll_mcp(&mut self, now: Instant) -> bool {
        let waiting = matches!(
            self.mcp.sign_in,
            Some(McpSignIn {
                step: McpSignInStep::Waiting,
                ..
            })
        );
        if !waiting || self.agent != Agent::Claude {
            return false;
        }
        if self
            .mcp
            .status_asked
            .is_some_and(|asked| now.duration_since(asked) < SIGN_IN_POLL)
        {
            return false;
        }
        self.ask_mcp_status(now);
        true
    }

    /// Tells a running Claude Code the chat's servers (`mcp_set_servers`), `{}` when none
    /// is left, which takes away those given before.
    fn send_mcp_servers(&mut self) {
        let servers = handover::claude_code_servers(&self.mcp.given.servers);
        if let Some(id) = self.control(Control::McpSetServers(servers)) {
            self.mcp.requests.push((id, McpRequest::SetServers));
        }
    }

    fn ask_mcp_status(&mut self, now: Instant) {
        if self
            .mcp
            .requests
            .iter()
            .any(|(_, request)| *request == McpRequest::Status)
        {
            return;
        }
        if let Some(id) = self.control(Control::McpStatus) {
            self.mcp.requests.push((id, McpRequest::Status));
            self.mcp.status_asked = Some(now);
        }
    }

    /// Claude Code answered a request about MCP servers.
    fn mcp_answered(&mut self, request: McpRequest, result: Result<Value, Refusal>, now: Instant) {
        let glint: Vec<String> = self
            .mcp
            .given
            .servers
            .iter()
            .map(|s| s.name.clone())
            .collect();
        match (request, result) {
            (McpRequest::SetServers, Ok(answer)) => {
                if let Some(errors) = answer.get("errors").and_then(Value::as_object) {
                    for (name, error) in errors {
                        let error = error.as_str().unwrap_or("could not be set");
                        self.thread.push_notice(
                            Level::Error,
                            format!("Claude Code did not take the MCP server {name}: {error}"),
                        );
                    }
                }
                self.ask_mcp_status(now);
            }
            (McpRequest::Status, Ok(answer)) => {
                self.mcp.statuses =
                    status::claude_code(answer.get("mcpServers").unwrap_or(&Value::Null), &glint);
                self.sign_in_settled();
            }
            (McpRequest::Authenticate(server), Ok(answer)) => {
                let url = ["authUrl", "authorizationUrl", "url"]
                    .iter()
                    .find_map(|key| answer.get(*key).and_then(Value::as_str))
                    .filter(|url| !url.is_empty());
                if let Some(url) = url {
                    self.mcp.open.push(url.to_owned());
                    self.mcp.sign_in = Some(McpSignIn {
                        server,
                        step: McpSignInStep::Waiting,
                    });
                } else {
                    // Signed in already (a token it had): its state says so.
                    self.mcp.sign_in = Some(McpSignIn {
                        server,
                        step: McpSignInStep::Waiting,
                    });
                }
                self.ask_mcp_status(now);
            }
            (McpRequest::Authenticate(server), Err(error)) => {
                self.mcp.sign_in = Some(McpSignIn {
                    step: McpSignInStep::Failed(format!(
                        "Claude Code could not sign you in to {server}: {error}"
                    )),
                    server,
                });
            }
            (McpRequest::ClearAuth(_), Ok(_)) => self.ask_mcp_status(now),
            (McpRequest::ClearAuth(server), Err(error)) => self.thread.push_notice(
                Level::Error,
                format!("Claude Code could not sign you out of {server}: {error}"),
            ),
            (McpRequest::SetServers | McpRequest::Status, Err(error)) => {
                log::warn!("agent: Claude Code's MCP request failed: {error}");
            }
        }
    }

    /// Ends the sign-in under way once its server reports connected.
    fn sign_in_settled(&mut self) {
        let connected = self.mcp.sign_in.as_ref().is_some_and(|sign_in| {
            sign_in.step == McpSignInStep::Waiting
                && self
                    .mcp
                    .statuses
                    .iter()
                    .any(|s| s.name == sign_in.server && s.state == State::Connected)
        });
        if connected {
            self.mcp.sign_in = None;
        }
    }

    /// The person trusted the chat's folder (or stopped trusting it). Claude Code reads the
    /// folder's own configuration (its hooks, MCP servers, skills) only when it starts, and
    /// leaves it out in an untrusted folder, so a running one is replaced (resuming the same
    /// session) before the next message.
    pub fn folder_trust_changed(&mut self) {
        if self.process.is_some() {
            self.restart_when_idle = true;
        }
    }

    /// How hard the model thinks (`low` … `max`; none: the CLI's own setting).
    pub fn effort(&self) -> Option<&str> {
        self.effort.as_deref()
    }

    /// Sets the effort: a running CLI switches at once (its flag settings), otherwise the
    /// next start takes it. One too old to say what is in effect is replaced (resuming the
    /// same session) before the next message.
    pub fn set_effort(&mut self, effort: Option<&str>) {
        let effort = effort.filter(|e| !e.is_empty()).map(str::to_string);
        // What an ACP agent says goes first: it may have switched by itself.
        let is_so = match (self.agent_efforts(), &effort) {
            (Some((_, current)), Some(effort)) => current == effort,
            _ => true,
        };
        if self.effort == effort && is_so {
            return;
        }
        self.effort = effort;
        if self.process.is_some() {
            if self.ultracode.refused {
                self.restart_when_idle = true;
            } else if self.ultracode.applied.is_none() {
                self.ultracode.effort_waits = true;
            } else {
                self.apply_effort();
            }
        }
        // An ACP agent takes it as a config option, at once.
        if let Some(client) = &mut self.acp {
            client.effort_picked();
        }
        self.reconfigure_acp();
        self.tell_codex();
        self.changed_now();
    }

    /// Whether this particular question can still be answered. Interrupt
    /// cancels protocol requests before the last turn event reaches Glint.
    pub fn accepts_question(&self, id: &str, ticket: u64) -> bool {
        // A resumable link may have delivered only part of a line. Only
        // the chat tracks what to replay after reconnecting. A local
        // pipe write cannot settle that question on the panel's behalf.
        if self.thread.is_stopping()
            || self.lost_machine()
            || self.remote().is_some_and(|remote| remote.session.is_some())
        {
            return false;
        }
        let mut requests = self
            .thread
            .pending_permissions()
            .iter()
            .filter(|p| p.request_id == id);
        if !requests
            .next()
            .is_some_and(|p| p.is_question() && p.ticket() == ticket)
            || requests.next().is_some()
        {
            return false;
        }
        if let Some(client) = &self.codex {
            client.can_answer_question(id)
        } else if let Some(client) = &self.acp {
            client.can_answer_question(id)
        } else {
            self.process.is_some()
        }
    }

    /// Submit an answer to the exact question offered earlier. This path
    /// never grants permissions, accepts a plan or interrupts the session.
    pub fn answer_question(
        &mut self,
        id: &str,
        ticket: u64,
        decision: Decision,
    ) -> Option<QuestionWrite> {
        if !self.accepts_question(id, ticket) {
            return None;
        }
        let allowed = match &decision {
            Decision::Allow { permissions, .. } if permissions.is_empty() => true,
            Decision::Deny {
                interrupt: false, ..
            } => false,
            _ => return None,
        };
        let (report, receipt) = crate::process::Report::pair();
        let queued = if let Some(client) = &mut self.codex {
            client.decide_with_receipt(id, &decision, Some(report))
        } else if let Some(client) = &mut self.acp {
            client.decide_with_receipt(id, &decision, Some(report))
        } else {
            self.process
                .as_ref()
                .is_some_and(|p| p.try_send(protocol::decision_line(id, &decision), Some(report)))
        };
        if !queued {
            return None;
        }
        self.thread.reserve_question(ticket);
        Some(QuestionWrite {
            receipt,
            ticket,
            allowed,
        })
    }

    /// Consume the reservation after a successful write, or put the
    /// question back unless the turn or request was cancelled meanwhile.
    pub fn finish_question_write(&mut self, result: WrittenQuestion) -> bool {
        if let Some(id) =
            self.thread
                .finish_question_write(result.ticket, result.allowed, result.written)
        {
            if let Some(client) = &mut self.acp {
                client.finish_question_write(&id);
            }
            if let Some(client) = &mut self.codex {
                client.finish_question_write(&id);
            }
        }
        result.written
    }

    /// Answers a permission request.
    pub fn decide(&mut self, request_id: &str, decision: Decision) {
        if self.thread.writing_question(request_id) {
            return;
        }
        let allowed = matches!(decision, Decision::Allow { .. });
        if let Decision::Allow { permissions, .. } = &decision
            && self.process.is_some()
        {
            self.remember_allowed(permissions);
        }
        if let Some(client) = &mut self.codex {
            client.decide(request_id, &decision);
        }
        if let Some(client) = &mut self.acp {
            client.decide(request_id, &decision);
        }
        if self.process.is_some() {
            self.tell(protocol::decision_line(request_id, &decision), None);
        }
        self.thread.permission_resolved(request_id, allowed);
        self.changed_now();
    }

    /// Keeps what the person accepted of Claude Code's suggestions (Always Allow) for later
    /// starts: allow rules as settings write them (`Bash(cargo test:*)`, `Read`) and folders.
    /// Only what the CLI keeps in the folder's own files, which it does not load in a folder
    /// the person has not trusted: a session's suggestion ends with it, the person's own
    /// settings load anyway.
    fn remember_allowed(&mut self, permissions: &[serde_json::Value]) {
        let kept_in_the_folder = |update: &&serde_json::Value| {
            matches!(
                update["destination"].as_str(),
                Some("localSettings" | "projectSettings")
            )
        };
        for update in permissions.iter().filter(kept_in_the_folder) {
            match update["type"].as_str() {
                Some("addRules") if update["behavior"] == "allow" => {
                    for rule in update["rules"].as_array().into_iter().flatten() {
                        let Some(tool) = rule["toolName"].as_str() else {
                            continue;
                        };
                        let rule = match rule["ruleContent"].as_str() {
                            Some(content) => format!("{tool}({})", escaped_rule(content)),
                            None => tool.to_owned(),
                        };
                        if !self.allowed.contains(&rule) {
                            self.allowed.push(rule);
                        }
                    }
                }
                Some("addDirectories") => {
                    for dir in update["directories"].as_array().into_iter().flatten() {
                        if let Some(dir) = dir.as_str().map(str::to_owned)
                            && !self.allowed_dirs.contains(&dir)
                        {
                            self.allowed_dirs.push(dir);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Applies what Codex's server reported.
    fn pump_codex(&mut self, now: Instant) -> bool {
        let settings = codex_settings!(self, self.resume.as_deref());
        let Some(client) = &mut self.codex else {
            return false;
        };
        let (changed, gone) = client.pump(&mut self.thread, &settings, now);
        let beside = client.take_side_events();
        // Kept past the server's end: a move to another account names it.
        if let Some(path) = client.thread_path()
            && self.rollout.as_deref() != Some(path)
        {
            self.rollout = Some(path.to_path_buf());
        }
        let said = client.take_link();
        let end = client.take_end();
        if client.take_models_changed() {
            self.models = codex_models(
                client
                    .models()
                    .map(|models| (models.to_vec(), client.default_model().map(str::to_string))),
            );
        }
        for note in said {
            self.link_said(note, now);
        }
        if let Some((code, stderr)) = end {
            let words = self.link_ended(code, &stderr, now);
            self.thread.process_exited(words, now);
            self.drop_codex();
        }
        if gone {
            // The next message starts another and resumes the thread.
            self.codex = None;
        }
        self.side_told(beside);
        self.hold_goal(now);
        changed
    }

    /// Applies what an ACP agent reported.
    fn pump_acp(&mut self, now: Instant) -> bool {
        // The session the conversation has, which a restarted agent continues
        // (the session opens once the agent has answered the handshake).
        let resume = self
            .thread
            .session_id()
            .map(str::to_string)
            .or_else(|| self.resume.clone());
        let settings = acp::Settings {
            cwd: &self.cwd,
            mode: self.mode,
            model: &self.model,
            model_named: self.model_named,
            resume: resume.as_deref(),
            fork: fork_of(&self.fork),
            agent_mode: self.agent_mode.as_deref(),
            effort: self.effort.as_deref(),
            fast: self.fast,
            mcp: &self.mcp.given.servers,
        };
        let Some(client) = &mut self.acp else {
            return false;
        };
        let (changed, gone) = client.pump(&mut self.thread, &settings, now);
        if client.take_models_changed() {
            let named = client
                .models()
                .filter(|_| self.model_named)
                .and_then(|models| model_named(models, &self.model));
            if let Some(model) = named {
                // From here on by its id, or as the Default it is in this chat's menu.
                self.model = match client.default_model() == Some(model.value.as_str()) {
                    true => "default".into(),
                    false => model.value.clone(),
                };
                self.model_named = self.model != "default";
            }
            self.models = acp_models(
                self.agent,
                client
                    .models()
                    .map(|models| (models.to_vec(), client.default_model().map(str::to_string))),
            );
        }
        if let Some(mode) = client.take_mode_changed() {
            // The agent left plan mode (or entered it) by itself.
            self.mode = mode;
        }
        if let Some(mode) = client.take_agent_mode_changed() {
            self.agent_mode = Some(mode);
        }
        if let Some(commands) = client.take_commands() {
            self.commands = commands;
        }
        let build = client.take_build();
        if gone {
            // The next message starts another and continues the session.
            self.acp = None;
        } else if build {
            // An approved plan: Cursor builds it in its agent mode.
            self.mode = PermissionMode::Ask;
            self.thread.push_user(BUILD_PLAN, Vec::new(), now);
            self.send_to_acp(BUILD_PLAN, &[]);
        }
        changed
    }

    /// Applies what the process reported. Returns whether anything changed.
    pub fn pump(&mut self, now: Instant) -> bool {
        let ran = self.link.is_some() && self.thread.is_running();
        let changed = if self.agent.speaks_acp() {
            self.pump_acp(now)
        } else if self.agent == Agent::Codex {
            self.pump_codex(now)
        } else {
            self.pump_claude(now)
        };
        // The new session of a chat that went back or was forked has its id: the chat goes
        // on in it.
        if self.fork.is_some() && self.thread.session_id().is_some() {
            self.fork = None;
        }
        if self.link.is_some() && (changed || ran) {
            self.moved_on(ran);
        }
        self.keep(now);
        changed
    }

    /// Applies what Claude Code reported.
    fn pump_claude(&mut self, now: Instant) -> bool {
        let goal_changed = self.pump_goal(now);
        let Some(process) = &self.process else {
            return goal_changed;
        };
        let events = process.drain();
        let changed = goal_changed || !events.is_empty();
        for event in events {
            if matches!(event, ProcessEvent::Message(_)) {
                self.heard_agent();
            }
            let Some(event) = self.not_of_goal(event, now) else {
                continue;
            };
            match event {
                ProcessEvent::Message(Incoming::ControlResponse { request_id, result }) => {
                    if self
                        .ultracode
                        .reading
                        .take_if(|id| *id == request_id)
                        .is_some()
                    {
                        self.settings_read(result);
                        continue;
                    }
                    // An answer to a read that a newer one replaced.
                    if request_id.starts_with("glint_settings_") {
                        continue;
                    }
                    // Nor is the answer to a side question the chat's, also a late one.
                    if side::is_request(&request_id) {
                        self.side_answered(&request_id, result);
                        continue;
                    }
                    let changed_settings = self.ultracode.changing.contains(&request_id);
                    if let Some(at) = self.stops.iter().position(|(id, _)| *id == request_id) {
                        let (_, call) = self.stops.remove(at);
                        if result.is_err() {
                            self.thread.stop_refused(&call);
                        }
                    }
                    if let Some(index) = self
                        .mcp
                        .requests
                        .iter()
                        .position(|(id, _)| *id == request_id)
                    {
                        let (_, request) = self.mcp.requests.remove(index);
                        self.mcp_answered(request, result, now);
                    } else if self.initialize_request.as_deref() == Some(&request_id) {
                        self.initialize_request = None;
                        if let Ok(info) = result {
                            self.initialized(&info);
                        }
                        self.read_settings();
                    } else if let Some((_, dry_run)) =
                        self.files_request.take_if(|(id, _)| *id == request_id)
                    {
                        self.files_answer = Some(FilesAnswer {
                            dry_run,
                            result: result
                                .map(|answer| Rewound::from_answer(&answer))
                                .map_err(FilesError::from),
                        });
                    } else if let Some((_, previous)) = self
                        .mode_request
                        .take_if(|(id, _)| *id == request_id)
                        .filter(|_| result.is_err())
                    {
                        // Refused (an older Claude Code has no auto mode): the
                        // chat stays in the mode the CLI is in.
                        let wanted = std::mem::replace(&mut self.mode, previous);
                        let error = result.err().map(|error| error.text).unwrap_or_default();
                        self.thread.push_notice(
                            Level::Error,
                            format!("Claude Code did not switch to {}: {error}", wanted.label()),
                        );
                    } else if let Err(error) = result {
                        self.thread.push_notice(Level::Error, error.text);
                    }
                    if changed_settings {
                        self.ultracode.changing.retain(|id| *id != request_id);
                        self.read_settings();
                    }
                }
                ProcessEvent::Message(Incoming::ControlProgress {
                    request_id,
                    retrying,
                }) => self.side_goes_on(&request_id, retrying),
                ProcessEvent::Link(note) => self.link_said(note, now),
                ProcessEvent::Message(message) => {
                    let message = self.thread.or_verdict(message);
                    match &message {
                        Incoming::AgentStarted { task_id } => {
                            self.agents.insert(task_id.clone());
                        }
                        Incoming::TaskEnded(ended) => {
                            let was = self.agents.remove(&ended.task_id);
                            // One the turn itself waited for brings nothing more.
                            let background = match &self.background {
                                Some(tasks) => tasks.contains(&ended.task_id),
                                None => was && !self.thread.is_running(),
                            };
                            if background {
                                self.thread
                                    .background_agents_changed(ended.goes_on, Instant::now());
                            }
                        }
                        Incoming::BackgroundAgents(tasks) => {
                            self.background = Some(tasks.clone());
                            self.thread.background_agents_changed(false, Instant::now());
                        }
                        _ => {}
                    }
                    if let Incoming::Status {
                        permission_mode: Some(mode),
                        ..
                    } = &message
                        && let Some(mode) = PermissionMode::from_cli(mode)
                    {
                        // The agent itself can leave plan mode.
                        self.mode = mode;
                    }
                    if let Incoming::Init(init) = &message
                        && !init.mcp_servers.is_null()
                    {
                        let glint: Vec<String> = self
                            .mcp
                            .given
                            .servers
                            .iter()
                            .map(|s| s.name.clone())
                            .collect();
                        self.mcp.statuses = status::claude_code(&init.mcp_servers, &glint);
                        // The init lists states only: their tools come with `mcp_status`.
                        self.ask_mcp_status(now);
                    }
                    let settings_may_differ =
                        matches!(message, Incoming::Result(_) | Incoming::CommandsChanged);
                    let ends = matches!(message, Incoming::Result(_));
                    let stopped = ends && self.thread.is_stopping();
                    if matches!(message, Incoming::Goal(GoalLine::Set(_))) {
                        self.goal_set_anew();
                    }
                    let not_yet = matches!(message, Incoming::Goal(GoalLine::NotYet(_)));
                    self.thread.wake(&message, now);
                    self.thread.apply(message, now);
                    if not_yet {
                        self.goal_round_over();
                    }
                    if ends {
                        self.goal_after_turn(stopped, now);
                    }
                    if settings_may_differ {
                        self.read_settings();
                    }
                }
                ProcessEvent::Failed(error) => {
                    // A message that never went is the chat's again.
                    self.link_ended(None, &error, now);
                    let quiet = self.side_ends(None, &error, now);
                    self.drop_process();
                    self.initialize_request = None;
                    self.start_failed = true;
                    self.files_unanswered(&error);
                    self.thread.process_exited((!quiet).then_some(error), now);
                    self.goal_after_exit(now);
                }
                ProcessEvent::Exited { code, stderr } if self.link.is_some() => {
                    let words = self.link_ended(code, &stderr, now);
                    let quiet = self.side_ends(code, words.as_deref().unwrap_or(&stderr), now);
                    self.drop_process();
                    self.initialize_request = None;
                    self.files_unanswered("Claude Code ended before it answered.");
                    self.thread.process_exited(words.filter(|_| !quiet), now);
                    self.goal_after_exit(now);
                }
                ProcessEvent::Exited { code, stderr } => {
                    let named = code.map_or("signal".to_string(), |code| format!("code {code}"));
                    let ended = if stderr.is_empty() {
                        format!("Claude Code exited ({named}).")
                    } else {
                        format!("Claude Code exited ({named}).\n{stderr}")
                    };
                    let quiet = self.side_ends(code, &ended, now);
                    self.drop_process();
                    self.files_unanswered("Claude Code ended before it answered.");
                    // `ssh` ends with 255 when the connection to the machine is lost: the chat says
                    // so, and the runner waits for the machine.
                    if let Some(remote) = &self.remote
                        && code == Some(glint_platform::remote::SSH_FAILED)
                    {
                        self.lost = true;
                        let lost = if stderr.is_empty() {
                            format!("Lost {}.", remote.name)
                        } else {
                            format!("Lost {}.\n{stderr}", remote.name)
                        };
                        self.thread.process_exited((!quiet).then_some(lost), now);
                        self.goal_after_exit(now);
                        continue;
                    }
                    let failed = code != Some(0) || self.thread.is_running();
                    self.thread
                        .process_exited((failed && !quiet).then_some(ended), now);
                    self.goal_after_exit(now);
                }
            }
        }
        changed
    }

    fn initialized(&mut self, info: &Value) {
        let text = |value: &Value, key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        if let Some(models) = info.get("models").and_then(Value::as_array) {
            let models: Vec<ModelInfo> = models
                .iter()
                .map(|model| ModelInfo {
                    value: text(model, "value"),
                    name: text(model, "displayName"),
                    description: text(model, "description"),
                    effort_levels: model
                        .get("supportedEffortLevels")
                        .and_then(Value::as_array)
                        .map(|levels| {
                            levels
                                .iter()
                                .filter_map(|level| level.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default(),
                    resolved_id: model
                        .get("resolvedModel")
                        .and_then(Value::as_str)
                        .filter(|id| !id.is_empty())
                        .map(str::to_string),
                    // Only named where it is there, by a CLI that gives the ids.
                    fast_mode: model.get("resolvedModel").is_some().then(|| {
                        model
                            .get("supportsFastMode")
                            .and_then(Value::as_bool)
                            .unwrap_or(false)
                    }),
                })
                .filter(|model| !model.value.is_empty())
                .collect();
            if !models.is_empty() {
                // Another machine's account may have others.
                if self.remote.is_none() {
                    *LISTED.lock().unwrap_or_else(|error| error.into_inner()) =
                        Some(models.clone());
                }
                self.models = models;
            }
        }
        if let Some(commands) = info.get("commands").and_then(Value::as_array) {
            self.commands = commands
                .iter()
                .map(|command| SlashCommand {
                    name: text(command, "name"),
                    description: text(command, "description"),
                    argument_hint: text(command, "argumentHint"),
                })
                .filter(|command| !command.name.is_empty())
                .collect();
        }
    }
}

/// The session a chat that went back or was forked starts its own from, and the point in it
/// (`None`: all of it); `None` when it starts afresh or goes on as it is.
fn fork_of(fork: &Option<ForkPoint>) -> Option<(&str, Option<&str>)> {
    match fork {
        Some(ForkPoint::From { session, at }) => Some((session.as_str(), at.as_deref())),
        Some(ForkPoint::Fresh) | None => None,
    }
}

/// A rule's text as Claude Code writes it in settings: `\`, `(` and `)` as `\\`, `\(` and
/// `\)`, which it reads back.
fn escaped_rule(content: &str) -> String {
    content
        .replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
}

/// The folder Codex's thread works in: the chat's, or on another machine the task's worktree
/// there as that machine writes it (the chat's own folder is this machine's mirror of it).
fn codex_cwd<'a>(cwd: &'a Path, remote: Option<&'a crate::remote::Remote>) -> &'a Path {
    match remote {
        Some(remote) if !remote.cwd.is_empty() => Path::new(&remote.cwd),
        _ => cwd,
    }
}

/// The MCP servers Codex's thread is given: none on another machine, since they name programs on
/// this one.
fn codex_servers<'a>(
    servers: &'a [crate::mcp::McpServer],
    remote: Option<&crate::remote::Remote>,
) -> &'a [crate::mcp::McpServer] {
    if remote.is_some() { &[] } else { servers }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{current_models, more_models};
    use crate::thread::EntryKind;
    use glint_platform::timing::HANG_GUARD;
    use serde_json::json;
    use std::time::Duration;
    // For the tests with a stand-in agent, which is a shell script.
    #[cfg(unix)]
    use crate::{
        fake::{self, Step, codex as server, workflow},
        test_chat::Chat,
    };

    /// A line of the stand-in's.
    #[cfg(unix)]
    fn say(line: Value) -> Step {
        Step::Say(line.to_string())
    }

    #[cfg(unix)]
    fn turn_result() -> Step {
        say(json!({"type": "result", "subtype": "success", "is_error": false, "duration_ms": 5}))
    }

    /// The answer to the host's last control request: `response` is its content.
    #[cfg(unix)]
    fn answers(response: Value) -> Step {
        say(json!({"type": "control_response", "response": {
            "subtype": "success", "request_id": "{request_id}", "response": response}}))
    }

    /// Claude Code refuses the host's last control request.
    #[cfg(unix)]
    fn refuses(error: &str) -> Step {
        say(json!({"type": "control_response", "response": {
            "subtype": "error", "request_id": "{request_id}", "error": error}}))
    }

    /// Claude Code's start, up to the first message of the session `id`, which it has read.
    #[cfg(unix)]
    fn claude_starts(id: &str) -> Vec<Step> {
        vec![
            Step::Read,
            fake::initialized(),
            fake::session_started(id),
            Step::Read,
        ]
    }

    /// The same with `more` after it.
    #[cfg(unix)]
    fn claude_then(id: &str, more: impl IntoIterator<Item = Step>) -> Vec<Step> {
        claude_starts(id).into_iter().chain(more).collect()
    }

    #[cfg(unix)]
    #[test]
    fn a_mode_the_running_cli_refuses_leaves_the_chat_as_it_was() {
        let steps = claude_then(
            "auto-1",
            [
                turn_result(),
                // An older Claude Code: no auto mode.
                Step::Read,
                refuses("Invalid permission mode: auto"),
                Step::Read,
            ],
        );
        let mut chat = Chat::new(Agent::Claude, "auto", &steps);
        chat.turn("hello");
        chat.set_mode(PermissionMode::Auto);
        assert_eq!(chat.mode(), PermissionMode::Auto, "shown at once");
        chat.until("the refusal", |chat| chat.mode() != PermissionMode::Auto);
        assert_eq!(chat.mode(), PermissionMode::Ask, "back to the CLI's");
        assert_eq!(
            chat.lines(3)[2]["request"],
            json!({"subtype": "set_permission_mode", "mode": "auto"})
        );
        assert_eq!(
            chat.told(),
            [
                "hello",
                "end",
                "! Claude Code did not switch to Auto: Invalid permission mode: auto"
            ]
        );
    }

    /// The steps of a stand-in Claude Code that starts session `id` and answers `turns`
    /// messages, each with a reply; it keeps what it was started with, and its checkpoint
    /// switch, in the folder it runs in.
    #[cfg(unix)]
    fn claude_turns(id: &str, turns: usize) -> Vec<Step> {
        let mut steps = vec![Step::Shell("env > started-with.env".into())];
        steps.extend(claude_starts(id));
        for turn in 0..turns {
            if turn > 0 {
                steps.push(Step::Read);
            }
            steps.push(says(turn, &format!("reply {turn}")));
            steps.push(turn_result());
        }
        steps
    }

    /// Claude Code says `text`, its reply number `turn`.
    #[cfg(unix)]
    fn says(turn: usize, text: &str) -> Step {
        say(
            json!({"type": "assistant", "uuid": format!("a{turn}"), "message": {
            "id": format!("m{turn}"), "content": [{"type": "text", "text": text}]}}),
        )
    }

    /// Going back to a message starts Claude Code's next session from the entry before it
    /// (`--resume`, `--fork-session`, `--resume-session-at`, as the transcript names it); the chat
    /// keeps what came before, hands back the message's text, and goes on in the new session once
    /// it reports; going back to the first message starts afresh. Claude Code keeps its file
    /// checkpoints in every start.
    #[cfg(unix)]
    #[test]
    fn claude_starts_from_a_point() {
        let mut chat = Chat::new(Agent::Claude, "rewind", &claude_turns("s1", 2));
        chat.turn("first");
        chat.turn("second");
        assert_eq!(chat.session_id(), Some("s1"));
        let env = std::fs::read_to_string(chat.dir.join("started-with.env")).expect("its env");
        assert!(
            env.lines()
                .any(|line| line == "CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING=true"),
            "{env}"
        );
        let messages: Vec<EntryId> = chat
            .thread()
            .entries()
            .iter()
            .filter(|entry| matches!(entry.kind, EntryKind::User { .. }))
            .map(|entry| entry.id)
            .collect();
        let [first, second] = messages[..] else {
            panic!("two messages: {:?}", chat.told())
        };
        // Claude Code's transcript of the session, as the chat finds it.
        let uuid = |entry| chat.thread().message_uuid(entry).expect("its name");
        let transcript = [
            json!({"type": "user", "uuid": uuid(first), "parentUuid": null,
                "message": {"role": "user", "content": "first"}}),
            json!({"type": "assistant", "uuid": "a0", "message": {"id": "m0", "role": "assistant",
                "content": [{"type": "text", "text": "reply 0"}]}}),
            json!({"type": "user", "uuid": uuid(second), "parentUuid": "a0",
                "message": {"role": "user", "content": "second"}}),
            json!({"type": "assistant", "uuid": "a1", "message": {"id": "m1", "role": "assistant",
                "content": [{"type": "text", "text": "reply 1"}]}}),
        ];
        let transcripts = chat.dir.join("transcripts");
        std::fs::create_dir_all(&transcripts).expect("transcripts");
        std::fs::write(
            transcripts.join("s1.jsonl"),
            transcript.map(|line| format!("{line}\n")).concat(),
        )
        .expect("the transcript");
        let in_dir = |session: &str| Some(transcripts.join(format!("{session}.jsonl")));

        // Back to the second message.
        let plan = chat.plan_back(second).expect("it can go back there");
        assert_eq!(plan.keep_before, Some(second));
        let found = plan.find_with(in_dir).expect("found in the transcript");
        let point = ForkPoint::From {
            session: "s1".into(),
            at: Some("a0".into()),
        };
        assert_eq!(found.point, point);
        let (text, attachments) = chat.go_back(&found).expect("gone back");
        assert_eq!((text.as_str(), attachments.len()), ("second", 0));
        assert_eq!(chat.told(), ["first", "· reply 0", "end"]);
        assert_eq!(chat.session_id(), None, "the old one is left as it was");
        assert!(chat.starts_anew());

        // The next message starts the new session from the entry before it.
        fake::write(&chat.dir, &claude_turns("s2", 1)).expect("the script");
        chat.turn("second, better");
        let args = fake::args(&chat.dir);
        assert!(
            args.contains("--resume\ns1\n--fork-session\n--resume-session-at\na0\n"),
            "{args}"
        );
        assert_eq!(chat.session_id(), Some("s2"), "it goes on in the new one");
        assert!(!chat.starts_anew());
        assert_eq!(
            chat.told(),
            [
                "first",
                "· reply 0",
                "end",
                "second, better",
                "· reply 0",
                "end"
            ]
        );

        // A later start continues the new session as it is.
        chat.end_agent();
        fake::write(&chat.dir, &claude_turns("s2", 1)).expect("the script");
        chat.turn("more");
        let args = fake::args(&chat.dir);
        assert!(args.contains("--resume\ns2\n"), "{args}");
        assert!(!args.contains("--fork-session"), "{args}");

        // Back to the first message: nothing before it, so a session of its own from
        // nothing.
        let found = chat
            .plan_back(first)
            .expect("it can go back there")
            .find_with(in_dir)
            .expect("nothing to read");
        assert_eq!(found.point, ForkPoint::Fresh);
        chat.go_back(&found).expect("gone back");
        assert!(chat.thread().entries().is_empty());
        fake::write(&chat.dir, &claude_turns("s3", 1)).expect("the script");
        chat.turn("from the start");
        let args = fake::args(&chat.dir);
        assert!(!args.contains("--resume"), "{args}");
        assert_eq!(chat.session_id(), Some("s3"));
    }

    /// Claude Code is asked what putting its files back to a message would change (a dry run), by
    /// the message's uuid, and its answer is read: the files, or why it cannot. One that ends
    /// before it answers ends the asking too, with why, so a chat that waits for the answer is not
    /// left waiting.
    #[cfg(unix)]
    #[test]
    fn claude_says_what_its_files_go_back_to() {
        let mut steps = claude_turns("f1", 1);
        steps.extend([
            Step::Read,
            answers(
                json!({"canRewind": true, "filesChanged": ["src/main.rs", "notes.md"],
                "insertions": 3, "deletions": 1}),
            ),
            Step::Read,
            answers(
                json!({"canRewind": false, "error": "No file checkpoint found for this message"}),
            ),
            // It ends without a word: `$$` in the step's subshell is the script's own shell.
            Step::Read,
            Step::Shell("kill $$".into()),
        ]);
        let mut chat = Chat::new(Agent::Claude, "rewind-files", &steps);
        chat.turn("change it");
        let message = chat.thread().entries()[0].id;
        let uuid = chat.thread().message_uuid(message).expect("its name");
        let request = json!({"subtype": "rewind_files", "user_message_id": uuid, "dry_run": true});
        let ask = |chat: &mut Chat, dry_run: bool| {
            assert!(chat.rewind_files(message, dry_run));
            assert!(chat.files_pending());
            chat.until("the answer", |chat| !chat.files_pending());
            let answer = chat.take_files_answer().expect("an answer");
            assert_eq!(answer.dry_run, dry_run);
            answer.result
        };
        let would = Rewound {
            can_rewind: true,
            error: None,
            files: vec!["src/main.rs".into(), "notes.md".into()],
            insertions: 3,
            deletions: 1,
        };
        assert_eq!(ask(&mut chat, true), Ok(would));
        assert_eq!(chat.read()[2]["request"], request);
        let refused = ask(&mut chat, false).expect("answered");
        assert!(!refused.can_rewind);
        assert_eq!(
            refused.error.as_deref(),
            Some("No file checkpoint found for this message")
        );
        let why = ask(&mut chat, false).expect_err("no answer came");
        assert!(matches!(why, FilesError::Gone(_)), "{why:?}");
        assert!(why.to_string().contains("Claude Code"), "{why}");
    }

    /// The chat's MCP servers for the tests: a local one with a secret in its environment
    /// and a remote one with a secret header.
    #[cfg(unix)]
    fn mcp_given() -> Given {
        use crate::mcp::{McpServer, Transport};
        let mut echo = McpServer::local("echo", "/usr/local/bin/mcp-echo", &[]);
        echo.env.insert("ECHO_TOKEN".into(), "s3cret-env".into());
        let mut linear = McpServer::remote("linear", Transport::Http, "https://mcp.linear.app/mcp");
        linear
            .headers
            .insert("Authorization".into(), "Bearer s3cret-header".into());
        Given {
            servers: vec![echo, linear],
            not_given: Vec::new(),
        }
    }

    /// The servers go with `mcp_set_servers` right after `initialize`, a stdio entry always with
    /// `args`; nothing about them (and no secret) is on the command line; no `--strict-mcp-config`.
    /// The statuses come from `init` and `mcp_status`.
    #[cfg(unix)]
    #[test]
    fn mcp_servers_go_over_stdin() {
        let steps = [
            Step::Read,
            fake::initialized(),
            Step::Read,
            answers(json!({"added": ["echo", "linear"], "removed": [], "errors": {}})),
            Step::Read,
            say(
                json!({"type": "system", "subtype": "init", "session_id": "m-1",
                "model": "claude-opus", "permissionMode": "default", "mcp_servers": [
                    {"name": "echo", "status": "pending"},
                    {"name": "linear", "status": "needs-auth"},
                    {"name": "mydb", "status": "connected"}]}),
            ),
            Step::Read,
            answers(json!({"mcpServers": [
                {"name": "echo", "status": "connected", "scope": "dynamic",
                    "tools": [{"name": "echo", "description": "Says it back"}]},
                {"name": "linear", "status": "needs-auth", "scope": "dynamic"},
                {"name": "mydb", "status": "connected", "scope": "user"}]})),
            turn_result(),
        ];
        let mut chat = Chat::new(Agent::Claude, "mcp-stdin", &steps);
        chat.set_mcp(mcp_given());
        chat.say("hello");
        let lines = chat.lines(4);
        assert_eq!(lines[0]["request"]["subtype"], "initialize");
        assert_eq!(
            lines[1]["request"],
            json!({"subtype": "mcp_set_servers", "servers": {
                "echo": {"type": "stdio", "command": "/usr/local/bin/mcp-echo", "args": [],
                    "env": {"ECHO_TOKEN": "s3cret-env"}},
                "linear": {"type": "http", "url": "https://mcp.linear.app/mcp",
                    "headers": {"Authorization": "Bearer s3cret-header"}}}})
        );
        assert_eq!(lines[2]["type"], "user");
        assert_eq!(lines[3]["request"]["subtype"], "mcp_status");
        chat.until("the tools", |chat| {
            let statuses = chat.mcp_statuses();
            statuses.iter().any(|status| !status.tools.is_empty())
        });
        let statuses = chat.mcp_statuses();
        assert_eq!(statuses[0].label("Claude Code"), "Connected · 1 tool");
        assert_eq!(statuses[1].state, State::NeedsSignIn);
        assert_eq!(statuses[2].scope, status::Scope::Own(Some("user".into())));

        let args = fake::args(&chat.dir);
        for word in ["s3cret", "--mcp-config", "--strict-mcp-config", "mcp-echo"] {
            assert!(!args.contains(word), "{args}");
        }
    }

    /// A server or a tool switched off in a chat is off at once, by `mcp_set_servers` with the
    /// chat's set and a deny rule in the flag settings, never by `mcp_toggle`, which writes the
    /// person's own settings. Glint's own server, and only it, is allowed unasked, from the start
    /// and as it comes and goes.
    #[cfg(unix)]
    #[test]
    fn a_chat_switch_sets_the_servers_again() {
        use crate::mcp::{McpServer, Origin};
        let steps = [
            Step::Read,
            fake::initialized(),
            Step::Read,
            Step::Read,
            turn_result(),
            Step::ReadAll,
        ];
        let mut chat = Chat::new(Agent::Claude, "mcp-switch", &steps);
        let glint = McpServer {
            origin: Origin::Glint,
            ..McpServer::local("glint", "/bin/glint", &["--mcp-chats"])
        };
        let mut given = mcp_given();
        given.servers.push(glint.clone());
        chat.set_mcp(given.clone());
        assert_eq!(chat.spawn_options().allowed, ["mcp__glint__*"]);
        chat.turn("hello");
        // linear off for this chat, and echo's `shout` tool; then Glint's own, and it is back.
        given.servers.retain(|server| server.name != "linear");
        given.servers[0].disabled_tools = vec!["shout".into()];
        chat.set_mcp(given.clone());
        given.servers.pop();
        chat.set_mcp(given.clone());
        given.servers.push(glint);
        chat.set_mcp(given);
        // What it is told once the turn has ended; it is asked for its settings too.
        let told = |chat: &Chat| -> Vec<Value> {
            let mut lines = chat.read();
            lines.retain(|line| line["request"]["subtype"] != "get_settings");
            lines[3..]
                .iter()
                .map(|line| match line["request"]["servers"].as_object() {
                    Some(servers) => json!([
                        line["request"]["subtype"],
                        servers.keys().collect::<Vec<_>>()
                    ]),
                    None => json!([line["request"]["subtype"], line["request"]["settings"]]),
                })
                .collect()
        };
        chat.until("it is told of all three", |chat| told(chat).len() >= 6);
        let deny = json!(["mcp__echo__shout"]);
        assert_eq!(
            told(&chat),
            [
                json!(["mcp_set_servers", ["echo", "glint"]]),
                json!(["apply_flag_settings", {"permissions": {"allow": ["mcp__glint__*"], "deny": deny}}]),
                json!(["mcp_set_servers", ["echo"]]),
                json!(["apply_flag_settings", {"permissions": {"deny": deny}}]),
                json!(["mcp_set_servers", ["echo", "glint"]]),
                json!(["apply_flag_settings", {"permissions": {"allow": ["mcp__glint__*"], "deny": deny}}]),
            ]
        );
    }

    /// Sign In sends `mcp_authenticate`, the page it returns is for the app to open, and the
    /// sign-in ends when the server reports connected; a refusal says why; Cancel stops waiting;
    /// Sign Out sends `mcp_clear_auth`.
    #[cfg(unix)]
    #[test]
    fn signs_in_to_an_mcp_server() {
        let linear = |status: &str| {
            answers(
                json!({"mcpServers": [{"name": "linear", "status": status, "scope": "dynamic"}]}),
            )
        };
        let page = "https://mcp.linear.app/authorize?x=1";
        let steps = [
            Step::Read,
            fake::initialized(),
            Step::Read,
            Step::Read,
            turn_result(),
            // Sign In.
            Step::Read,
            answers(json!({"authUrl": page, "requiresUserAction": true})),
            // The states before the person has finished, and after.
            Step::Read,
            linear("needs-auth"),
            Step::Read,
            linear("connected"),
            // A second Sign In.
            Step::Read,
            refuses("SDK auth failed: ECONNREFUSED"),
            // Sign Out.
            Step::Read,
        ];
        let mut chat = Chat::new(Agent::Claude, "mcp-sign-in", &steps);
        let mut given = mcp_given();
        given.servers.retain(|server| server.name == "linear");
        chat.set_mcp(given);
        chat.turn("hello");

        let step = |chat: &Chat| chat.mcp_sign_in_state().map(|state| state.step.clone());
        chat.mcp_sign_in("linear");
        assert_eq!(step(&chat), Some(McpSignInStep::Asking));
        chat.until("the page", |chat| {
            step(chat) == Some(McpSignInStep::Waiting)
        });
        assert_eq!(
            chat.lines(4)[3]["request"],
            json!({"subtype": "mcp_authenticate", "serverName": "linear"})
        );
        assert_eq!(chat.take_mcp_pages(), [page]);
        assert!(chat.take_mcp_pages().is_empty(), "opened once");
        // Still waiting after the first answer; asked again once the poll's time passed.
        chat.until("the first answer", |chat| {
            let statuses = chat.mcp_statuses();
            statuses.iter().any(|one| one.state == State::NeedsSignIn)
        });
        assert_eq!(step(&chat), Some(McpSignInStep::Waiting));
        assert!(chat.poll_mcp(Instant::now() + SIGN_IN_POLL), "asked again");
        chat.until("the end of it", |chat| step(chat).is_none());
        assert_eq!(chat.mcp_statuses()[0].state, State::Connected);

        chat.mcp_sign_in("linear");
        chat.until("the refusal", |chat| {
            step(chat) != Some(McpSignInStep::Asking)
        });
        assert_eq!(
            step(&chat),
            Some(McpSignInStep::Failed(
                "Claude Code could not sign you in to linear: SDK auth failed: ECONNREFUSED".into()
            ))
        );
        chat.mcp_cancel_sign_in();
        assert_eq!(step(&chat), None);

        chat.mcp_sign_out("linear");
        assert_eq!(
            chat.lines(8)[7]["request"],
            json!({"subtype": "mcp_clear_auth", "serverName": "linear"})
        );
    }

    /// What the person answers goes back to Claude Code: a step allowed with the call's own input,
    /// one denied with the words the person wrote, an MCP server's form filled in. Each question
    /// leaves the chat, and the turn goes on.
    #[cfg(unix)]
    #[test]
    fn what_the_person_answers_goes_back() {
        let asks = |request: &str, call: &str, command: &str| {
            [
                say(
                    json!({"type": "assistant", "message": {"id": format!("m-{call}"), "content": [
                    {"type": "tool_use", "id": call, "name": "Bash", "input": {"command": command}}]}}),
                ),
                say(
                    json!({"type": "control_request", "request_id": request, "request": {
                    "subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": call,
                    "input": {"command": command}}}),
                ),
                Step::ReadFor(r#""type":"control_response""#.into()),
            ]
        };
        let mut steps = claude_starts("sess-1");
        steps.extend(asks("p1", "t1", "ls"));
        steps.push(say(
            json!({"type": "user", "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "t1", "content": "a.txt"}]}}),
        ));
        steps.extend(asks("p2", "t2", "rm -rf build"));
        steps.extend([
            say(
                json!({"type": "control_request", "request_id": "e1", "request": {
                "subtype": "elicitation", "mcp_server_name": "linear", "message": "Which team?",
                "mode": "form", "requested_schema": {"type": "object",
                    "properties": {"team": {"type": "string"}}}}}),
            ),
            Step::ReadFor(r#""type":"control_response""#.into()),
            says(1, "One file."),
            turn_result(),
        ]);
        let mut chat = Chat::new(Agent::Claude, "answers", &steps);
        let built_in: Vec<String> = chat.models().iter().map(|one| one.value.clone()).collect();
        assert_eq!(built_in, ["default", "opus", "sonnet", "haiku"]);
        chat.say("list files");
        assert!(chat.thread().is_running());

        let asked = |chat: &Chat| {
            let pending = chat.thread().pending_permissions();
            pending.first().map(|one| one.request_id.clone())
        };
        chat.until("the first question", |chat| {
            asked(chat).as_deref() == Some("p1")
        });
        // Its answer to the first request came before: what it has takes over Glint's list.
        assert_eq!(chat.models().len(), 3);
        assert_eq!(chat.commands()[0].name, "compact");
        assert_eq!(chat.session_id(), Some("sess-1"));
        let input = chat.thread().pending_permissions()[0].request.input.clone();
        let permissions = Vec::new();
        chat.decide("p1", Decision::Allow { input, permissions });
        assert_eq!(asked(&chat), None);
        chat.until("the second question", |chat| {
            asked(chat).as_deref() == Some("p2")
        });
        chat.deny_with("p2", "keep the build folder", Instant::now());
        assert_eq!(asked(&chat), None);
        chat.until("the form", |chat| {
            !chat.thread().pending_mcp_questions().is_empty()
        });
        let filled = serde_json::Map::from_iter([("team".to_owned(), json!("eng"))]);
        chat.answer_mcp_question("e1", &Answer::Accept(filled));
        assert!(chat.thread().pending_mcp_questions().is_empty());
        chat.until("the turn's end", |chat| !chat.thread().is_running());

        let answered: Vec<Value> = chat
            .read()
            .into_iter()
            .filter(|line| line["type"] == "control_response")
            .map(|line| json!([line["response"]["request_id"], line["response"]["response"]]))
            .collect();
        assert_eq!(
            answered,
            [
                json!(["p1", {"behavior": "allow", "updatedInput": {"command": "ls"}}]),
                json!(["p2", {"behavior": "deny", "message": "keep the build folder"}]),
                json!(["e1", {"action": "accept", "content": {"team": "eng"}}]),
            ]
        );
        let result = chat
            .thread()
            .tool("t1")
            .and_then(|call| call.result.as_ref());
        assert_eq!(result.map(|result| result.text.as_str()), Some("a.txt"));
        assert_eq!(chat.told(), ["list files", "· One file.", "end"]);
    }

    /// The menu lists what Claude Code said it has, a model Glint has never
    /// heard of too; Glint's own list is what is left of it, under More models.
    #[test]
    fn claude_models_come_from_the_cli() {
        let mut session = Session::new(Path::new("/tmp"), "/nonexistent/claude-xyz");
        session.initialized(&json!({"models": [
            {"value": "default", "resolvedModel": "claude-opus-5-7",
             "displayName": "Default (recommended)",
             "description": "Use the default model (currently Opus 5.7) · $4/$20 per Mtok"},
            {"value": "opus", "resolvedModel": "claude-opus-5-7", "displayName": "Opus",
             "description": "Opus 5.7 · For complex work · $4/$20 per Mtok",
             "supportedEffortLevels": ["low", "high"]},
            {"value": "fable", "resolvedModel": "claude-fable-5-2", "displayName": "Fable",
             "description": "Fable 5.2 · For your toughest challenges",
             "supportsFastMode": true},
        ]}));
        let (current, more) = claude_models(session.models());
        let row = |info: &ModelInfo| (info.value.clone(), info.title(), info.fast_mode);
        assert_eq!(
            current.iter().map(row).collect::<Vec<_>>(),
            [
                ("claude-opus-5-7".into(), "Opus 5.7".into(), Some(false)),
                ("claude-fable-5-2".into(), "Fable 5.2".into(), Some(true)),
            ]
        );
        assert_eq!(current[0].effort_levels, ["low", "high"]);
        // Glint's own current models that the CLI no longer lists are earlier ones now.
        assert!(more.iter().any(|info| info.value == "claude-opus-5-6"));
        assert!(more.iter().all(|info| info.value != "claude-fable-5-2"));
        // The next chat knows them before its CLI starts.
        let next = Session::new(Path::new("/tmp"), "");
        assert_eq!(next.models(), session.models());

        // An older CLI gives no ids: Glint's own list.
        assert_eq!(
            claude_models(&default_models()),
            (current_models(), more_models())
        );
        // Named by its id where nothing lists it.
        assert_eq!(model_title(Agent::Claude, "claude-sonnet-6"), "Sonnet 6");
        assert_eq!(
            name_from_id("claude-opus-4-5-20251101"),
            "claude-opus-4-5-20251101"
        );
        assert_eq!(name_from_id("kimi-k3[reasoning=medium]"), "kimi-k3");
    }

    /// Asked for its commands, a Claude Code that is not there fails once, with a note that
    /// names the setting: typing on does not start it again, and nothing waits for its list.
    /// A message tries again.
    #[test]
    fn a_missing_cli_is_asked_for_its_commands_once() {
        let mut session = Session::new(Path::new("/tmp"), "/nonexistent/claude-xyz");
        assert!(session.commands_pending());
        session.list_commands();
        // The failed start comes back from the process's thread whenever it
        // does; the minute is a guard against a hang, not a window.
        let started = Instant::now();
        while session.commands_pending() && started.elapsed() < HANG_GUARD {
            session.pump(Instant::now());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!session.commands_pending(), "the start failed");
        assert!(session.process.is_none());
        let [note] = session.thread().entries() else {
            panic!("one note: {:?}", session.thread().entries())
        };
        assert!(format!("{note:?}").contains("claudePath"), "{note:?}");
        session.list_commands();
        assert!(session.process.is_none(), "not tried again");
        session.send("Hello", &[], Instant::now());
        assert!(session.process.is_some(), "a message tries again");
    }

    /// An agent of another protocol whose program is not there says so in the chat, with the
    /// setting that names it; with nothing set, where to get it.
    #[test]
    fn a_missing_cli_names_its_setting() {
        let cursor = "Cursor was not found. Install it (https://cursor.com/docs/cli/installation) or set \"glint.agent.cursorPath\" in settings.";
        assert_eq!(crate::launch::not_found(Agent::Cursor, ""), cursor);
        for (agent, words) in [
            (
                Agent::Cursor,
                "\"/nonexistent/agent\" (glint.agent.cursorPath) was not found.",
            ),
            (
                Agent::Codex,
                "\"/nonexistent/agent\" (glint.agent.codexPath) was not found.",
            ),
        ] {
            let mut session = Session::with_agent(agent, Path::new("/tmp"), "/nonexistent/agent");
            session.send("Hello", &[], Instant::now());
            let started = Instant::now();
            while session.thread().is_running() && started.elapsed() < HANG_GUARD {
                session.pump(Instant::now());
                std::thread::sleep(Duration::from_millis(10));
            }
            let [_, note] = session.thread().entries() else {
                panic!("the message and a note: {:?}", session.thread().entries())
            };
            assert!(
                matches!(&note.kind, EntryKind::Notice { text, .. } if text == words),
                "{note:?}"
            );
        }
    }

    /// Always Allow in a folder the person has not trusted: Claude Code keeps the rule in
    /// the folder's `.claude/settings.local.json`, which it does not load there, so the chat
    /// gives its rules to each later start of the CLI (an effort or a model switched, Trust
    /// Folder) and the person is not asked again. Only rules kept in the folder's files: a
    /// session's rule ends with the session, the person's own settings load anyway. A rule's
    /// text is escaped as Claude Code writes it (`\\`, `\(`, `\)`).
    #[test]
    fn always_allowed_rules_outlast_a_new_process() {
        let mut session = Session::new(Path::new("/tmp"), "/nonexistent/claude");
        let rules = |destination: &str, behavior: &str, rules: Value| {
            json!({"type": "addRules", "behavior": behavior, "destination": destination,
                "rules": rules})
        };
        let bash = |content: &str| json!({"toolName": "Bash", "ruleContent": content});
        let suggestions = vec![
            rules(
                "localSettings",
                "allow",
                json!([bash("cargo test:*"), {"toolName": "Read"}]),
            ),
            rules(
                "projectSettings",
                "allow",
                json!([bash(r"find . \( -name x \)")]),
            ),
            rules("session", "allow", json!([bash("ls:*")])),
            rules("userSettings", "allow", json!([{"toolName": "WebFetch"}])),
            rules("localSettings", "deny", json!([bash("rm:*")])),
            json!({"type": "addDirectories", "destination": "localSettings", "directories": ["/data"]}),
            json!({"type": "addDirectories", "destination": "session", "directories": ["/tmp/x"]}),
            json!({"type": "setMode", "mode": "acceptEdits", "destination": "session"}),
        ];
        let allow = |permissions: Vec<Value>| Decision::Allow {
            input: json!({}),
            permissions,
        };
        // The suggestions come from a running Claude Code.
        session.list_commands();
        session.decide("r1", allow(suggestions.clone()));
        session.decide("r2", allow(suggestions));
        session.decide("r3", allow(Vec::new()));
        let options = session.spawn_options();
        assert_eq!(
            options.allowed,
            [
                "Bash(cargo test:*)",
                "Read",
                r"Bash(find . \\\( -name x \\\))"
            ]
        );
        assert_eq!(options.allowed_dirs, ["/data"]);
    }

    /// A chat's agent works in the chat's folder, where a relative path leads, and Claude Code
    /// (`--append-system-prompt`) and Codex (`developerInstructions`) are told of a worktree after
    /// the file-link instructions; a Local chat is told nothing of it. A chat does not move while a
    /// turn runs, which would never end; ending its agent ends the turn and keeps the conversation.
    #[cfg(unix)]
    #[test]
    fn a_chat_runs_in_its_folder() {
        let held = claude_then("wt-1", [Step::Wait("never".into())]);
        let mut chat = Chat::new(Agent::Claude, "folder", &held);
        let worktree = ChatWorktree {
            path: chat.dir.join(".glint").join("worktrees").join("fix-it"),
            branch: "glint/fix-it".into(),
        };
        std::fs::create_dir_all(&worktree.path).expect("the worktree");
        chat.say("Look around");
        chat.until("the start", |chat| chat.session_id().is_some());
        assert!(!fake::args(&chat.dir).contains("worktree"));
        assert!(!chat.set_folder(&worktree.path, Some(worktree.clone())));
        assert_eq!((chat.cwd(), chat.worktree()), (&*chat.dir, None));
        chat.end_agent();
        assert!(!chat.thread().is_running());
        assert_eq!(chat.told()[0], "Look around");

        assert!(chat.set_folder(&worktree.path, Some(worktree.clone())));
        assert_eq!(chat.cwd(), worktree.path);
        assert_eq!(chat.worktree(), Some(&worktree));
        let write = Step::Write {
            path: "written.txt".into(),
            text: "from the agent".into(),
        };
        fake::write(&chat.dir, &claude_then("wt-1", [write, turn_result()])).expect("the script");
        chat.turn("Fix it");
        assert_eq!(
            std::fs::read_to_string(worktree.path.join("written.txt")).expect("in the worktree"),
            "from the agent\n"
        );
        assert!(!chat.dir.join("written.txt").exists());
        let args = fake::args(&chat.dir);
        let (_, told) = args
            .split_once("--append-system-prompt\n")
            .expect("the prompt is appended");
        assert!(told.starts_with(crate::links::FILE_LINKS), "{told}");
        let line = format!(
            "You are working in a git worktree at {}, on the branch glint/fix-it. Change files \
             only inside it.",
            worktree.path.display()
        );
        assert!(told.contains(&line), "{told}");

        let mut steps = server::handshake(true);
        steps.extend(server::thread("th-1"));
        steps.extend(server::next_turn("turn-1"));
        steps.extend(server::says("msg-1", "Done."));
        steps.extend(server::turn_ended("turn-1"));
        let mut codex = Chat::new(Agent::Codex, "folder-codex", &steps);
        codex.set_folder(&worktree.path, Some(worktree.clone()));
        codex.turn("Fix it");
        let lines = codex.read();
        let start = lines.iter().find(|line| line["method"] == "thread/start");
        let told = start.expect("thread/start")["params"]["developerInstructions"]
            .as_str()
            .unwrap_or_default();
        assert!(told.starts_with(crate::links::FILE_LINKS), "{told}");
        assert!(told.ends_with(&line), "{told}");
    }

    /// A message shown while the chat's worktree is made goes once it is, as one message, under the
    /// name it was shown with: a worktree chat's snapshot taken meanwhile under that name is the
    /// message's, also once the chat is read back from Claude Code's record. One that cannot go is
    /// taken back, and the chat is blank again.
    #[cfg(unix)]
    #[test]
    fn a_shown_message_goes_later_or_not_at_all() {
        let mut chat = Chat::new(Agent::Claude, "shown", &claude_then("s1", [turn_result()]));
        let note = chat.push_note(Level::Info, "Creating the worktree…");
        let shown = chat.show_message("Fix it", &[]);
        assert!(!chat.thread().is_running(), "nothing goes yet");
        let name =
            |session: &Session, entry| session.thread().message_uuid(entry).map(str::to_owned);
        let named = name(&chat, shown).expect("named when shown");
        chat.set_note(note, Level::Info, "Created glint/fix-it");
        chat.send_shown(shown, "Fix it", &[], Instant::now());
        chat.until("the turn's end", |chat| !chat.thread().is_running());
        assert_eq!(chat.told(), ["! Created glint/fix-it", "Fix it", "end"]);
        assert_eq!(name(&chat, shown).as_deref(), Some(named.as_str()));
        let sent = &chat.read()[1];
        assert_eq!(sent["uuid"], named.as_str());
        assert_eq!(sent["message"]["content"], "Fix it");

        for agent in [Agent::Claude, Agent::Codex, Agent::Cursor] {
            let mut other = Session::with_agent(agent, &chat.dir, "/nonexistent/agent");
            let shown = other.show_message("hi", &[]);
            assert!(name(&other, shown).is_some(), "{agent:?}");
            other.remove_entry(shown);
            assert!(other.thread().entries().is_empty());
        }
    }

    /// What a message offers (Edit, Rewind, Fork) is asked for each message drawn, at each frame:
    /// in a long chat it costs next to nothing, even for its first messages, which come before
    /// every point the agent named.
    ///
    /// Budget (`cargo perf-test`): asking for the first 20 messages of 2000 turns takes under 20
    /// ms.
    #[glint_perf_macros::perf]
    fn what_a_message_offers_costs_little_in_a_long_chat() {
        thread_local! {
            /// The chat of 2000 turns and its messages, made once a process: an iteration
            /// times the asking.
            static LONG_CHAT: (Session, Vec<EntryId>) = long_chat();
        }
        let asked = LONG_CHAT.with(|(session, messages)| {
            messages[..20]
                .iter()
                .map(|message| {
                    (
                        session.why_not_back(*message),
                        session.why_not_fork(*message),
                    )
                })
                .collect::<Vec<_>>()
        });
        assert!(
            asked
                .iter()
                .all(|(back, fork)| back.is_none() && fork.is_none()),
            "{asked:?}"
        );
    }

    /// A Codex chat of 2000 turns, each with a point to go back to, and its messages.
    fn long_chat() -> (Session, Vec<EntryId>) {
        let now = Instant::now();
        let end = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":10}"#;
        let mut session = Session::with_agent(
            Agent::Codex,
            Path::new("/nonexistent/project"),
            "/nonexistent/codex",
        );
        let mut messages = Vec::new();
        for turn in 0..2000 {
            let thread = &mut session.thread;
            messages.push(thread.push_user(&format!("message {turn}"), Vec::new(), now));
            let reply = format!(
                r#"{{"type":"assistant","message":{{"id":"m{turn}","content":[{{"type":"text","text":"done"}}]}}}}"#
            );
            thread.apply(crate::protocol::parse(&reply).expect("a reply"), now);
            thread.apply(crate::protocol::parse(end).expect("an end"), now);
            thread.add_mark(thread.last_entry(), "th-1", &format!("turn-{turn}"));
        }
        (session, messages)
    }

    /// An ACP agent's answer to the host's last request: `result` is JSON.
    #[cfg(unix)]
    fn acp_answers(result: &str) -> Step {
        Step::Say(format!(
            r#"{{"jsonrpc":"2.0","id":{{id}},"result":{result}}}"#
        ))
    }

    /// A stand-in ACP agent's start, up to the first prompt of the session `s-1`, which it has read.
    #[cfg(unix)]
    fn acp_starts() -> Vec<Step> {
        vec![
            Step::ReadFor(r#""method":"initialize""#.into()),
            acp_answers(
                r#"{"protocolVersion":1,"agentCapabilities":{"loadSession":true},"authMethods":[]}"#,
            ),
            Step::ReadFor(r#""method":"session/new""#.into()),
            acp_answers(r#"{"sessionId":"s-1"}"#),
            Step::ReadFor(r#""method":"session/prompt""#.into()),
        ]
    }

    /// A message sent while a turn runs waits in the chat's queue, whatever the agent. The agent is
    /// not told of it and the conversation does not show it until the turn ends; the waiting ones
    /// go in order, a turn each. A steered one goes into the running turn at once and is marked
    /// there; an agent that cannot take one (ACP) gets it from the queue.
    #[cfg(unix)]
    #[test]
    fn one_queue_for_every_agent() {
        let hold = || Step::Wait("hold".into());
        let claude = claude_then(
            "q-1",
            [
                says(0, "working"),
                Step::ReadFor("use the other file".into()),
                hold(),
                turn_result(),
                Step::Read,
                says(1, "two"),
                turn_result(),
                Step::Read,
                says(2, "three"),
                turn_result(),
                Step::Read,
            ],
        );
        let mut codex = server::handshake(true);
        codex.extend(server::thread("th-q"));
        for (turn, reply) in ["working", "two", "three"].into_iter().enumerate() {
            let id = format!("turn-{turn}");
            codex.extend(server::next_turn(&id));
            codex.extend(server::says(&format!("msg-{turn}"), reply));
            if turn == 0 {
                codex.push(server::request_of("turn/steer"));
                codex.push(server::answer_last(r#"{"turnId":"turn-0"}"#));
                codex.push(hold());
            }
            codex.extend(server::turn_ended(&id));
        }
        codex.push(Step::Read);
        let mut cursor = acp_starts();
        for (turn, reply) in ["working", "two", "three", "four"].into_iter().enumerate() {
            if turn > 0 {
                cursor.push(Step::ReadFor(r#""method":"session/prompt""#.into()));
            }
            cursor.push(say(
                json!({"jsonrpc": "2.0", "method": "session/update", "params": {
                "sessionId": "s-1", "update": {"sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": reply}}}}),
            ));
            if turn == 0 {
                cursor.push(hold());
            }
            cursor.push(acp_answers(r#"{"stopReason":"end_turn"}"#));
        }
        cursor.push(Step::Read);

        #[rustfmt::skip]
        let steered = ["first", "· working", "+ use the other file", "end",
            "second", "· two", "end", "third", "· three", "end"].as_slice();
        #[rustfmt::skip]
        let queued = ["first", "· working", "end", "second", "· two", "end",
            "third", "· three", "end", "use the other file", "· four", "end"].as_slice();
        for (agent, steps, steers, told) in [
            (Agent::Claude, claude, true, steered),
            (Agent::Codex, codex, true, steered),
            (Agent::Cursor, cursor, false, queued),
        ] {
            let mut chat = Chat::new(agent, &format!("queue-{}", agent.as_str()), &steps);
            assert_eq!(chat.can_steer(), steers, "{agent:?}");
            chat.say("first");
            chat.until("its first words", |chat| chat.told().len() == 2);
            for (text, how, waits) in [
                ("second", FollowUp::Queue, true),
                ("third", FollowUp::Queue, true),
                ("use the other file", FollowUp::Steer, !steers),
            ] {
                let went = chat.follow_up(text, &[], how, Instant::now());
                assert_eq!(
                    matches!(went, Went::Queued(_)),
                    waits,
                    "{agent:?}: {went:?}"
                );
                let last = chat.queued().last().map(|one| one.text.as_str());
                assert_eq!(last == Some(text), waits, "{agent:?}: {text}");
            }
            assert_eq!(chat.take_due(), None, "{agent:?}: a turn runs");
            let shown = if steers { &told[..3] } else { &told[..2] };
            assert_eq!(chat.told(), shown, "{agent:?}: while the turn runs");
            let knows = |chat: &Chat, text: &str| {
                let read = fake::received(&chat.dir);
                read.iter().any(|line| line.contains(text))
            };
            if steers {
                chat.until("the steered message", |chat| {
                    knows(chat, "use the other file")
                });
            }
            assert!(
                !knows(&chat, "second"),
                "{agent:?}: not while its turn runs"
            );
            fake::open_gate(&chat.dir, "hold").expect("the gate");
            chat.until("every turn", |chat| chat.told().len() == told.len());
            assert_eq!(chat.told(), told, "{agent:?}");
            assert!(chat.queued().is_empty() && !chat.thread().is_running());
        }
    }

    /// A turn the person stopped, or one that failed, sends nothing from the queue; sending a
    /// queued message now is the way on, and once its turn ends well the rest go on.
    #[cfg(unix)]
    #[test]
    fn stop_holds_the_queue() {
        let failed = || {
            say(
                json!({"type": "result", "subtype": "error_during_execution", "is_error": true,
                "duration_ms": 5}),
            )
        };
        let steps = claude_then(
            "q-stop",
            [
                // "one" is stopped.
                Step::ReadFor(r#""subtype":"interrupt""#.into()),
                failed(),
                // "three", sent now, fails.
                Step::ReadFor("three".into()),
                failed(),
                // "two", sent now, ends well, and "four" goes on by itself.
                Step::ReadFor("two".into()),
                turn_result(),
                Step::ReadFor("four".into()),
                turn_result(),
                Step::Read,
            ],
        );
        let mut chat = Chat::new(Agent::Claude, "queue-stop", &steps);
        chat.say("one");
        for text in ["two", "three", "four"] {
            chat.follow_up(text, &[], FollowUp::Queue, Instant::now());
        }
        // The messages that wait once `turns` turns ended: what the queue has due goes at once.
        let waiting_after = |chat: &mut Chat, turns: usize| {
            let ended = |one: &String| one.starts_with("end");
            chat.until("the turn's end", |chat| {
                chat.told().into_iter().filter(ended).count() == turns
            });
            assert!(!chat.send_due(Instant::now()));
            let waiting = chat.queued().iter().map(|one| (one.id, one.text.clone()));
            waiting.collect::<Vec<_>>()
        };
        chat.interrupt();
        let waiting = waiting_after(&mut chat, 1);
        let [(_, two), (three_id, three), (_, four)] = &waiting[..] else {
            panic!("a stopped turn holds the queue: {waiting:?}")
        };
        assert_eq!([two, three, four], ["two", "three", "four"]);
        assert!(chat.send_queued_now(*three_id));
        let waiting = waiting_after(&mut chat, 2);
        let [(two_id, two), (_, four)] = &waiting[..] else {
            panic!("a failed turn holds the queue: {waiting:?}")
        };
        assert_eq!([two, four], ["two", "four"]);
        chat.send_queued_now(*two_id);
        assert_eq!(waiting_after(&mut chat, 4), []);
        let failed = "end: The turn failed (error during execution)";
        let told = ["one", "end", "three", failed, "two", "end", "four", "end"];
        assert_eq!(chat.told(), told);
    }

    /// An agent that cannot steer gets the denial, then the reply as the next message, even when it
    /// ends the denied turn as cancelled.
    #[cfg(unix)]
    #[test]
    fn a_reply_to_an_acp_agent_goes_next() {
        let mut steps = acp_starts();
        steps.extend([
            say(
                json!({"jsonrpc": "2.0", "method": "session/update", "params": {
                "sessionId": "s-1", "update": {"sessionUpdate": "tool_call", "toolCallId": "t1",
                "title": "Delete build/", "kind": "delete", "status": "pending",
                "locations": [{"path": "build"}]}}}),
            ),
            say(
                json!({"jsonrpc": "2.0", "id": "perm-1", "method": "session/request_permission",
                "params": {"sessionId": "s-1", "toolCall": {"toolCallId": "t1"}, "options": [
                    {"optionId": "yes", "name": "Allow", "kind": "allow_once"},
                    {"optionId": "no", "name": "Reject", "kind": "reject_once"}]}}),
            ),
            Step::ReadFor(r#""perm-1""#.into()),
            acp_answers(r#"{"stopReason":"cancelled"}"#),
            Step::ReadFor(r#""method":"session/prompt""#.into()),
            acp_answers(r#"{"stopReason":"end_turn"}"#),
            Step::Read,
        ]);
        let mut chat = Chat::new(Agent::Cursor, "deny-acp", &steps);
        chat.say("clean up");
        chat.until("the request", |chat| {
            !chat.thread().pending_permissions().is_empty()
        });
        let request = chat.thread().pending_permissions()[0].request_id.clone();
        chat.deny_with(&request, "keep the build folder", Instant::now());
        assert!(chat.thread().pending_permissions().is_empty());
        chat.until("the reply's turn", |chat| {
            chat.told().last().is_some_and(|one| one == "end") && chat.told().len() == 4
        });
        assert_eq!(
            chat.told(),
            ["clean up", "end", "keep the build folder", "end"]
        );
        let prompts: Vec<Value> = chat
            .read()
            .into_iter()
            .filter(|line| line["method"] == "session/prompt")
            .collect();
        assert_eq!(prompts.len(), 2, "{prompts:?}");
        assert!(
            prompts[1].to_string().contains("keep the build folder"),
            "{prompts:?}"
        );
    }

    /// A chat with a stand-in Claude Code that says of ultracode what `first` says, and goes on
    /// with `more` once the first turn ended.
    #[cfg(unix)]
    fn ultracode_chat(name: &str, first: Step, more: impl IntoIterator<Item = Step>) -> Chat {
        let mut steps = vec![first];
        steps.extend(claude_then("ultra-1", [turn_result()]));
        steps.extend(more);
        Chat::new(Agent::Claude, name, &steps)
    }

    /// How many times the stand-in was asked what is in effect.
    #[cfg(unix)]
    fn reads(chat: &Chat) -> usize {
        let aside = fake::set_aside(&chat.dir);
        aside
            .iter()
            .filter(|line| line.contains("get_settings"))
            .count()
    }

    #[cfg(unix)]
    fn notices(chat: &Chat) -> Vec<String> {
        let told = chat.told().into_iter();
        told.filter_map(|one| one.strip_prefix("! ").map(str::to_owned))
            .collect()
    }

    /// What `apply_flag_settings` requests carried, in order.
    #[cfg(unix)]
    fn applied_settings(chat: &Chat) -> Vec<Value> {
        chat.read()
            .into_iter()
            .filter(|line| line["request"]["subtype"] == "apply_flag_settings")
            .map(|line| line["request"]["settings"].clone())
            .collect()
    }

    /// Nothing is read or changed, and no turn runs.
    #[cfg(unix)]
    fn settled(chat: &Chat) -> bool {
        !chat.thread().is_running()
            && chat.ultracode.applied.is_some()
            && chat.ultracode.reading.is_none()
            && chat.ultracode.changing.is_empty()
    }

    /// A running Claude Code takes fast mode at once, and says in a turn's result whether it was
    /// on.
    #[cfg(unix)]
    #[test]
    fn settings_are_read_when_they_can_change() {
        let mut more = vec![
            Step::Read,
            fake::done(),
            Step::Read,
            fake::done(),
            Step::Read,
            fake::done(),
            // A message, whose turn changes the commands and then ends.
            Step::Read,
            say(json!({"type": "system", "subtype": "commands_changed"})),
            Step::Read,
            fake::done(),
            say(
                json!({"type": "result", "subtype": "success", "is_error": false,
                "duration_ms": 5, "fast_mode_state": "on"}),
            ),
        ];
        more.extend(workflow::own_turn("ultra-1", "done"));
        more.push(workflow::own_turn_result());
        let first = fake::ultracode(false, false, true, "claude-opus-5-6");
        let mut chat = ultracode_chat("ultracode-reads", first, more);
        chat.turn("hello");
        chat.until("the first answers", settled);
        // After initialize and after the turn's result; the second may have replaced the
        // first before it was answered, never have waited beside it.
        assert_eq!(reads(&chat), 2);
        chat.set_fast(true);
        assert!(chat.ultracode.reading.is_none(), "not before the answer");
        chat.until("the switch", settled);
        assert_eq!(reads(&chat), 3, "after apply_flag_settings");
        chat.set_model("claude-sonnet-5-5");
        chat.until("the model", settled);
        assert_eq!(reads(&chat), 4, "after set_model");
        chat.set_mode(PermissionMode::Plan);
        chat.until("the mode", settled);
        assert_eq!(reads(&chat), 5, "after set_permission_mode");
        chat.read_settings();
        let first = chat.ultracode.reading.clone();
        chat.read_settings();
        assert_ne!(chat.ultracode.reading, first, "the newer one counts");
        chat.until("the newer one", settled);
        assert_eq!(reads(&chat), 7);
        chat.say("more");
        chat.until("the commands", |chat| {
            reads(chat) == 8 && chat.ultracode.reading.is_none()
        });
        assert!(chat.thread().is_running(), "on commands_changed");
        chat.set_fast(false);
        // After the switch, after the turn, and after the one Claude Code started.
        chat.until("the last turn", |chat| reads(chat) == 11 && settled(chat));
        assert_eq!(chat.thread().fast_mode_state(), Some("on"));
        assert_eq!(
            applied_settings(&chat),
            [json!({"fastMode": true}), json!({"fastMode": false})]
        );
        assert!(notices(&chat).is_empty(), "{:?}", notices(&chat));
    }

    /// Ultracode is shown as Claude Code has it, and each change that the person did not make is
    /// said once. What `/effort` typed in the chat changes becomes the chat's choice; what a
    /// settings file asks for stays the file's. Once the process has ended the chat shows its
    /// choice again, where the model can have it.
    #[cfg(unix)]
    #[test]
    fn the_chat_shows_what_claude_code_confirms() {
        let on = || fake::ultracode(true, true, true, "claude-opus-5-6");
        let more = [
            Step::Read,
            fake::ultracode(false, false, true, "claude-opus-5-6"),
            turn_result(),
            Step::Read,
            on(),
            turn_result(),
            Step::Read,
            fake::ultracode(false, true, false, "claude-opus-4-6"),
            turn_result(),
            Step::Read,
        ];
        let mut chat = ultracode_chat("ultracode-confirmed", on(), more);
        assert!(!chat.ultracode(), "nothing asked for, nothing known");
        let turn = |chat: &mut Chat, text: &str| {
            chat.turn(text);
            chat.until("what is in effect", settled);
            (chat.ultracode(), chat.ultracode_choice())
        };
        assert_eq!(turn(&mut chat, "hello"), (true, None));
        chat.read_settings();
        chat.until("the same again", settled);
        assert_eq!(turn(&mut chat, "/effort high"), (false, Some(false)));
        assert_eq!(turn(&mut chat, "/effort ultracode"), (true, Some(true)));
        assert_eq!(turn(&mut chat, "/model opus-4-6"), (false, Some(true)));
        assert_eq!(
            notices(&chat),
            [
                "Ultracode is on: Claude Code's settings turn it on.",
                "Ultracode is off: Claude Code turned it off.",
                "Ultracode is on: Claude Code turned it on.",
                "Ultracode is off: Opus 4.6 does not support it.",
            ]
        );
        chat.end_agent();
        assert_eq!(chat.ultracode.applied, None);
        assert!(chat.ultracode(), "the choice again");
        // What the chosen model lacks is known without a process.
        chat.set_model("claude-opus-4-6");
        assert!(!chat.ultracode());
        assert_eq!(
            chat.no_ultracode(),
            Some(NoUltracode::Model("Opus 4.6".into()))
        );
    }

    /// And an effort picked before the first read.
    #[cfg(unix)]
    #[test]
    fn effort_switches_the_running_cli_with_ultracode() {
        let on = || fake::ultracode(true, true, true, "claude-opus-5-6");
        let taken = [Step::Read, fake::done(), Step::Read, fake::done()];
        let mut chat = ultracode_chat("ultracode-effort", on(), taken);
        chat.set_ultracode_choice(Some(true));
        chat.turn("hello");
        chat.until("the first answers", settled);
        for effort in [Some("high"), None] {
            chat.set_effort(effort);
            chat.until("the effort", settled);
        }
        assert_eq!(
            applied_settings(&chat),
            [
                json!({"effortLevel": "high", "ultracode": true}),
                json!({"effortLevel": null, "ultracode": true}),
            ]
        );
        assert!(!chat.restart_when_idle, "the process stays");
        assert!(notices(&chat).is_empty(), "{:?}", notices(&chat));

        // Picked while Claude Code starts: it waits to know what a settings file turned on.
        let taken = [Step::Read, fake::done()];
        let mut chat = ultracode_chat("ultracode-early-effort", on(), taken);
        chat.say("hello");
        chat.set_effort(Some("low"));
        chat.until("the effort", |chat| {
            settled(chat) && !chat.ultracode.effort_waits
        });
        assert_eq!(
            applied_settings(&chat),
            [json!({"effortLevel": "low", "ultracode": true})]
        );
    }

    /// Both a CLI to replace for its effort and one updated on disk go through the same check.
    #[cfg(unix)]
    #[test]
    fn no_replacement_while_a_workflow_runs() {
        let mut steps = claude_starts("ultra-1");
        steps.extend(workflow::launched("w1", "greet"));
        steps.extend([
            // It also asks for a newer Claude Code, which only a new process would be.
            say(json!({"type": "result", "subtype": "success", "is_error": true, "result":
                "Claude Code 2.1.100 does not support this model: version 2.1.200 or newer is required"})),
            // The second message comes to this process.
            Step::Read,
            turn_result(),
            workflow::ended("w1", "stopped"),
        ]);
        let mut chat = Chat::new(Agent::Claude, "ultracode-replace", &steps);
        chat.turn("hello");
        // It refuses `get_settings`: an older Claude Code, whose effort needs a new start.
        chat.until("the refusal", |chat| chat.ultracode.refused);
        chat.set_effort(Some("high"));
        assert!(chat.restart_when_idle);
        assert!(chat.is_working());
        assert!(chat.thread().needs_update().is_some());
        chat.say("and then?");
        assert!(chat.restart_when_idle, "the same process took it");
        chat.until("the workflow's end", |chat| !chat.is_working());
        let messages = chat.read();
        let messages = messages.iter().filter(|line| line["type"] == "user");
        assert_eq!(messages.count(), 2);
        assert!(!fake::args(&chat.dir).contains("--effort"));
        chat.say("now");
        assert!(!chat.restart_when_idle, "replaced");
        chat.until("the new start", |chat| {
            let args = fake::args(&chat.dir);
            args.contains("--effort\nhigh") && args.contains("--resume\nultra-1")
        });
    }

    /// Glint tells Claude Code that a workflow has a stop of its own, which spares background
    /// subagents from an interrupt too. Stop ends those by their tasks, and the workflow goes on
    /// until it is stopped itself; a stop that Claude Code refused can be asked for again.
    #[cfg(unix)]
    #[test]
    fn stop_ends_background_agents_and_spares_a_workflow() {
        let task = |id: &str, kind: &str| {
            say(json!({"type": "system", "subtype": kind, "task_id": id,
                "tool_use_id": format!("t-{id}"), "task_type": "local_agent", "status": "completed"}))
        };
        let mut steps = claude_starts("ultra-1");
        steps.extend([
            task("a1", "task_started"),
            task("a2", "task_started"),
            task("a1", "task_notification"),
        ]);
        steps.extend(workflow::launched("w1", "greet"));
        steps.extend([
            Step::ReadFor(r#""subtype":"stop_task""#.into()),
            turn_result(),
            Step::ReadFor(r#""subtype":"stop_task""#.into()),
            refuses("no such task"),
            Step::ReadFor(r#""subtype":"stop_task""#.into()),
        ]);
        let mut chat = Chat::new(Agent::Claude, "ultracode-stop", &steps);
        chat.say("hello");
        chat.until("the workflow", |chat| chat.thread().has_running_workflow());
        chat.interrupt();
        chat.until("the turn's end", |chat| !chat.thread().is_running());
        assert!(chat.is_working(), "the workflow goes on");

        let stopping = |chat: &Chat| {
            let run = chat.thread().running_workflows().next();
            run.is_some_and(|(_, run)| run.stopping)
        };
        assert!(chat.stop_workflows());
        assert!(stopping(&chat));
        assert!(!chat.stop_workflows(), "it was asked already");
        chat.until("the refusal", |chat| !stopping(chat));
        assert!(chat.is_working(), "it runs on");
        assert!(chat.stop_workflows());
        let stops = |chat: &Chat| -> Vec<Value> {
            let read = chat.read().into_iter();
            read.filter(|line| line["request"]["subtype"] == "stop_task")
                .map(|line| line["request"]["task_id"].clone())
                .collect()
        };
        chat.until("the last stop", |chat| stops(chat).len() == 3);
        assert_eq!(stops(&chat), ["a2", "task-w1", "task-w1"]);
    }

    #[test]
    fn a_task_grants_only_its_own_folder_and_command() {
        let mut session = Session::new(Path::new("/tmp"), "claude");
        assert!(session.spawn_options().allowed_dirs.is_empty());
        session.set_task_env(Path::new("/tmp/tasks/001"), "builder");
        let options = session.spawn_options();
        assert_eq!(options.allowed_dirs, ["/tmp/tasks/001"]);
        assert_eq!(options.allowed, [r#"Bash("$GLINT" task:*)"#]);
    }

    fn remote_pc() -> crate::remote::Remote {
        crate::remote::Remote {
            machine: glint_platform::remote::Machine {
                ssh: "glint".into(),
                target: "key".into(),
                platform: glint_platform::Platform::Windows,
                shell: glint_platform::remote::Shell::PowerShell,
                carrier: glint_platform::remote::Carrier::Link {
                    state: "link".into(),
                    addresses: Vec::new(),
                },
            },
            id: "pc".into(),
            name: "Home PC".into(),
            cwd: r"C:\work\glint".into(),
            folder: r"C:\work".into(),
            claude: String::new(),
            codex: String::new(),
            session: None,
            max: 2,
            chat: false,
        }
    }

    /// On another machine the same is allowed for the copy there, and `GLINT` is left for that
    /// machine to say; a folder of this one means nothing there and is not sent.
    #[test]
    fn a_task_there_may_use_its_command() {
        let copy = r"C:\work\glint\.glint\guest-tasks\001-task";
        let mut session = Session::new(Path::new("/tmp"), "claude");
        session.set_remote(Some(remote_pc()));
        session.set_task_env(Path::new("/tmp/tasks/001"), "builder");
        assert!(session.started_env().is_empty());
        assert!(session.spawn_options().allowed.is_empty());

        session.set_task_there(copy, "builder");
        let options = session.spawn_options();
        assert_eq!(options.allowed_dirs, [copy]);
        assert_eq!(options.allowed, [r#"Bash("$GLINT" task:*)"#]);
        let names =
            |env: &[(String, String)]| env.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
        assert_eq!(
            names(session.started_env()),
            ["GLINT_TASK", "GLINT_ROLE", "GLINT_AGENT"]
        );
        let started = crate::process::remote_env(
            session.remote.as_ref().unwrap(),
            None,
            session.started_env(),
        );
        assert!(started.contains(&("GLINT_TASK".into(), copy.into())));
        // Codex may write there whatever machine it runs on.
        let codex = crate::codex::Client::start_on(
            "",
            Path::new("/tmp"),
            None,
            session.remote.as_ref(),
            session.started_env(),
            None,
            Arc::default(),
        );
        assert_eq!(codex.task_root.as_deref(), Some(copy));
        // A chat that comes back to this machine is not told of the other one's folder.
        session.set_remote(None);
        assert!(session.started_env().is_empty());
        assert!(session.spawn_options().allowed_dirs.is_empty());
    }
}
