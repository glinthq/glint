//! The conversation a chat shows: a list of entries (the person's messages, the
//! agent's text and thinking, its tool calls with their results, notices) built
//! from the CLI's messages, plus what is pending (a running turn, permission
//! requests). No I/O and no clock of its own, so it replays recorded sessions
//! deterministically.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

mod goal;
#[cfg(test)]
mod panel_tests;

use crate::agent::Agent;
pub use crate::amounts::short_tokens;
use crate::attachment::Attachment;
use crate::goal::{CommandNote, Goal};
use crate::mcp::question::McpQuestion;
use crate::protocol::{
    AssistantMessage, Block, ControlRequest, Incoming, PermissionRequest, StreamEvent, TurnResult,
    UserBlock, UserMessage,
};
use crate::workflow::{TaskEnded, WORKFLOW_TOOL, WorkflowRun, WorkflowStarted};

/// A stable handle for an entry (UI state such as "expanded" keys on it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct EntryId(pub u64);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: EntryId,
    pub kind: EntryKind,
}

// Most entries of a session are tool calls: boxing them would cost an allocation
// each to shrink the few that are not.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum EntryKind {
    /// What the person sent.
    User {
        text: String,
        /// Pictures, files and folders sent with it.
        attachments: Vec<Attachment>,
    },
    /// The agent's reply (Markdown).
    Text {
        text: String,
        streaming: bool,
    },
    /// The agent's reasoning.
    Thinking {
        text: String,
        streaming: bool,
        /// How long it thought, when the stream was watched live.
        duration: Option<Duration>,
    },
    Tool(ToolCall),
    Notice {
        level: Level,
        text: String,
    },
    /// A turn finished.
    TurnEnd(TurnSummary),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    Info,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolStatus {
    /// The model is still writing the call's input.
    Preparing,
    Running,
    Done,
    Failed,
    /// The person said no.
    Denied,
    /// The turn ended (or was stopped) before a result came.
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolResult {
    pub text: String,
    pub images: usize,
    /// The CLI's structured output for the tool, when it sent one.
    pub structured: Option<Value>,
    pub is_error: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub tool_use_id: String,
    pub name: String,
    pub input: Value,
    /// The input's JSON text while it streams (may be cut mid-token).
    pub partial_input: String,
    pub status: ToolStatus,
    pub result: Option<ToolResult>,
    pub duration: Option<Duration>,
    /// A subagent's own messages (the `Task` tool).
    pub children: Vec<Entry>,
    /// The workflow the call started: it goes on after the call's result, and after the turn.
    pub workflow: Option<Box<WorkflowRun>>,
    #[serde(with = "crate::saved::moment")]
    started: Option<Instant>,
}

impl ToolCall {
    /// A finished call of `name` with `input` and no result yet, as a chat read back
    /// from elsewhere (or a test) builds one.
    pub fn new(tool_use_id: &str, name: &str, input: Value) -> Self {
        Self {
            tool_use_id: tool_use_id.to_string(),
            name: name.to_string(),
            input,
            partial_input: String::new(),
            status: ToolStatus::Done,
            result: None,
            duration: None,
            children: Vec::new(),
            workflow: None,
            started: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TurnSummary {
    pub duration: Duration,
    /// What this turn cost at API prices; `None` when it cannot be told (a
    /// chat reopened from a transcript that kept no running total).
    pub cost_usd: Option<f64>,
    /// What the whole conversation has cost so far, this turn included (when
    /// known).
    pub session_cost_usd: Option<f64>,
    /// The person stopped it.
    pub stopped: bool,
    /// It failed; the text says why (unless a notice above already did).
    pub error: Option<String>,
    /// The uuids of the messages this turn answered, as the CLI named them (Claude Code
    /// names them in its result); empty when it did not say (an older CLI, another
    /// agent, a chat read back from its transcript).
    pub answered: Vec<String>,
}

/// A permission request waiting for the person.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PendingPermission {
    pub request_id: String,
    pub request: PermissionRequest,
    // A protocol may reuse an id after resolution or reconnection. Its
    // earlier card must never resolve the new request, even for identical
    // words. A clone keeps this identity for the life of the request.
    ticket: u64,
    question: bool,
}

impl PendingPermission {
    fn new(request_id: String, request: PermissionRequest, question: bool) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            request_id,
            request,
            question,
            ticket: NEXT.fetch_add(1, Ordering::Relaxed),
        }
    }

    /// Whether the protocol asked for answers, rather than approval to use a tool.
    pub fn is_question(&self) -> bool {
        self.question
    }

    /// Whether this is still the request that a control was built for.
    pub fn same_request(&self, other: &Self) -> bool {
        self.ticket == other.ticket
    }

    /// This request's identity within Glint, independent of the agent's RPC id.
    /// A subscriber can compare tickets without retaining the tool arguments.
    pub fn ticket(&self) -> u64 {
        self.ticket
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Streaming {
    message_id: String,
    /// Content block index → entry, and whether the complete block has arrived.
    blocks: Vec<(usize, EntryId, bool)>,
    /// When each thinking block started.
    #[serde(with = "crate::saved::moments")]
    thinking: Vec<(EntryId, Instant)>,
}

/// One conversation. Feed it [`Incoming`] messages; read `entries()`.
///
/// Written with serde it is everything but its entries, for a chat's record
/// ([`crate::remote_chat`]), which keeps those as they change.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Thread {
    #[serde(skip)]
    entries: Vec<Entry>,
    next_id: u64,
    running: bool,
    #[serde(with = "crate::saved::moment")]
    turn_started: Option<Instant>,
    /// Claude Code began the running turn by itself, after a background task.
    own_turn: bool,
    /// How many entries there were when Claude Code began that turn by itself: one that ends
    /// with no more said nothing.
    woken_at: Option<usize>,
    /// The `Workflow` calls whose runs still go, oldest first.
    workflows: Vec<String>,
    /// Until when the turn Claude Code starts after a workflow is waited for: the chat still works
    /// in the moment between the two.
    #[serde(with = "crate::saved::moment")]
    goes_on_until: Option<Instant>,
    /// A workflow ended while a turn ran: what it brought is told after that turn, if the turn
    /// did not take it in.
    ended_in_turn: bool,
    interrupt_requested: bool,
    /// It was Glint that asked, between two rounds of a goal the person cleared: the turn is over,
    /// not stopped.
    round_over: bool,
    status: Option<String>,
    permissions: Vec<PendingPermission>,
    // Issued to the writer but not yet consumed. Another surface must
    // not be able to answer a reserved question a second time.
    writing_questions: Vec<PendingPermission>,
    /// MCP servers' questions waiting for the person.
    #[serde(skip)]
    mcp_questions: Vec<McpQuestion>,
    denied: Vec<String>,
    streaming: Streaming,
    session_id: Option<String>,
    model: Option<String>,
    permission_mode: Option<String>,
    /// The conversation's running cost as the CLI last reported it (its
    /// `total_cost_usd` counts the whole session, across `--resume`); `None`
    /// while it is not known (a recorded chat without a running total).
    session_cost: Option<f64>,
    /// Fast mode as the last turn left it (`"on"`, `"off"`, `"cooldown"`).
    fast_mode_state: Option<String>,
    /// The last turn failed because the CLI is not signed in.
    needs_sign_in: bool,
    /// The last turn failed because the CLI is too old for the model.
    outdated: Option<Outdated>,
    /// Whose conversation this is (its notices name the agent).
    #[serde(skip)]
    agent: Agent,
    /// The uuids the person's messages went with, by entry (Claude Code reports which
    /// of them a turn answered).
    message_ids: Vec<(EntryId, String)>,
    /// Messages Claude Code took while a turn ran and has not started yet: it starts
    /// each in a turn of its own once the running one ends (or joins it to the running
    /// one), so the chat is still busy after that turn's result.
    cli_queue: Vec<String>,
    /// The person's messages sent while a turn ran: each joined that turn or waited for it, so the
    /// agent's record has no point just before one to go back to.
    sent_running: Vec<EntryId>,
    /// The person's messages steered into a running turn: drawn with a mark.
    steered: Vec<EntryId>,
    /// Points the agent named in its record, oldest first: Codex's turns, an ACP agent's fork
    /// cursors.
    marks: Vec<Mark>,
    /// Points to place just before the person's next message (an ACP agent's replay names
    /// the point before a message ahead of the message): the session and the point.
    marks_before_next: Vec<(String, String)>,
    /// The "Conversation compacted" notices: the agent no longer has what is above the last one.
    compactions: Vec<EntryId>,
    /// The sessions this chat went back or was forked from, oldest first: the messages it kept from
    /// one are in that session's record.
    origins: Vec<String>,
    /// The summaries compactions left, by their notice.
    compaction_summaries: Vec<(EntryId, String)>,
    /// What each compaction's `compact_boundary` said, by its notice, so the UI can word
    /// the notice in the person's language.
    compaction_details: Vec<(EntryId, crate::protocol::Compaction)>,
    /// What the agent works towards turn after turn, as it last said.
    goal: Option<Goal>,
    /// The notices of Codex's commands and goals, by entry, so the UI can word them in the person's
    /// language.
    command_notes: Vec<(EntryId, CommandNote)>,
    /// The plan's windows as this chat's agent reported them; the app keeps one set per agent from
    /// every chat's.
    limits: crate::usage::Limits,
    /// How full the context is, as the last top-level request held it.
    context: Option<crate::usage::ContextFill>,
    /// The running turn met the plan's limit: the window that refused it, when the
    /// agent named one.
    turn_limited: Option<Option<crate::usage::Window>>,
    /// The error notice of the running turn that the limit caused (Claude Code's
    /// synthetic `rate_limit` message).
    limit_notice: Option<EntryId>,
    /// Turns the plan's limit stopped.
    limit_stops: Vec<LimitStop>,
    #[serde(skip)]
    revision: u64,
    /// Which top-level entries changed, so a view looks only at those.
    #[serde(skip)]
    changes: ChangeLog,
}

/// A point in a thread's changes: [`Thread::changed_since`] says what changed after it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChangeMark {
    /// The thread it belongs to: a mark of another thread knows nothing of this one.
    thread: u64,
    /// How many changes the thread had seen.
    seq: u64,
}

/// What changed in a thread since a [`ChangeMark`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Changed {
    /// Anything may have: entries went away, were cut, or the mark is too old (or of
    /// another thread) to tell.
    All,
    /// Only these top-level entries, by index, in order: each grew, changed, was added, or
    /// a step under it did. Empty: no entry changed.
    Entries(Vec<usize>),
}

/// How many changes a thread remembers by entry. A view that looks less often than that
/// is told [`Changed::All`]: it was not looking anyway.
const CHANGES_KEPT: usize = 4096;

/// The top-level entries that changed, newest last. A stream of deltas to one reply keeps one
/// record, so what a view reads after a burst is the few entries it touched, however long the chat.
#[derive(Debug)]
struct ChangeLog {
    /// Which thread this is (see [`ChangeMark::thread`]).
    thread: u64,
    /// The number of the last change.
    seq: u64,
    /// The last change after which no index can be trusted (entries went away or moved).
    all_at: u64,
    /// The last change forgotten to keep the log short.
    dropped_at: u64,
    /// Each change: its number and the index of the top-level entry it touched.
    log: std::collections::VecDeque<(u64, usize)>,
}

impl Default for ChangeLog {
    fn default() -> Self {
        static THREADS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            thread: THREADS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            seq: 0,
            all_at: 0,
            dropped_at: 0,
            log: std::collections::VecDeque::new(),
        }
    }
}

impl ChangeLog {
    /// The top-level entry at `index` changed.
    fn entry(&mut self, index: usize) {
        self.seq += 1;
        match self.log.back_mut() {
            // A run of changes to one entry (a streamed reply) is one record.
            Some((seq, last)) if *last == index => *seq = self.seq,
            _ => {
                self.log.push_back((self.seq, index));
                if self.log.len() > CHANGES_KEPT
                    && let Some((seq, _)) = self.log.pop_front()
                {
                    self.dropped_at = seq;
                }
            }
        }
    }

    /// Any entry may have changed, and indices moved.
    fn all(&mut self) {
        self.seq += 1;
        self.all_at = self.seq;
        self.log.clear();
    }

    fn mark(&self) -> ChangeMark {
        ChangeMark {
            thread: self.thread,
            seq: self.seq,
        }
    }

    fn since(&self, mark: ChangeMark) -> Changed {
        if mark.thread != self.thread || mark.seq < self.all_at || mark.seq < self.dropped_at {
            return Changed::All;
        }
        let mut indices: Vec<usize> = self
            .log
            .iter()
            .rev()
            .take_while(|(seq, _)| *seq > mark.seq)
            .map(|(_, index)| *index)
            .collect();
        indices.sort_unstable();
        indices.dedup();
        Changed::Entries(indices)
    }
}

/// Whether `entry` is the entry `id` or holds it among its steps (a subagent's).
fn holds(entry: &Entry, id: EntryId) -> bool {
    entry.id == id
        || matches!(&entry.kind, EntryKind::Tool(tool) if tool.children.iter().any(|child| holds(child, id)))
}

/// Whether `entry` is the tool call `tool_use_id` or holds it among its steps.
fn holds_tool(entry: &Entry, tool_use_id: &str) -> bool {
    match &entry.kind {
        EntryKind::Tool(tool) => {
            tool.tool_use_id == tool_use_id
                || tool
                    .children
                    .iter()
                    .any(|child| holds_tool(child, tool_use_id))
        }
        _ => false,
    }
}

/// A turn that the plan's limit stopped: the chat shows a card in place of its error.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LimitStop {
    /// The turn's end.
    pub turn_end: EntryId,
    /// The error notice the limit wrote above it, which the card replaces too.
    pub notice: Option<EntryId>,
    /// The window that ran out, when the agent named it.
    pub window: Option<crate::usage::Window>,
}

/// A point in the agent's own record that a new session can start from: a Codex turn, or an ACP
/// agent's fork cursor, kept where the chat stood at that point.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Mark {
    /// The last top-level entry the point comes after; `None`: before the first.
    after: Option<EntryId>,
    /// The session (Codex's thread) the point is in.
    session: String,
    /// Codex: the last turn kept; an ACP agent: the cursor.
    at: String,
}

/// Whether an entry is part of the conversation the agent has: what the person said, and
/// what the agent said and did. Notes, notices and a turn's end are the chat's own.
fn is_said(entry: &Entry) -> bool {
    matches!(
        entry.kind,
        EntryKind::User { .. }
            | EntryKind::Text { .. }
            | EntryKind::Thinking { .. }
            | EntryKind::Tool(_)
    )
}

/// What a compaction's notice says: why it happened and how much the context held.
fn compaction_notice(compaction: &crate::protocol::Compaction) -> String {
    match (compaction.trigger.as_deref(), compaction.pre_tokens) {
        (Some("manual"), _) => "Compacted on request".into(),
        (Some("auto"), Some(tokens)) => {
            format!(
                "Context compacted ({} tokens → summary)",
                short_tokens(tokens)
            )
        }
        (Some("auto"), None) => "Context compacted".into(),
        _ => "Conversation compacted".into(),
    }
}

/// The CLI is too old for the model a turn asked for: the versions the
/// service named when it refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outdated {
    /// The installed version: `2.1.183`.
    pub have: String,
    /// The oldest version that takes the model: `2.1.280`.
    pub need: String,
}

/// Reads the service's refusal of an old CLI out of an error's text: "Claude
/// Code 2.1.183 does not support this model; version 2.1.280 or newer is
/// required."
pub fn outdated_cli(text: &str) -> Option<Outdated> {
    if !text.contains("does not support this model") || !text.contains("or newer is required") {
        return None;
    }
    // The version that follows `word` (digits and dots).
    let version_after = |word: &str| -> Option<String> {
        let rest = &text[text.find(word)? + word.len()..];
        let version: String = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let version = version.trim_end_matches('.').to_string();
        version
            .starts_with(|c: char| c.is_ascii_digit())
            .then_some(version)
    };
    Some(Outdated {
        have: version_after("Claude Code ")?,
        need: version_after("version ")?,
    })
}

/// What a turn that failed for want of a sign-in says.
fn auth_hint(agent: &str) -> String {
    format!(
        "{agent} is not signed in, or its session has expired. Sign in below and the message is sent again."
    )
}

impl Thread {
    /// A new conversation: nothing spent yet.
    pub fn new() -> Self {
        Self {
            session_cost: Some(0.),
            ..Self::default()
        }
    }

    /// A new conversation with `agent`.
    pub fn with_agent(agent: Agent) -> Self {
        Self {
            agent,
            ..Self::new()
        }
    }

    /// The conversation a chat's record has: `rest` is the thread but for its `entries`.
    pub(crate) fn kept(
        rest: Value,
        entries: Vec<Entry>,
        agent: Agent,
    ) -> Result<Self, serde_json::Error> {
        // Nothing was kept yet.
        let thread = match rest {
            Value::Null => Self::new(),
            rest => serde_json::from_value(rest)?,
        };
        Ok(Self {
            entries,
            agent,
            ..thread
        })
    }

    /// Whose conversation this is.
    pub fn agent(&self) -> Agent {
        self.agent
    }

    pub fn set_agent(&mut self, agent: Agent) {
        self.agent = agent;
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Bumped by every change (a cheap "did anything change" for caches).
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Where the thread's changes stand now: give it to [`Self::changed_since`] later to learn
    /// which entries changed meanwhile.
    pub fn change_mark(&self) -> ChangeMark {
        self.changes.mark()
    }

    /// Which top-level entries changed after `mark`: a view brings only those up to date, so a
    /// streamed word costs the same in a long chat as in a short one.
    pub fn changed_since(&self, mark: ChangeMark) -> Changed {
        self.changes.since(mark)
    }

    /// A turn is in progress.
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Whether the chat still works at `now`: a turn runs, a workflow of the chat does, or Claude
    /// Code is about to go on with what a workflow brought. Whatever waits for a chat to finish
    /// asks this; what only a turn can do asks [`is_running`](Self::is_running).
    pub fn is_working(&self, now: Instant) -> bool {
        self.running
            || !self.workflows.is_empty()
            || self.goes_on_until.is_some_and(|until| now < until)
    }

    /// The runs of the chat's workflows that still go, with their calls, oldest first.
    pub fn running_workflows(&self) -> impl Iterator<Item = (&ToolCall, &WorkflowRun)> {
        self.workflows.iter().filter_map(|id| {
            let tool = self.tool(id)?;
            Some((tool, tool.workflow.as_deref()?))
        })
    }

    /// Whether a workflow of the chat runs.
    pub fn has_running_workflow(&self) -> bool {
        !self.workflows.is_empty()
    }

    /// The person asked to stop the workflow the call `tool_use_id` started: returns the task
    /// to stop, `None` when it does not run (any more) or is being stopped already.
    pub(crate) fn stopping_workflow(&mut self, tool_use_id: &str) -> Option<String> {
        let run = self.tool_mut(tool_use_id)?.workflow.as_deref_mut()?;
        if !run.is_running() || run.stopping || run.task_id.is_empty() {
            return None;
        }
        run.stopping = true;
        let task = run.task_id.clone();
        self.touch();
        Some(task)
    }

    /// Claude Code refused to stop the workflow the call `tool_use_id` started: it runs on,
    /// and can be asked again.
    pub(crate) fn stop_refused(&mut self, tool_use_id: &str) {
        if let Some(run) = self.workflow_mut(tool_use_id) {
            run.stopping = false;
            self.touch();
        }
    }

    /// The Claude Code that ran the chat's workflows is gone, and they with it.
    pub(crate) fn workflows_ended(&mut self, now: Instant) {
        self.goes_on_until = None;
        self.ended_in_turn = false;
        for id in std::mem::take(&mut self.workflows) {
            if let Some(run) = self.tool_mut(&id).and_then(|tool| tool.workflow.as_mut()) {
                run.stop(Some(now));
            }
            self.touch();
        }
        self.drop_questions_of_ended_agents();
    }

    /// Once no turn and no workflow runs, nobody waits for an answer any more.
    fn drop_questions_of_ended_agents(&mut self) {
        if !self.running && self.workflows.is_empty() {
            self.permissions.clear();
            self.writing_questions.clear();
        }
    }

    /// Until when the chat still counts as working though nothing of it runs: Claude Code is
    /// about to go on by itself, or it does not (see [`is_working`](Self::is_working)).
    pub fn goes_on_until(&self) -> Option<Instant> {
        self.goes_on_until
            .filter(|_| !self.running && self.workflows.is_empty())
    }

    /// Whether the agent is about to start the next turn of its goal by itself.
    pub fn awaits_goal_turn(&self, now: Instant) -> bool {
        self.goal.as_ref().is_some_and(Goal::is_active)
            && self.goes_on_until().is_some_and(|until| now < until)
    }

    /// How long the current turn has run.
    pub fn elapsed(&self, now: Instant) -> Option<Duration> {
        self.running
            .then(|| {
                self.turn_started
                    .map(|start| now.saturating_duration_since(start))
            })
            .flatten()
    }

    /// A transient line under the thread: "Compacting…", "Retrying (2/10)…".
    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    /// Requests that still offer controls. A reserved answer must never
    /// leave a second way to answer the same question.
    pub fn pending_permissions(&self) -> &[PendingPermission] {
        &self.permissions
    }

    /// The agent waits until the writer confirms the decision, even
    /// while the controls for a reserved answer are hidden.
    pub fn awaits_decision(&self) -> bool {
        !self.permissions.is_empty() || !self.writing_questions.is_empty()
    }

    /// MCP servers' questions waiting for the person, oldest first: the question card.
    pub fn pending_mcp_questions(&self) -> &[McpQuestion] {
        &self.mcp_questions
    }

    /// An MCP server asks the person something (Codex's `mcpServer/elicitation/request`;
    /// Claude Code's come through [`Thread::apply`]).
    pub fn push_mcp_question(&mut self, question: McpQuestion) {
        self.mcp_questions.push(question);
        self.touch();
    }

    /// The person answered an MCP server's question (or the agent withdrew it).
    pub fn mcp_question_resolved(&mut self, request_id: &str) {
        let before = self.mcp_questions.len();
        self.mcp_questions.retain(|q| q.request_id != request_id);
        if self.mcp_questions.len() != before {
            self.touch();
        }
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    pub fn model(&self) -> Option<&str> {
        self.model.as_deref()
    }

    pub fn permission_mode(&self) -> Option<&str> {
        self.permission_mode.as_deref()
    }

    /// The last turn failed because the CLI is not signed in (or its session
    /// expired): signing in and sending again fixes it.
    pub fn needs_sign_in(&self) -> bool {
        self.needs_sign_in
    }

    /// The last turn failed because the CLI is too old for the model it was
    /// asked for: updating the CLI (or picking another model) and sending
    /// again fixes it.
    pub fn needs_update(&self) -> Option<&Outdated> {
        self.outdated.as_ref()
    }

    /// What the session has cost so far.
    /// Fast mode as the last turn left it: `"on"`, `"off"`, or `"cooldown"`
    /// (paused after a rate limit); none before the CLI said.
    pub fn fast_mode_state(&self) -> Option<&str> {
        self.fast_mode_state.as_deref()
    }

    /// What the conversation has cost so far, at API prices (as far as it is
    /// known).
    pub fn cost_usd(&self) -> f64 {
        self.session_cost.unwrap_or_default()
    }

    /// Sets the conversation's running cost before its next turn: what a
    /// recorded transcript last noted (`None`: it noted nothing, so the next
    /// turn's own cost cannot be told).
    pub fn set_session_cost(&mut self, total: Option<f64>) {
        self.session_cost = total;
    }

    /// The first thing the person asked, for the chat's title.
    pub fn title(&self) -> Option<&str> {
        self.entries.iter().find_map(|entry| match &entry.kind {
            EntryKind::User { text, .. } if !text.trim().is_empty() => {
                Some(text.trim().lines().next().unwrap_or_default())
            }
            _ => None,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn touch(&mut self) {
        self.revision += 1;
    }

    fn new_entry(&mut self, kind: EntryKind) -> Entry {
        self.next_id += 1;
        Entry {
            id: EntryId(self.next_id),
            kind,
        }
    }

    /// The top-level entry that is `id` or holds it among its steps, looked for from the end: what
    /// changes is nearly always the newest. A step takes its id after its call, so no entry with a
    /// greater id holds it.
    fn top_of(&self, id: EntryId) -> Option<usize> {
        let end = self.entries.partition_point(|entry| entry.id <= id);
        (0..end).rev().find(|&at| holds(&self.entries[at], id))
    }

    /// The top-level entry that is the tool call `tool_use_id` or holds it, looked for
    /// from the end.
    fn top_of_tool(&self, tool_use_id: &str) -> Option<usize> {
        (0..self.entries.len())
            .rev()
            .find(|&at| holds_tool(&self.entries[at], tool_use_id))
    }

    /// Puts a new entry at the end of the steps of `parent` (a subagent's `Task` call), or
    /// of the thread when there is no such call.
    fn push(&mut self, parent: Option<&str>, kind: EntryKind) -> EntryId {
        fn children<'a>(entry: &'a mut Entry, id: &str) -> Option<&'a mut Vec<Entry>> {
            let EntryKind::Tool(tool) = &mut entry.kind else {
                return None;
            };
            if tool.tool_use_id == id {
                return Some(&mut tool.children);
            }
            tool.children
                .iter_mut()
                .find_map(|child| children(child, id))
        }
        let entry = self.new_entry(kind);
        let id = entry.id;
        match parent.and_then(|parent| Some((parent, self.top_of_tool(parent)?))) {
            Some((parent, top)) => {
                self.changes.entry(top);
                if let Some(list) = children(&mut self.entries[top], parent) {
                    list.push(entry);
                }
            }
            None => {
                self.entries.push(entry);
                self.changes.entry(self.entries.len() - 1);
            }
        }
        id
    }

    /// The entry `id`, nested ones too.
    fn entry(&self, id: EntryId) -> Option<&Entry> {
        fn find(entry: &Entry, id: EntryId) -> Option<&Entry> {
            if entry.id == id {
                return Some(entry);
            }
            match &entry.kind {
                EntryKind::Tool(tool) => tool.children.iter().find_map(|child| find(child, id)),
                _ => None,
            }
        }
        find(&self.entries[self.top_of(id)?], id)
    }

    /// The entry `id`, nested ones too, to change: its top-level entry counts as changed.
    fn entry_mut(&mut self, id: EntryId) -> Option<&mut Entry> {
        fn find(entry: &mut Entry, id: EntryId) -> Option<&mut Entry> {
            if entry.id == id {
                return Some(entry);
            }
            match &mut entry.kind {
                EntryKind::Tool(tool) => tool.children.iter_mut().find_map(|child| find(child, id)),
                _ => None,
            }
        }
        let top = self.top_of(id)?;
        self.changes.entry(top);
        find(&mut self.entries[top], id)
    }

    /// The tool call `tool_use_id`, nested ones too, to change: its top-level entry counts
    /// as changed.
    fn tool_mut(&mut self, tool_use_id: &str) -> Option<&mut ToolCall> {
        fn find<'a>(entry: &'a mut Entry, id: &str) -> Option<&'a mut ToolCall> {
            let EntryKind::Tool(tool) = &mut entry.kind else {
                return None;
            };
            if tool.tool_use_id == id {
                return Some(tool);
            }
            tool.children.iter_mut().find_map(|child| find(child, id))
        }
        let top = self.top_of_tool(tool_use_id)?;
        self.changes.entry(top);
        find(&mut self.entries[top], tool_use_id)
    }

    /// The top-level entry `id`'s look depends on something kept beside it (a steered
    /// mark, a limit's card, a compaction's summary): it counts as changed.
    fn entry_changed(&mut self, id: EntryId) {
        if let Some(top) = self.top_of(id) {
            self.changes.entry(top);
        }
    }

    /// A tool call by its id (nested ones too).
    pub fn tool(&self, tool_use_id: &str) -> Option<&ToolCall> {
        fn find<'a>(entries: &'a [Entry], id: &str) -> Option<&'a ToolCall> {
            entries.iter().find_map(|entry| match &entry.kind {
                EntryKind::Tool(tool) if tool.tool_use_id == id => Some(tool),
                EntryKind::Tool(tool) => find(&tool.children, id),
                _ => None,
            })
        }
        find(&self.entries, tool_use_id)
    }

    // ----- what the person does -----

    /// The person sent a message: it shows at once and a turn starts.
    pub fn push_user(&mut self, text: &str, attachments: Vec<Attachment>, now: Instant) -> EntryId {
        let entries = self.entries.len();
        let id = self.push_message(text.to_string(), attachments);
        if !self.running {
            self.running = true;
            self.own_turn = false;
            self.woken_at = None;
            self.goes_on_until = None;
            self.turn_started = Some(now);
            self.interrupt_requested = false;
        } else {
            self.message_overtook_wake(id, entries);
        }
        self.needs_sign_in = false;
        self.outdated = None;
        self.touch();
        id
    }

    /// The message `entry` came when Claude Code had begun a turn by itself, with `entries` in the
    /// thread, and said nothing in it yet: the turn is the message's, which that turn's own end
    /// does not answer.
    fn message_overtook_wake(&mut self, entry: EntryId, entries: usize) {
        if self.woken_at == Some(entries) {
            self.own_turn = false;
            self.woken_at = None;
            self.sent_running.retain(|sent| *sent != entry);
        }
    }

    /// The turn of the message `entry`, which [`show_user`](Self::show_user) showed before
    /// it went: as [`push_user`](Self::push_user) starts one. Messages that waited together
    /// go one after another, so one that goes while a turn runs (the turn of the one before
    /// it) is marked as sent while the agent was working, as one typed then is.
    pub(crate) fn begin_shown_turn(&mut self, entry: EntryId, now: Instant) {
        if self.running && !self.sent_running.contains(&entry) {
            self.sent_running.push(entry);
        }
        // Claude Code may have begun its turn before the message was shown or after.
        let after = self.index_of(entry).map_or(0, |at| at + 1);
        if after == self.entries.len() {
            self.message_overtook_wake(entry, after - 1);
            self.message_overtook_wake(entry, after);
        }
        self.begin_turn(now);
        self.needs_sign_in = false;
        self.outdated = None;
        self.touch();
    }

    /// A message sent while the last turn ran starts a turn of its own.
    pub(crate) fn begin_turn(&mut self, now: Instant) {
        if !self.running {
            self.running = true;
            self.own_turn = false;
            self.woken_at = None;
            self.goes_on_until = None;
            self.turn_started = Some(now);
            self.interrupt_requested = false;
            self.turn_limited = None;
            self.limit_notice = None;
            self.touch();
        }
    }

    /// The uuid the message `entry` went with, when it went with one.
    pub fn message_uuid(&self, entry: EntryId) -> Option<&str> {
        self.message_ids
            .iter()
            .find(|(id, _)| *id == entry)
            .map(|(_, uuid)| uuid.as_str())
    }

    /// Names the message `entry` by the uuid it goes to the CLI with (a message sent
    /// again goes with a new one).
    pub(crate) fn name_message(&mut self, entry: EntryId, uuid: String) {
        match self.message_ids.iter_mut().find(|(id, _)| *id == entry) {
            Some((_, old)) => *old = uuid,
            None => self.message_ids.push((entry, uuid)),
        }
        self.entry_changed(entry);
    }

    /// Takes the last message back for another try (after signing in): what
    /// followed it — the failure — goes away and a turn starts. Returns the
    /// message to send again.
    pub fn retry_last_user(&mut self, now: Instant) -> Option<(String, Vec<Attachment>)> {
        if self.running {
            return None;
        }
        // It goes to a new process: what the old one had queued never runs.
        self.cli_queue.clear();
        let index = self
            .entries
            .iter()
            .rposition(|entry| matches!(entry.kind, EntryKind::User { .. }))?;
        let EntryKind::User { text, attachments } = &self.entries[index].kind else {
            return None;
        };
        let message = (text.clone(), attachments.clone());
        self.entries.truncate(index + 1);
        self.changes.all();
        // The old process, and its workflows, end with the new one's start.
        self.workflows_ended(now);
        self.running = true;
        self.own_turn = false;
        self.woken_at = None;
        self.turn_started = Some(now);
        self.interrupt_requested = false;
        self.needs_sign_in = false;
        self.outdated = None;
        self.touch();
        Some(message)
    }

    /// Forgets the CLI session (the next process starts a new one).
    pub fn clear_session(&mut self) {
        self.session_id = None;
    }

    // ----- going back -----

    /// Where the top-level entry `entry` is. Top-level entries are in the order of their
    /// ids (each new one takes the next id and goes at the end; going back only cuts the
    /// end), so it is a binary search: a chat asks this for each message it draws.
    fn index_of(&self, entry: EntryId) -> Option<usize> {
        self.entries.binary_search_by_key(&entry, |e| e.id).ok()
    }

    /// Whether `entry` is a top-level message of the person's.
    pub(crate) fn is_message(&self, entry: EntryId) -> bool {
        self.index_of(entry)
            .is_some_and(|at| matches!(self.entries[at].kind, EntryKind::User { .. }))
    }

    /// The last top-level entry.
    pub(crate) fn last_entry(&self) -> Option<EntryId> {
        self.entries.last().map(|entry| entry.id)
    }

    /// The top-level entry just before `entry` (`None`: it is the first, or not here).
    pub(crate) fn entry_before(&self, entry: EntryId) -> Option<EntryId> {
        let index = self.index_of(entry)?;
        index.checked_sub(1).map(|at| self.entries[at].id)
    }

    /// Whether `entry` is a message of the person's that began a turn of its own: not one
    /// sent while a turn ran, which joined that turn or waited for it.
    pub fn starts_turn(&self, entry: EntryId) -> bool {
        self.is_message(entry) && !self.sent_running.contains(&entry)
    }

    /// Whether `entry` is a message of the person's steered into a running turn.
    pub fn is_steered(&self, entry: EntryId) -> bool {
        self.steered.contains(&entry)
    }

    /// Marks the message `entry` as steered into the running turn.
    pub(crate) fn mark_steered(&mut self, entry: EntryId) {
        if !self.steered.contains(&entry) {
            self.steered.push(entry);
            self.entry_changed(entry);
            self.touch();
        }
    }

    /// Whether the last turn ended as it should: not stopped by the person, not failed, and the
    /// agent's process did not end under it (only then do queued messages go on by themselves). A
    /// chat with no turn ended yet counts as one that went well.
    pub fn last_turn_went_well(&self) -> bool {
        for entry in self.entries.iter().rev() {
            match &entry.kind {
                EntryKind::TurnEnd(summary) => {
                    return !summary.stopped && summary.error.is_none();
                }
                EntryKind::Notice {
                    level: Level::Error,
                    ..
                } => return false,
                _ => {}
            }
        }
        true
    }

    /// The message that began the turn `entry` (a message, a reply or a step) belongs
    /// to: the last turn-starting message at or before it.
    pub fn turn_start(&self, entry: EntryId) -> Option<EntryId> {
        let index = self.index_of(entry)?;
        self.entries[..=index]
            .iter()
            .rev()
            .map(|entry| entry.id)
            .find(|id| self.starts_turn(*id))
    }

    /// The first turn-starting message after the turn of `entry`: `None` when that turn
    /// is the last.
    pub fn next_turn_start(&self, entry: EntryId) -> Option<EntryId> {
        let index = self.index_of(entry)?;
        self.entries[index + 1..]
            .iter()
            .map(|entry| entry.id)
            .find(|id| self.starts_turn(*id))
    }

    /// Whether the conversation was compacted at or after `keep_before` (never, for all of
    /// it: `None`): the agent no longer has what a session that keeps only the
    /// conversation before it would start from.
    pub fn compacted_since(&self, keep_before: Option<EntryId>) -> bool {
        let Some(end) = keep_before.and_then(|entry| self.index_of(entry)) else {
            return false;
        };
        self.compactions
            .iter()
            .any(|notice| self.index_of(*notice).is_some_and(|at| at >= end))
    }

    /// What the agent said of the compaction at `notice` (why, and how much the context
    /// held); `None` for a notice that is no compaction.
    pub fn compaction(&self, notice: EntryId) -> Option<&crate::protocol::Compaction> {
        self.compaction_details
            .iter()
            .find(|(id, _)| *id == notice)
            .map(|(_, compaction)| compaction)
    }

    /// The chat's goal, as the agent last said it stands.
    pub fn goal(&self) -> Option<&Goal> {
        self.goal.as_ref()
    }

    /// The goal changed. One that no longer goes on by itself has no turn to wait for.
    pub(crate) fn set_goal(&mut self, goal: Option<Goal>) {
        if self.goal == goal {
            return;
        }
        let was_active = self.goal.as_ref().is_some_and(Goal::is_active);
        if was_active && !goal.as_ref().is_some_and(Goal::is_active) {
            self.goes_on_until = None;
        }
        self.goal = goal;
        self.touch();
    }

    /// A turn ended with the goal still active: the agent starts the next one by itself, and the
    /// chat works on meanwhile.
    pub(crate) fn goal_goes_on(&mut self, now: Instant) {
        if !self.running {
            self.goes_on_until = Some(now + GOAL_GOES_ON_WITHIN);
            self.touch();
        }
    }

    /// The person stopped the chat between two turns of its goal: it waits for no next one.
    pub(crate) fn goal_waits(&mut self) {
        if self.goes_on_until.take().is_some() {
            self.touch();
        }
    }

    /// Says what came of a command, or of the goal.
    pub(crate) fn push_command_note(&mut self, note: CommandNote) -> EntryId {
        let id = self.push_note(Level::Info, note.text());
        self.command_notes.push((id, note));
        id
    }

    /// What the notice `entry` says of a command or a goal; `None` for another entry.
    pub fn command_note(&self, entry: EntryId) -> Option<&CommandNote> {
        self.command_notes
            .iter()
            .find(|(id, _)| *id == entry)
            .map(|(_, note)| note)
    }

    /// The turn a command began does not run after all: nothing of it shows.
    pub(crate) fn abandon_turn(&mut self, now: Instant) {
        if self.running {
            self.finish_turn(now);
            self.touch();
        }
    }

    /// The summary the compaction `notice` left, when the agent sent one.
    pub fn compaction_summary(&self, notice: EntryId) -> Option<&str> {
        self.compaction_summaries
            .iter()
            .find(|(id, _)| *id == notice)
            .map(|(_, text)| text.as_str())
    }

    /// The plan's windows as this chat's agent reported them.
    pub fn limits(&self) -> &crate::usage::Limits {
        &self.limits
    }

    /// Another account answers from here on: the windows known were the other one's.
    pub(crate) fn forget_limits(&mut self) {
        self.limits = crate::usage::Limits::default();
    }

    /// How full the chat's context is, when the agent said.
    pub fn context(&self) -> Option<crate::usage::ContextFill> {
        self.context
    }

    /// The turns the plan's limit stopped.
    pub fn limit_stops(&self) -> &[LimitStop] {
        &self.limit_stops
    }

    /// The limit stop whose turn end or notice is `entry`.
    pub fn limit_stop_at(&self, entry: EntryId) -> Option<&LimitStop> {
        self.limit_stops
            .iter()
            .find(|stop| stop.turn_end == entry || stop.notice == Some(entry))
    }

    /// The running turn failed on the plan's limit (Codex says so in its error): its end shows the
    /// limit's card.
    pub(crate) fn limit_reached(&mut self, _now: Instant) {
        if self.turn_limited.is_none() {
            let now = std::time::SystemTime::now();
            let window = self
                .limits
                .windows(now)
                .into_iter()
                .find(|window| window.over())
                .cloned();
            self.turn_limited = Some(window);
        }
    }

    /// The person's last message.
    pub fn last_message(&self) -> Option<EntryId> {
        self.entries
            .iter()
            .rev()
            .find(|entry| matches!(entry.kind, EntryKind::User { .. }))
            .map(|entry| entry.id)
    }

    /// Whether anything was said before `keep_before` (all the conversation: `None`): a
    /// session that keeps nothing starts empty.
    pub fn said_before(&self, keep_before: Option<EntryId>) -> bool {
        let end = match keep_before {
            Some(entry) => self.index_of(entry).unwrap_or(self.entries.len()),
            None => self.entries.len(),
        };
        self.entries[..end].iter().any(is_said)
    }

    /// Records a point the agent named in its record, coming after `after` (`None`: before
    /// everything): Codex's turn `at`, or an ACP agent's cursor `at`, in `session`.
    pub(crate) fn add_mark(&mut self, after: Option<EntryId>, session: &str, at: &str) {
        let mark = Mark {
            after,
            session: session.to_string(),
            at: at.to_string(),
        };
        if !session.is_empty() && !at.is_empty() && !self.marks.contains(&mark) {
            self.marks.push(mark);
        }
    }

    /// Records a point that comes just before the person's next message (an ACP agent's
    /// replay names it ahead of the message).
    pub(crate) fn add_mark_before_next(&mut self, session: &str, at: &str) {
        if !session.is_empty() && !at.is_empty() {
            self.marks_before_next
                .push((session.to_string(), at.to_string()));
        }
    }

    /// Marks the person's last message as sent into a running turn: a recorded turn that
    /// took more than one message (Codex's, read back).
    pub(crate) fn last_message_joined(&mut self) {
        if let Some(entry) = self.last_message()
            && !self.sent_running.contains(&entry)
        {
            self.sent_running.push(entry);
        }
    }

    /// The point the agent named (its session, and the turn or cursor in it) for a new
    /// session that keeps the conversation before `keep_before` (all of it: `None`): the
    /// latest point with nothing said between it and there.
    pub fn mark_for(&self, keep_before: Option<EntryId>) -> Option<(&str, &str)> {
        let end = match keep_before {
            Some(entry) => self.index_of(entry)?,
            None => self.entries.len(),
        };
        // The last thing said before there: a point after it has nothing said between.
        let said = self.entries[..end]
            .iter()
            .rev()
            .find(|entry| is_said(entry))
            .map(|entry| entry.id);
        // Top-level entries are in the order of their ids, so where a point is compares by
        // id; a chat asks this for each message it draws.
        self.marks.iter().rev().find_map(|mark| {
            let fits = match mark.after {
                Some(after) => {
                    keep_before.is_none_or(|end| after < end)
                        && said.is_none_or(|said| said <= after)
                        && self.index_of(after).is_some()
                }
                None => said.is_none(),
            };
            fits.then_some((mark.session.as_str(), mark.at.as_str()))
        })
    }

    /// The sessions this chat went back or was forked from, oldest first: the messages it
    /// kept from one are in that session's record.
    pub fn origins(&self) -> &[String] {
        &self.origins
    }

    /// Notes that the chat goes on from `session`'s record, in a session of its own.
    pub(crate) fn add_origin(&mut self, session: &str) {
        if !session.is_empty() && !self.origins.iter().any(|origin| origin == session) {
            self.origins.push(session.to_string());
        }
    }

    /// Goes back to just before the message `entry`: it and everything after it leave the chat,
    /// nothing runs, and the chat waits for a session of its own. Returns what the message said and
    /// carried; `None` when `entry` is not a message here.
    pub(crate) fn go_back_to(&mut self, entry: EntryId) -> Option<(String, Vec<Attachment>)> {
        let index = self.index_of(entry)?;
        let EntryKind::User { text, attachments } = &self.entries[index].kind else {
            return None;
        };
        let message = (text.clone(), attachments.clone());
        self.cut(index);
        Some(message)
    }

    /// A copy of the conversation before `keep_before` (all of it: `None`) for a fork: idle,
    /// without a session of its own yet, and with the points named in it.
    pub(crate) fn copy_before(&self, keep_before: Option<EntryId>) -> Thread {
        let mut copy = Thread {
            entries: self.entries.clone(),
            next_id: self.next_id,
            model: self.model.clone(),
            permission_mode: self.permission_mode.clone(),
            fast_mode_state: self.fast_mode_state.clone(),
            agent: self.agent,
            message_ids: self.message_ids.clone(),
            sent_running: self.sent_running.clone(),
            steered: self.steered.clone(),
            marks: self.marks.clone(),
            compactions: self.compactions.clone(),
            command_notes: self.command_notes.clone(),
            origins: self.origins.clone(),
            goal: self.goal.clone(),
            ..Thread::default()
        };
        let end = keep_before
            .and_then(|entry| copy.index_of(entry))
            .unwrap_or(copy.entries.len());
        copy.cut(end);
        copy
    }

    /// Keeps the entries before `index` and lets go of what ran or waited: the chat goes on
    /// in a new session, which starts with the next message.
    fn cut(&mut self, index: usize) {
        self.entries.truncate(index);
        self.changes.all();
        let kept: std::collections::HashSet<EntryId> =
            self.entries.iter().map(|entry| entry.id).collect();
        self.message_ids.retain(|(entry, _)| kept.contains(entry));
        self.sent_running.retain(|entry| kept.contains(entry));
        self.steered.retain(|entry| kept.contains(entry));
        self.compactions.retain(|entry| kept.contains(entry));
        self.goal = self.goal_at(|entry| kept.contains(&entry));
        self.command_notes.retain(|(entry, _)| kept.contains(entry));
        self.marks
            .retain(|mark| mark.after.is_none_or(|after| kept.contains(&after)));
        self.marks_before_next.clear();
        self.cli_queue.clear();
        self.permissions.clear();
        self.writing_questions.clear();
        self.mcp_questions.clear();
        self.denied.clear();
        self.streaming = Streaming::default();
        self.running = false;
        self.own_turn = false;
        self.woken_at = None;
        self.workflows.clear();
        self.goes_on_until = None;
        self.ended_in_turn = false;
        self.turn_started = None;
        self.interrupt_requested = false;
        self.status = None;
        self.needs_sign_in = false;
        self.outdated = None;
        self.session_id = None;
        // What the new session reports as its running total may count what was cut: the
        // next turn's own share is not known.
        self.session_cost = None;
        // What streamed is whole: a reply cut off mid-way is shown as it stands.
        fn settle(entries: &mut [Entry]) {
            for entry in entries {
                match &mut entry.kind {
                    EntryKind::Text { streaming, .. } | EntryKind::Thinking { streaming, .. } => {
                        *streaming = false
                    }
                    EntryKind::Tool(tool) => {
                        if matches!(tool.status, ToolStatus::Preparing | ToolStatus::Running) {
                            tool.status = ToolStatus::Stopped;
                        }
                        tool.started = None;
                        if let Some(run) = &mut tool.workflow
                            && run.is_running()
                        {
                            // It belongs to the session left behind.
                            run.stop(None);
                        }
                        settle(&mut tool.children);
                    }
                    _ => {}
                }
            }
        }
        settle(&mut self.entries);
        self.touch();
    }

    /// Starts the count of what the conversation cost from nothing: a new session that
    /// keeps none of it.
    pub(crate) fn costs_from_nothing(&mut self) {
        self.session_cost = Some(0.);
    }

    /// The person asked to stop the turn (the CLI confirms with a result).
    pub fn interrupt_requested(&mut self) {
        self.interrupt_requested = true;
        self.writing_questions.clear();
        self.round_over = false;
        self.touch();
    }

    /// The turn's round towards the goal is over and Glint ends the turn with it.
    pub(crate) fn end_with_round(&mut self) {
        self.interrupt_requested = true;
        self.round_over = true;
        self.touch();
    }

    /// Whether the turn ends with its round ([`end_with_round`](Self::end_with_round)).
    pub(crate) fn ends_with_round(&self) -> bool {
        self.running && self.round_over
    }

    /// Whether the person stopped the running turn, which has yet to end.
    pub(crate) fn is_stopping(&self) -> bool {
        self.running && self.interrupt_requested
    }

    pub(crate) fn reserve_question(&mut self, ticket: u64) {
        if let Some(index) = self.permissions.iter().position(|p| p.ticket == ticket) {
            self.writing_questions.push(self.permissions.remove(index));
            self.touch();
        }
    }

    pub(crate) fn writing_question(&self, id: &str) -> bool {
        self.writing_questions.iter().any(|p| p.request_id == id)
    }

    /// An old receipt cannot restore a cancelled request, or resolve a
    /// replacement that has taken over the same protocol id.
    pub(crate) fn finish_question_write(
        &mut self,
        ticket: u64,
        allowed: bool,
        written: bool,
    ) -> Option<String> {
        let index = self
            .writing_questions
            .iter()
            .position(|p| p.ticket == ticket)?;
        let pending = self.writing_questions.remove(index);
        if self
            .permissions
            .iter()
            .any(|p| p.request_id == pending.request_id)
        {
            return None;
        }
        self.touch();
        if !written {
            self.permissions.push(pending);
            return None;
        }
        if !allowed && let Some(id) = pending.request.tool_use_id {
            self.denied.push(id);
        }
        Some(pending.request_id)
    }

    /// The person answered a permission request.
    pub fn permission_resolved(&mut self, request_id: &str, allowed: bool) {
        if let Some(index) = self
            .permissions
            .iter()
            .position(|p| p.request_id == request_id)
        {
            let pending = self.permissions.remove(index);
            if !allowed && let Some(id) = pending.request.tool_use_id {
                self.denied.push(id);
            }
            self.touch();
        }
    }

    /// The process ended. `error` describes an unexpected end.
    pub fn process_exited(&mut self, error: Option<String>, now: Instant) {
        let was_running = self.running;
        self.finish_turn(now);
        self.workflows_ended(now);
        // What it had queued died with it.
        self.cli_queue.clear();
        if let Some(text) = error {
            // A failed turn already explained itself in its own result.
            let explained = matches!(
                self.entries.last().map(|e| &e.kind),
                Some(EntryKind::TurnEnd(TurnSummary { error: Some(_), .. }))
                    | Some(EntryKind::Notice {
                        level: Level::Error,
                        ..
                    })
            );
            if was_running || !explained {
                self.push(
                    None,
                    EntryKind::Notice {
                        level: Level::Error,
                        text,
                    },
                );
            }
        }
        self.touch();
    }

    /// A recorded session finished loading: nothing in it is still running,
    /// and its steps have no timing.
    pub fn loaded(&mut self, now: Instant) {
        fn settle(entries: &mut [Entry]) {
            for entry in entries {
                if let EntryKind::Tool(tool) = &mut entry.kind {
                    tool.duration = None;
                    tool.started = None;
                    settle(&mut tool.children);
                }
            }
        }
        self.finish_turn(now);
        // A workflow with no end in the record went with the process that ran it.
        self.workflows_ended(now);
        settle(&mut self.entries);
        self.changes.all();
        self.touch();
    }

    /// The person said no to a tool call: its result will read "Declined"
    /// (for an agent that reports the refusal with the call, not by a
    /// permission request the thread has seen answered).
    pub(crate) fn deny_tool(&mut self, tool_use_id: &str) {
        if !self.denied.iter().any(|id| id == tool_use_id) {
            self.denied.push(tool_use_id.to_string());
        }
    }

    /// A tool call's input, known in full only after the call began.
    pub(crate) fn revise_tool(&mut self, tool_use_id: &str, input: Value) {
        if let Some(tool) = self.tool_mut(tool_use_id)
            && tool.input != input
        {
            tool.input = input;
            self.touch();
        }
    }

    /// A tool call that turned out to be another tool: an ACP agent names a
    /// call ("Read File") before it says what it reads.
    pub(crate) fn retool_tool(&mut self, tool_use_id: &str, name: String, input: Value) {
        if let Some(tool) = self.tool_mut(tool_use_id)
            && (tool.name != name || tool.input != input)
        {
            tool.name = name;
            tool.input = input;
            self.touch();
        }
    }

    /// Sets the transient line under the thread ("Retrying…"); the next
    /// message of the turn clears it.
    pub(crate) fn set_status(&mut self, status: Option<String>) {
        if self.status != status {
            self.status = status;
            self.touch();
        }
    }

    /// A permission request arrived from an agent that asks in its own words.
    pub(crate) fn ask(&mut self, request_id: String, request: PermissionRequest, question: bool) {
        self.writing_questions
            .retain(|p| p.request_id != request_id);
        self.permissions
            .push(PendingPermission::new(request_id, request, question));
        self.touch();
    }

    /// A note from the host itself ("Model set to …").
    pub fn push_notice(&mut self, level: Level, text: impl Into<String>) {
        self.push_note(level, text);
    }

    /// [`push_notice`](Self::push_notice), returning the note's id so the host can
    /// change it later ("Creating the worktree…" becomes "Created …").
    pub fn push_note(&mut self, level: Level, text: impl Into<String>) -> EntryId {
        let id = self.push(
            None,
            EntryKind::Notice {
                level,
                text: text.into(),
            },
        );
        self.touch();
        id
    }

    /// Changes the host's note `id`. Nothing happens for an id that is not a note.
    pub fn set_note(&mut self, id: EntryId, level: Level, text: impl Into<String>) {
        if let Some(entry) = self.entry_mut(id)
            && let EntryKind::Notice {
                level: old_level,
                text: old_text,
            } = &mut entry.kind
        {
            *old_level = level;
            *old_text = text.into();
            self.touch();
        }
    }

    /// Shows the person's message before it goes: it waits for something the host
    /// does first (a chat's worktree is made before its agent starts in it). No turn
    /// starts; [`begin_turn`](Self::begin_turn) starts it once the message goes.
    pub fn show_user(&mut self, text: &str, attachments: Vec<Attachment>) -> EntryId {
        let id = self.push_message(text.to_string(), attachments);
        self.touch();
        id
    }

    /// Puts a message of the person's at the end: one sent while a turn runs is marked
    /// so, and the points named as coming just before the next message are placed.
    fn push_message(&mut self, text: String, attachments: Vec<Attachment>) -> EntryId {
        let before = self.last_entry();
        let id = self.push(None, EntryKind::User { text, attachments });
        if self.running {
            self.sent_running.push(id);
        }
        self.place_marks_before(before);
        id
    }

    /// Places the points waiting for the person's next message: after `before`, the
    /// entry that came last before it.
    fn place_marks_before(&mut self, before: Option<EntryId>) {
        for (session, at) in std::mem::take(&mut self.marks_before_next) {
            self.marks.push(Mark {
                after: before,
                session,
                at,
            });
        }
    }

    /// Takes back a top-level entry the host added ([`show_user`](Self::show_user)'s
    /// message, when it could not go after all).
    pub fn remove_entry(&mut self, id: EntryId) {
        let Some(index) = self.index_of(id) else {
            return;
        };
        // A point after it comes after the entry before it now.
        let before = index.checked_sub(1).map(|at| self.entries[at].id);
        for mark in &mut self.marks {
            if mark.after == Some(id) {
                mark.after = before;
            }
        }
        self.entries.remove(index);
        self.changes.all();
        self.sent_running.retain(|sent| *sent != id);
        self.steered.retain(|steered| *steered != id);
        self.compactions.retain(|notice| *notice != id);
        self.message_ids.retain(|(entry, _)| *entry != id);
        self.touch();
    }

    /// Takes back the message `entry`, which never went: it leaves the chat with the turn it began,
    /// and nothing says that one ran. Returns what it said and carried.
    pub(crate) fn take_back(
        &mut self,
        entry: EntryId,
        now: Instant,
    ) -> Option<(String, Vec<Attachment>)> {
        let EntryKind::User { text, attachments } = &self.entries[self.index_of(entry)?].kind
        else {
            return None;
        };
        let message = (text.clone(), attachments.clone());
        self.remove_entry(entry);
        self.abandon_turn(now);
        Some(message)
    }

    // ----- what the CLI says -----

    /// Applies one message from the CLI.
    pub fn apply(&mut self, message: Incoming, now: Instant) {
        match message {
            Incoming::Init(init) => {
                self.session_id = Some(init.session_id).filter(|id| !id.is_empty());
                self.model = Some(init.model).filter(|model| !model.is_empty());
                self.permission_mode = Some(init.permission_mode).filter(|mode| !mode.is_empty());
            }
            Incoming::Status {
                status,
                permission_mode,
            } => {
                if let Some(mode) = permission_mode {
                    self.permission_mode = Some(mode);
                }
                self.status = match status.as_deref() {
                    Some("compacting") => Some("Compacting the conversation…".into()),
                    _ => None,
                };
            }
            Incoming::ApiRetry {
                attempt,
                max_retries,
                error,
                ..
            } => {
                let reason = error.replace('_', " ");
                self.status = Some(format!("Retrying ({attempt}/{max_retries}): {reason}…"));
            }
            Incoming::Compacted(compaction) => {
                let text = compaction_notice(&compaction);
                let id = self.push(
                    None,
                    EntryKind::Notice {
                        level: Level::Info,
                        text,
                    },
                );
                self.compactions.push(id);
                self.compaction_details.push((id, compaction));
            }
            Incoming::RateLimit(window) => {
                if window.over() && self.running {
                    self.turn_limited = Some(Some(window.clone()));
                }
                self.limits.record(window);
            }
            Incoming::ContextUsed(fill) => self.context = Some(fill),
            Incoming::Stream {
                event,
                parent_tool_use_id,
            } => self.stream(event, parent_tool_use_id.as_deref(), now),
            Incoming::Assistant(message) => self.assistant(message, now),
            Incoming::User(message) => self.user(message, now),
            Incoming::Goal(line) => self.goal_told(line),
            Incoming::Result(result) => self.result(result, now),
            Incoming::ControlRequest {
                request_id,
                request: ControlRequest::CanUseTool(request),
            } => {
                // In Claude's protocol this built-in tool is the question request.
                let question = request.tool_name == "AskUserQuestion";
                self.writing_questions
                    .retain(|p| p.request_id != request_id);
                self.permissions
                    .push(PendingPermission::new(request_id, request, question));
            }
            Incoming::ControlRequest {
                request: ControlRequest::Elicitation(question),
                ..
            } => self.mcp_questions.push(question),
            Incoming::ControlCancel { request_id } => {
                self.writing_questions
                    .retain(|p| p.request_id != request_id);
                self.permissions.retain(|p| p.request_id != request_id);
                self.mcp_questions.retain(|q| q.request_id != request_id);
            }
            Incoming::Lifecycle { message, state } => {
                self.cli_queue.retain(|queued| *queued != message);
                match state.as_str() {
                    "queued" => self.cli_queue.push(message),
                    // Its turn begins (or it joined the running one): a message the
                    // chat stopped waiting for runs all the same, and shows it.
                    "started" => self.begin_turn(now),
                    _ => return,
                }
            }
            Incoming::WorkflowStarted(started) => self.workflow_started(started, now),
            Incoming::WorkflowProgress {
                tool_use_id,
                progress,
            } => match self.workflow_mut(&tool_use_id) {
                Some(run) => run.progress = progress,
                None => return,
            },
            Incoming::TaskEnded(ended) => {
                if !self.task_ended(ended, now) {
                    return;
                }
            }
            Incoming::ControlRequest { .. }
            | Incoming::ControlResponse { .. }
            | Incoming::CommandsChanged
            | Incoming::AgentStarted { .. }
            | Incoming::ControlProgress { .. }
            | Incoming::BackgroundAgents(_)
            | Incoming::Other(_) => return,
        }
        self.touch();
    }

    /// Claude Code speaks while no turn of the chat runs: it began one by itself, after a
    /// background workflow or agent ended. Called with each message of a running Claude Code before
    /// [`apply`](Self::apply); other agents, and a transcript, say such things outside a turn
    /// without one.
    pub(crate) fn wake(&mut self, message: &Incoming, now: Instant) {
        let speaks = match message {
            Incoming::Init(_) => true,
            // A background agent's own words are not the chat's turn.
            Incoming::Stream {
                parent_tool_use_id, ..
            } => parent_tool_use_id.is_none(),
            Incoming::Assistant(message) => message.parent_tool_use_id.is_none(),
            Incoming::Goal(_) => true,
            _ => false,
        };
        if speaks && !self.running {
            self.begin_turn(now);
            self.own_turn = true;
            self.woken_at = Some(self.entries.len());
        }
    }

    /// Counts what an agent taken up on another machine does as the turn in flight. Nobody here
    /// knows whose turn it is: any result ends it, that of a turn Claude Code began by itself too.
    pub(crate) fn take_up_turn(&mut self, now: Instant) {
        self.begin_turn(now);
        self.own_turn = true;
    }

    /// The run of the `Workflow` call `tool_use_id`, while it goes.
    fn workflow_mut(&mut self, tool_use_id: &str) -> Option<&mut WorkflowRun> {
        if !self.workflows.iter().any(|id| id == tool_use_id) {
            return None;
        }
        self.tool_mut(tool_use_id)?.workflow.as_deref_mut()
    }

    /// A workflow began: from its `task_started`, or from the call's "launched" result (all a
    /// transcript has), whichever comes first.
    fn workflow_started(&mut self, started: WorkflowStarted, now: Instant) {
        let Some(tool) = self.tool_mut(&started.tool_use_id) else {
            return;
        };
        if let Some(run) = &mut tool.workflow {
            // Told twice: only what was not known yet is taken.
            run.name = run.name.take().or(started.name);
            run.description = run.description.take().or(started.description);
            return;
        }
        tool.workflow = Some(Box::new(WorkflowRun {
            task_id: started.task_id,
            name: started.name,
            description: started.description,
            started: Some(now),
            ..WorkflowRun::default()
        }));
        self.workflows.push(started.tool_use_id);
    }

    /// A background task ended. Returns whether it was a workflow of this chat that ran.
    pub(crate) fn task_ended(&mut self, ended: TaskEnded, now: Instant) -> bool {
        let id = ended.tool_use_id.clone();
        let goes_on = ended.goes_on;
        let Some(run) = self.workflow_mut(&id) else {
            return false;
        };
        run.end(ended, now);
        self.workflows.retain(|running| *running != id);
        self.drop_questions_of_ended_agents();
        if goes_on {
            self.told_of_an_end(now);
        }
        true
    }

    /// Claude Code is told that something it had in the background ended: it goes on by itself.
    fn told_of_an_end(&mut self, now: Instant) {
        if self.running {
            self.ended_in_turn = true;
        } else {
            self.goes_on_until = Some(now + GOES_ON_WITHIN);
        }
    }

    /// The subagents in the background changed; `told` when one ended and Claude Code hears
    /// of it.
    pub(crate) fn background_agents_changed(&mut self, told: bool, now: Instant) {
        if told {
            self.told_of_an_end(now);
        }
        self.touch();
    }

    fn stream(&mut self, event: StreamEvent, parent: Option<&str>, now: Instant) {
        match event {
            StreamEvent::MessageStart { id } => {
                self.streaming = Streaming {
                    message_id: id,
                    ..Streaming::default()
                };
                self.status = None;
            }
            StreamEvent::BlockStart { index, block } => {
                let kind = match block {
                    Block::Text(text) => EntryKind::Text {
                        text,
                        streaming: true,
                    },
                    Block::Thinking(text) => EntryKind::Thinking {
                        text,
                        streaming: true,
                        duration: None,
                    },
                    Block::ToolUse { id, name, input } => EntryKind::Tool(ToolCall {
                        tool_use_id: id,
                        name,
                        // A streamed call starts with an empty object.
                        input: if input.as_object().is_some_and(|o| o.is_empty()) {
                            Value::Null
                        } else {
                            input
                        },
                        partial_input: String::new(),
                        status: ToolStatus::Preparing,
                        result: None,
                        duration: None,
                        children: Vec::new(),
                        workflow: None,
                        started: None,
                    }),
                    Block::Other => return,
                };
                let thinking = matches!(kind, EntryKind::Thinking { .. });
                let id = self.push(parent, kind);
                self.streaming.blocks.push((index, id, false));
                if thinking {
                    self.streaming.thinking.push((id, now));
                }
            }
            StreamEvent::TextDelta { index, text } | StreamEvent::ThinkingDelta { index, text } => {
                if let Some(entry) = self.streamed(index) {
                    match &mut entry.kind {
                        EntryKind::Text { text: all, .. }
                        | EntryKind::Thinking { text: all, .. } => all.push_str(&text),
                        _ => {}
                    }
                }
            }
            StreamEvent::InputDelta { index, json } => {
                if let Some(Entry {
                    kind: EntryKind::Tool(tool),
                    ..
                }) = self.streamed(index)
                {
                    tool.partial_input.push_str(&json);
                    // Complete fields show as soon as the JSON closes.
                    if let Ok(value) = serde_json::from_str::<Value>(&tool.partial_input) {
                        tool.input = value;
                    }
                }
            }
            StreamEvent::BlockStop { index } => {
                let started = self
                    .streaming
                    .blocks
                    .iter()
                    .find(|(i, ..)| *i == index)
                    .and_then(|(_, id, _)| {
                        self.streaming
                            .thinking
                            .iter()
                            .find(|(thinking, _)| thinking == id)
                            .map(|(_, at)| *at)
                    });
                if let Some(entry) = self.streamed(index) {
                    match &mut entry.kind {
                        EntryKind::Text { streaming, .. } => *streaming = false,
                        EntryKind::Thinking {
                            streaming,
                            duration,
                            ..
                        } => {
                            *streaming = false;
                            *duration = started.map(|at| now.saturating_duration_since(at));
                        }
                        EntryKind::Tool(tool) => {
                            if let Ok(value) = serde_json::from_str::<Value>(&tool.partial_input) {
                                tool.input = value;
                            }
                        }
                        _ => {}
                    }
                }
            }
            StreamEvent::MessageStop | StreamEvent::Other => {}
        }
    }

    fn streamed(&mut self, index: usize) -> Option<&mut Entry> {
        let id = self
            .streaming
            .blocks
            .iter()
            .find(|(i, ..)| *i == index)
            .map(|(_, id, _)| *id)?;
        self.entry_mut(id)
    }

    /// The streamed entry a complete block of the same message replaces.
    fn take_streamed(&mut self, message_id: &str, block: &Block) -> Option<EntryId> {
        if self.streaming.message_id != message_id || message_id.is_empty() {
            return None;
        }
        let candidates: Vec<(usize, EntryId)> = self
            .streaming
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, (_, _, done))| !done)
            .map(|(slot, (_, id, _))| (slot, *id))
            .collect();
        for (slot, id) in candidates {
            let matches = match (self.entry(id).map(|e| &e.kind), block) {
                (Some(EntryKind::Text { .. }), Block::Text(_)) => true,
                (Some(EntryKind::Thinking { .. }), Block::Thinking(_)) => true,
                (Some(EntryKind::Tool(tool)), Block::ToolUse { id, .. }) => tool.tool_use_id == *id,
                _ => false,
            };
            if matches {
                self.streaming.blocks[slot].2 = true;
                return Some(id);
            }
        }
        None
    }

    fn assistant(&mut self, message: AssistantMessage, now: Instant) {
        let parent = message.parent_tool_use_id.as_deref();
        // What the main conversation's request held; a subagent's has a context of its own.
        if parent.is_none()
            && let Some(tokens) = message.context_tokens.filter(|tokens| *tokens > 0)
        {
            let window = self.context.and_then(|fill| fill.window);
            self.context = Some(crate::usage::ContextFill { tokens, window });
        }
        if let Some(error) = &message.error {
            // A synthetic message carrying an API failure, not a reply.
            let mut text = message
                .blocks
                .iter()
                .filter_map(|block| match block {
                    Block::Text(text) => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            if error == "authentication_failed" {
                text = format!("{}\n\n{text}", auth_hint(self.agent.product()));
                self.needs_sign_in = true;
            }
            if let Some(outdated) = outdated_cli(&text) {
                self.outdated = Some(outdated);
            }
            self.status = None;
            let limited = error == "rate_limit" && parent.is_none();
            let id = self.push(
                parent,
                EntryKind::Notice {
                    level: Level::Error,
                    text,
                },
            );
            if limited {
                self.limit_reached(now);
                self.limit_notice = Some(id);
            }
            return;
        }
        self.status = None;
        for block in message.blocks {
            let streamed = self.take_streamed(&message.id, &block);
            match block {
                Block::Text(text) => match streamed.and_then(|id| self.entry_mut(id)) {
                    Some(entry) => {
                        entry.kind = EntryKind::Text {
                            text,
                            streaming: false,
                        }
                    }
                    None if text.trim().is_empty() => {}
                    None => {
                        self.push(
                            parent,
                            EntryKind::Text {
                                text,
                                streaming: false,
                            },
                        );
                    }
                },
                Block::Thinking(text) => match streamed.and_then(|id| self.entry_mut(id)) {
                    Some(Entry {
                        kind:
                            EntryKind::Thinking {
                                text: streamed_text,
                                streaming,
                                ..
                            },
                        ..
                    }) => {
                        // Redacted thinking arrives empty: keep what streamed.
                        if !text.is_empty() {
                            *streamed_text = text;
                        }
                        *streaming = false;
                    }
                    Some(_) => {}
                    None if text.trim().is_empty() => {}
                    None => {
                        self.push(
                            parent,
                            EntryKind::Thinking {
                                text,
                                streaming: false,
                                duration: None,
                            },
                        );
                    }
                },
                Block::ToolUse { id, name, input } => {
                    match streamed.and_then(|entry| self.entry_mut(entry)) {
                        Some(Entry {
                            kind: EntryKind::Tool(tool),
                            ..
                        }) => {
                            tool.input = input;
                            tool.partial_input.clear();
                            tool.status = ToolStatus::Running;
                            tool.started = Some(now);
                        }
                        _ => {
                            self.push(
                                parent,
                                EntryKind::Tool(ToolCall {
                                    tool_use_id: id,
                                    name,
                                    input,
                                    partial_input: String::new(),
                                    status: ToolStatus::Running,
                                    result: None,
                                    duration: None,
                                    children: Vec::new(),
                                    workflow: None,
                                    started: Some(now),
                                }),
                            );
                        }
                    }
                }
                Block::Other => {}
            }
        }
    }

    fn user(&mut self, message: UserMessage, now: Instant) {
        // A compaction's summary opens from its notice; it is not a message of the person's.
        if message.is_compact_summary {
            let text = message
                .blocks
                .iter()
                .filter_map(|block| match block {
                    UserBlock::Text(text) => Some(text.as_str()),
                    UserBlock::ToolResult { .. } => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            if let Some(notice) = self.compactions.last().copied()
                && !text.trim().is_empty()
            {
                self.compaction_summaries.retain(|(id, _)| *id != notice);
                self.compaction_summaries.push((notice, text));
                self.entry_changed(notice);
            }
            return;
        }
        let structured = message.tool_use_result;
        // A person's own message, as a recorded session has it.
        let person =
            !message.is_replay && !message.is_synthetic && message.parent_tool_use_id.is_none();
        // What went with it shows with its text (the first, if it has several).
        let mut attachments = message.attachments;
        let mut tool_results = false;
        for block in message.blocks {
            match block {
                UserBlock::ToolResult {
                    tool_use_id,
                    text,
                    images,
                    is_error,
                } => {
                    tool_results = true;
                    let denied = self.denied.contains(&tool_use_id);
                    self.writing_questions
                        .retain(|p| p.request.tool_use_id.as_deref() != Some(&tool_use_id));
                    self.permissions
                        .retain(|p| p.request.tool_use_id.as_deref() != Some(&tool_use_id));
                    if let Some(tool) = self.tool_mut(&tool_use_id) {
                        tool.status = if denied {
                            ToolStatus::Denied
                        } else if is_error {
                            ToolStatus::Failed
                        } else {
                            ToolStatus::Done
                        };
                        tool.duration = tool
                            .started
                            .map(|start| now.saturating_duration_since(start));
                        tool.result = Some(ToolResult {
                            text,
                            images,
                            structured: structured.clone(),
                            is_error,
                        });
                        if let Some(started) = launched(tool) {
                            self.workflow_started(started, now);
                        }
                    }
                }
                UserBlock::Text(text) => {
                    // The output of a local command (`/compact`, a model
                    // switch) comes back as a replayed user message.
                    if let Some(output) = local_command_output(&text) {
                        if !output.is_empty() {
                            self.push(
                                None,
                                EntryKind::Notice {
                                    level: Level::Info,
                                    text: output,
                                },
                            );
                        }
                    } else if let Some(ended) = TaskEnded::from_transcript(&text) {
                        self.task_ended(ended, now);
                    } else if person
                        && !is_meta_text(&text)
                        && (!text.trim().is_empty() || !attachments.is_empty())
                    {
                        // A person's message from a recorded session, without the skill that went
                        // with it.
                        let text = crate::skills::words(&text).to_owned();
                        self.push_message(text, std::mem::take(&mut attachments));
                    }
                }
            }
        }
        // A message that was pictures alone.
        if person && !tool_results && !attachments.is_empty() {
            self.push_message(String::new(), attachments);
        }
    }

    fn result(&mut self, result: TurnResult, now: Instant) {
        let stopped = self.interrupt_requested;
        let by_person = stopped && !self.round_over;
        // Claude Code answers a task's notification in a turn of its own, also when a message of
        // the person's already waits: that message's turn comes after it.
        if result.origin.as_deref() == Some("task-notification")
            && self.running
            && !self.own_turn
            && !stopped
            && result.answered.is_empty()
        {
            self.ended_in_turn = false;
            return;
        }
        // A resumed Claude Code first answers for a workflow its last process left unfinished,
        // with no words and before any message: that is no turn to show.
        if result.origin.as_deref() == Some("task-notification")
            && !result.is_error
            && !stopped
            && self.woken_at == Some(self.entries.len())
        {
            self.ended_in_turn = false;
            self.finish_turn(now);
            return;
        }
        let duration = match self.turn_started {
            Some(start) if result.duration_ms == 0 => now.saturating_duration_since(start),
            _ => Duration::from_millis(result.duration_ms),
        };
        let ended_in_turn = std::mem::take(&mut self.ended_in_turn);
        self.finish_turn(now);
        // The CLI reports the session's running total (across `--resume`):
        // the turn is what it added. A result that reports nothing (a failure
        // before any request) leaves the total as it was; a total lower than
        // the last one started over (a process that ended without saving it),
        // and then this turn's share cannot be told.
        let total = result.cost_usd.max(0.);
        let (turn_cost, session_cost) = match self.session_cost {
            Some(before) if total + 1e-9 >= before => (Some(total - before), Some(total)),
            Some(before) if total == 0. => (None, Some(before)),
            _ if total == 0. => (None, self.session_cost),
            _ => (None, Some(total)),
        };
        self.session_cost = session_cost;
        if result.fast_mode_state.is_some() {
            self.fast_mode_state = result.fast_mode_state.clone();
        }
        if let Some(window) = result.context_window {
            let tokens = self.context.map_or(0, |fill| fill.tokens);
            self.context = Some(crate::usage::ContextFill {
                tokens,
                window: Some(window),
            });
        }
        let limited = self
            .turn_limited
            .take()
            .filter(|_| result.is_error && !stopped);
        let limit_notice = self.limit_notice.take();
        // An API failure was already shown by the synthetic assistant message.
        let already_shown = self.entries.iter().rev().take(3).any(|entry| {
            matches!(&entry.kind, EntryKind::Notice { level: Level::Error, text } if text.contains(result.text.trim()) && !result.text.trim().is_empty())
        });
        if result.is_error
            && let Some(outdated) = outdated_cli(&result.text)
        {
            self.outdated = Some(outdated);
        }
        let error = (result.is_error && !stopped).then(|| {
            if already_shown {
                String::new()
            } else if result.text.is_empty() {
                format!("The turn failed ({})", result.subtype.replace('_', " "))
            } else {
                result.text.clone()
            }
        });
        let turn_end = self.push(
            None,
            EntryKind::TurnEnd(TurnSummary {
                duration,
                cost_usd: turn_cost,
                session_cost_usd: session_cost,
                stopped: by_person,
                error,
                answered: result.answered.clone(),
            }),
        );
        if let Some(window) = limited {
            if let Some(notice) = limit_notice {
                self.entry_changed(notice);
            }
            self.limit_stops.push(LimitStop {
                turn_end,
                notice: limit_notice,
                window,
            });
        }
        // A message the turn answered is no longer waiting, whatever its lifecycle said.
        self.cli_queue
            .retain(|queued| !result.answered.iter().any(|answered| answered == queued));
        if by_person {
            // The person stopped the chat: what the CLI queued meanwhile is not waited
            // for (its turn shows if the CLI starts it all the same).
            self.cli_queue.clear();
        } else if !self.cli_queue.is_empty() {
            // The CLI goes on with a message it took while this turn ran.
            self.begin_turn(now);
        } else if ended_in_turn {
            self.goes_on_until = Some(now + GOES_ON_WITHIN);
        }
    }

    /// Ends whatever is in flight: streaming stops, unanswered tools and
    /// permission requests are closed.
    fn finish_turn(&mut self, now: Instant) {
        /// Closes what is in flight in `entry`; returns whether anything was.
        fn close(entry: &mut Entry, now: Instant) -> bool {
            match &mut entry.kind {
                EntryKind::Text { streaming, .. } | EntryKind::Thinking { streaming, .. } => {
                    std::mem::take(streaming)
                }
                EntryKind::Tool(tool) => {
                    let mut closed = false;
                    if matches!(tool.status, ToolStatus::Preparing | ToolStatus::Running) {
                        tool.status = ToolStatus::Stopped;
                        tool.duration = tool
                            .started
                            .map(|start| now.saturating_duration_since(start));
                        closed = true;
                    }
                    for child in &mut tool.children {
                        closed |= close(child, now);
                    }
                    closed
                }
                _ => false,
            }
        }
        for at in 0..self.entries.len() {
            if close(&mut self.entries[at], now) {
                self.changes.entry(at);
            }
        }
        self.running = false;
        self.own_turn = false;
        self.woken_at = None;
        self.turn_started = None;
        self.interrupt_requested = false;
        self.round_over = false;
        self.status = None;
        // A workflow's agent that asks waits for its answer past the turn.
        let goes_on = !self.workflows.is_empty();
        self.writing_questions
            .retain(|pending| goes_on && pending.request.agent_id.is_some());
        self.permissions
            .retain(|pending| goes_on && pending.request.agent_id.is_some());
        self.mcp_questions.clear();
        self.streaming = Streaming::default();
    }
}

/// How long Claude Code may take to go on by itself after a workflow ended: it does within
/// milliseconds, and the chat reads as finished when it did not.
const GOES_ON_WITHIN: Duration = Duration::from_secs(5);

/// How long an agent may take to start the next turn of its goal: it does at once, and the chat
/// reads as finished when it did not.
const GOAL_GOES_ON_WITHIN: Duration = Duration::from_secs(30);

/// The workflow a `Workflow` call's result says it launched.
fn launched(tool: &ToolCall) -> Option<WorkflowStarted> {
    let structured = tool.result.as_ref()?.structured.as_ref()?;
    let field = |key: &str| structured.get(key).and_then(Value::as_str);
    (tool.name == WORKFLOW_TOOL && field("status") == Some("async_launched")).then(|| {
        WorkflowStarted {
            task_id: field("taskId").unwrap_or_default().to_string(),
            tool_use_id: tool.tool_use_id.clone(),
            name: field("workflowName").map(str::to_string),
            description: field("summary").map(str::to_string),
        }
    })
}

/// The text inside `<local-command-stdout>…</local-command-stdout>`.
fn local_command_output(text: &str) -> Option<String> {
    let start = text.find("<local-command-stdout>")? + "<local-command-stdout>".len();
    let end = text[start..].find("</local-command-stdout>")? + start;
    Some(text[start..end].trim().to_string())
}

/// Text the CLI records as a user message but a person never typed.
fn is_meta_text(text: &str) -> bool {
    let text = text.trim_start();
    [
        "<command-name>",
        "<command-message>",
        "<local-command-caveat>",
        "<system-reminder>",
        "<task-notification>",
        "Caveat: The messages below",
        "[Request interrupted",
    ]
    .iter()
    .any(|prefix| text.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::parse;

    /// Whatever the CLI and the person do, [`Thread::changed_since`] names every top-level entry
    /// that changed or came since the mark, or says that anything may have. Random streams of
    /// replies, tool calls (some a subagent's, under a `Task` call), their results, turn ends,
    /// notes, messages taken back and process ends, checked against a copy of the entries. Replay a
    /// failure with `SEED=<seed> cargo test -p glint-agent random_changes`.
    #[test]
    fn random_changes_name_every_changed_entry() {
        use serde_json::json;
        glint_platform::seeds::run("glint-agent", "random_changes", 200, |rng| {
            let now = Instant::now();
            let mut thread = Thread::default();
            let mut tools: Vec<String> = Vec::new();
            let mut notes: Vec<EntryId> = Vec::new();
            let mut next = 0;
            let mut block = 0;
            for _ in 0..80 {
                let before = thread.entries().to_vec();
                let mark = thread.change_mark();
                let apply = |thread: &mut Thread, line: serde_json::Value| {
                    thread.apply(parse(&line.to_string()).expect("a line"), now)
                };
                let parent = (rng.chance(30) && !tools.is_empty())
                    .then(|| tools[rng.below(tools.len())].clone());
                next += 1;
                match rng.below(15) {
                    12 => {
                        let id = format!("tool{next}");
                        tell(
                            &mut thread,
                            &crate::fake::workflow::launched(&id, "greet"),
                            now,
                        );
                        tools.push(id);
                    }
                    13 if !tools.is_empty() => {
                        use crate::fake::workflow::{agent, progress};
                        let id = &tools[rng.below(tools.len())];
                        let agents = json!([agent(&format!("agent {next}"), 1, "start")]);
                        tell(&mut thread, &[progress(id, agents)], now);
                    }
                    14 if !tools.is_empty() => {
                        let id = &tools[rng.below(tools.len())];
                        let end = crate::fake::workflow::ended(id, "completed");
                        tell(&mut thread, &[end], now);
                    }
                    0 => {
                        thread.push_user(&format!("message {next}"), Vec::new(), now);
                    }
                    1 => {
                        block += 1;
                        apply(
                            &mut thread,
                            json!({"type": "stream_event",
                            "parent_tool_use_id": parent,
                            "event": {"type": "content_block_start", "index": block,
                                "content_block": {"type": "text", "text": ""}}}),
                        );
                    }
                    2 | 3 => apply(
                        &mut thread,
                        json!({"type": "stream_event",
                        "event": {"type": "content_block_delta", "index": rng.in_range(0..block + 1),
                            "delta": {"type": "text_delta", "text": "word "}}}),
                    ),
                    4 => {
                        let id = format!("tool{next}");
                        tools.push(id.clone());
                        let name = if rng.chance(30) { "Task" } else { "Bash" };
                        apply(
                            &mut thread,
                            json!({"type": "assistant", "parent_tool_use_id": parent,
                            "message": {"id": format!("m{next}"), "content": [
                                {"type": "tool_use", "id": id, "name": name,
                                    "input": {"command": "ls"}}]}}),
                        );
                    }
                    5 if !tools.is_empty() => {
                        let id = tools[rng.below(tools.len())].clone();
                        apply(
                            &mut thread,
                            json!({"type": "user", "message": {"content": [
                            {"type": "tool_result", "tool_use_id": id, "content": "ok"}]}}),
                        );
                    }
                    6 => apply(
                        &mut thread,
                        json!({"type": "assistant", "parent_tool_use_id": parent,
                        "message": {"id": format!("m{next}"), "content": [
                            {"type": "text", "text": "a reply"}]}}),
                    ),
                    7 => apply(
                        &mut thread,
                        json!({"type": "result", "subtype": "success",
                        "is_error": false, "duration_ms": 5}),
                    ),
                    8 => notes.push(thread.push_note(Level::Info, "Creating the worktree…")),
                    9 if !notes.is_empty() => {
                        let note = notes[rng.below(notes.len())];
                        thread.set_note(note, Level::Info, format!("Created {next}"));
                    }
                    10 => {
                        let shown = thread.show_user("waiting", Vec::new());
                        if rng.chance(50) {
                            thread.remove_entry(shown);
                        }
                    }
                    _ => thread.process_exited(rng.chance(50).then(|| "ended".into()), now),
                }
                let after = thread.entries();
                match thread.changed_since(mark) {
                    Changed::All => {}
                    Changed::Entries(changed) => {
                        assert!(after.len() >= before.len(), "entries went away unannounced");
                        for (at, entry) in after.iter().enumerate() {
                            if before.get(at) != Some(entry) {
                                assert!(
                                    changed.contains(&at),
                                    "entry {at} changed, not named in {changed:?}: {entry:?}"
                                );
                            }
                        }
                    }
                }
            }
        });
    }

    /// A message sent while a turn runs, as Claude Code (2.1.337) answers it: one it queues
    /// keeps the chat running through its own turn, one that joins the running turn ends with
    /// it, and each turn's end says which messages it answered. A stop, or the process's
    /// end, leaves nothing running for what was queued.
    #[test]
    fn a_message_sent_while_a_turn_runs() {
        let now = Instant::now();
        let mut thread = Thread::default();
        let lifecycle = |thread: &mut Thread, uuid: &str, state: &str| {
            thread.apply(
                parse(&format!(
                    r#"{{"type":"command_lifecycle","command_uuid":"{uuid}","state":"{state}"}}"#
                ))
                .expect("a lifecycle line"),
                now,
            )
        };
        let result = |thread: &mut Thread, answered: &[&str]| {
            thread.apply(
                parse(
                    &serde_json::json!({"type": "result", "subtype": "success", "is_error": false,
                        "duration_ms": 5, "user_message_uuids": answered})
                    .to_string(),
                )
                .expect("a result"),
                now,
            )
        };
        let send = |thread: &mut Thread, text: &str, uuid: &str| {
            thread.push_user(text, Vec::new(), now);
            let entry = thread.entries().last().expect("the message").id;
            thread.name_message(entry, uuid.to_string());
            lifecycle(thread, uuid, "queued");
            entry
        };
        // Queued: the CLI answers it in a turn of its own after the result.
        send(&mut thread, "one", "u1");
        lifecycle(&mut thread, "u1", "started");
        let two = send(&mut thread, "two", "u2");
        result(&mut thread, &["u1"]);
        assert!(
            thread.is_running(),
            "the CLI goes on with the queued message"
        );
        lifecycle(&mut thread, "u1", "completed");
        lifecycle(&mut thread, "u2", "started");
        result(&mut thread, &["u2"]);
        lifecycle(&mut thread, "u2", "completed");
        assert!(!thread.is_running());
        assert_eq!(thread.message_uuid(two), Some("u2"));
        // Joined: it starts within the running turn, whose result answers both.
        send(&mut thread, "three", "u3");
        lifecycle(&mut thread, "u3", "started");
        send(&mut thread, "four", "u4");
        lifecycle(&mut thread, "u4", "started");
        result(&mut thread, &["u3", "u4"]);
        assert!(!thread.is_running(), "nothing is queued");
        let answered: Vec<Vec<String>> = thread
            .entries()
            .iter()
            .filter_map(|entry| match &entry.kind {
                EntryKind::TurnEnd(end) => Some(end.answered.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(answered, [vec!["u1"], vec!["u2"], vec!["u3", "u4"]]);
        // Stopped with a message queued: the chat stops, and shows the queued message's
        // turn if the CLI starts it all the same.
        send(&mut thread, "five", "u5");
        lifecycle(&mut thread, "u5", "started");
        send(&mut thread, "six", "u6");
        thread.interrupt_requested();
        result(&mut thread, &["u5"]);
        assert!(!thread.is_running(), "stopped");
        lifecycle(&mut thread, "u6", "started");
        assert!(
            thread.is_running(),
            "the CLI took the queued message after all"
        );
        result(&mut thread, &["u6"]);
        assert!(!thread.is_running());
        // The process ends with a message queued: nothing is left running for it.
        send(&mut thread, "seven", "u7");
        lifecycle(&mut thread, "u7", "started");
        send(&mut thread, "eight", "u8");
        thread.process_exited(Some("Claude Code exited (code 1).".into()), now);
        assert!(!thread.is_running());
        send(&mut thread, "nine", "u9");
        lifecycle(&mut thread, "u9", "started");
        result(&mut thread, &["u9"]);
        assert!(!thread.is_running(), "the dead process's queue is gone");
        // Told out of order (queued after it started), a message a result answered does
        // not keep the chat busy.
        send(&mut thread, "ten", "u10");
        lifecycle(&mut thread, "u10", "started");
        lifecycle(&mut thread, "u10", "queued");
        result(&mut thread, &["u10"]);
        assert!(!thread.is_running());
    }

    /// Which messages a chat can go back to, and the points the agent named. A message sent while a
    /// turn ran began none; a point serves a cut only with nothing said between it and the cut;
    /// going back keeps the points before the cut, and so does a fork's copy; a compaction puts
    /// what is above it out of reach.
    #[test]
    fn points_to_go_back_to() {
        let now = Instant::now();
        let reply = |thread: &mut Thread, id: &str, text: &str| -> EntryId {
            feed(
                thread,
                &[&format!(
                    r#"{{"type":"assistant","message":{{"id":"{id}","content":[{{"type":"text","text":"{text}"}}]}}}}"#
                )],
            );
            thread.last_entry().expect("the reply")
        };
        let end = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":10}"#;
        let mut thread = Thread::default();
        let first = thread.push_user("first", Vec::new(), now);
        let one = reply(&mut thread, "m1", "one");
        // Sent while the turn runs: it joins it.
        let joined = thread.push_user("and this", Vec::new(), now);
        feed(&mut thread, &[end]);
        thread.add_mark(thread.last_entry(), "t1", "turn-1");
        let second = thread.push_user("second", Vec::new(), now);
        let two = reply(&mut thread, "m2", "two");
        feed(&mut thread, &[end]);
        thread.add_mark(thread.last_entry(), "t1", "turn-2");

        assert!(thread.starts_turn(first));
        assert!(!thread.starts_turn(joined), "sent while a turn ran");
        assert!(!thread.starts_turn(one), "not a message");
        assert!(thread.starts_turn(second));
        assert_eq!(thread.turn_start(one), Some(first));
        assert_eq!(thread.turn_start(joined), Some(first));
        assert_eq!(thread.turn_start(two), Some(second));
        assert_eq!(thread.next_turn_start(one), Some(second));
        assert_eq!(thread.next_turn_start(joined), Some(second));
        assert_eq!(thread.next_turn_start(two), None);
        assert!(!thread.said_before(Some(first)), "nothing before the first");
        assert!(thread.said_before(Some(second)));
        assert_eq!(thread.mark_for(Some(second)), Some(("t1", "turn-1")));
        assert_eq!(thread.mark_for(None), Some(("t1", "turn-2")));
        assert_eq!(
            thread.mark_for(Some(joined)),
            None,
            "the reply before it was said after the last point"
        );

        // A fork from the first turn keeps it, and the point after it.
        let copy = thread.copy_before(Some(second));
        assert_eq!(copy.entries().len(), thread.index_of(second).unwrap());
        assert_eq!(copy.mark_for(None), Some(("t1", "turn-1")));
        assert!(copy.session_id().is_none() && !copy.is_running());
        assert_eq!(copy.message_uuid(first), thread.message_uuid(first));

        thread.name_message(second, "u-2".into());
        thread.apply(
            parse(r#"{"type":"system","subtype":"init","session_id":"t1","model":"m","permissionMode":"default"}"#)
                .unwrap(),
            now,
        );
        assert_eq!(thread.session_id(), Some("t1"));
        let (text, _) = thread.go_back_to(second).expect("a message");
        assert_eq!(text, "second");
        assert_eq!(thread.last_entry(), thread.entries().last().map(|e| e.id));
        assert!(thread.index_of(second).is_none() && thread.index_of(two).is_none());
        assert_eq!(thread.message_uuid(second), None, "its name went with it");
        assert_eq!(
            thread.session_id(),
            None,
            "the chat waits for a session of its own"
        );
        assert_eq!(
            thread.mark_for(None),
            Some(("t1", "turn-1")),
            "the point before it stays"
        );
        assert!(!thread.is_running());

        // A compaction puts what is above it out of reach.
        let third = thread.push_user("third", Vec::new(), now);
        thread.apply(Incoming::Compacted(Default::default()), now);
        feed(&mut thread, &[end]);
        let fourth = thread.push_user("fourth", Vec::new(), now);
        feed(&mut thread, &[end]);
        assert!(thread.compacted_since(Some(first)));
        assert!(thread.compacted_since(Some(third)));
        assert!(!thread.compacted_since(Some(fourth)));
        assert!(!thread.compacted_since(None));
    }

    /// A compaction's notice says why it happened, and its summary opens from it.
    #[test]
    fn compaction_notice_says_why() {
        let mut thread = Thread::new();
        feed(
            &mut thread,
            &[
                r#"{"type":"system","subtype":"compact_boundary","compact_metadata":{"trigger":"auto","pre_tokens":148213}}"#,
                r#"{"type":"user","isCompactSummary":true,"message":{"role":"user","content":"This session is being continued. Summary: the lexer was fixed."}}"#,
                r#"{"type":"system","subtype":"compact_boundary","compact_metadata":{"trigger":"manual","pre_tokens":30000}}"#,
            ],
        );
        let notices: Vec<(EntryId, String)> = thread
            .entries()
            .iter()
            .filter_map(|entry| match &entry.kind {
                EntryKind::Notice { text, .. } => Some((entry.id, text.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(
            notices.len(),
            2,
            "the summary is not a message: {notices:?}"
        );
        assert_eq!(notices[0].1, "Context compacted (148k tokens → summary)");
        assert_eq!(notices[1].1, "Compacted on request");
        assert_eq!(
            thread.compaction_summary(notices[0].0),
            Some("This session is being continued. Summary: the lexer was fixed.")
        );
        assert_eq!(thread.compaction_summary(notices[1].0), None);
        // The UI words the notice from what the agent said.
        assert_eq!(
            thread
                .compaction(notices[0].0)
                .map(|c| (c.trigger.as_deref(), c.pre_tokens)),
            Some((Some("auto"), Some(148213)))
        );
        assert_eq!(
            thread
                .compaction(notices[1].0)
                .and_then(|c| c.trigger.as_deref()),
            Some("manual")
        );
        assert!(
            !thread
                .entries()
                .iter()
                .any(|entry| matches!(entry.kind, EntryKind::User { .. }))
        );
    }

    /// A turn that a `rejected` window stops ends with a limit stop naming the window and the error
    /// notice it replaces; a turn the person stopped, or one that succeeds, has none.
    #[test]
    fn a_rejected_window_stops_the_turn() {
        let now = Instant::now();
        let mut thread = Thread::new();
        thread.push_user("go", Vec::new(), now);
        feed(
            &mut thread,
            &[
                r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","resetsAt":4102444800,"rateLimitType":"seven_day","utilization":0.85}}"#,
                r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":4102444800,"rateLimitType":"five_hour"}}"#,
                r#"{"type":"assistant","error":"rate_limit","message":{"id":"x","content":[{"type":"text","text":"Claude AI usage limit reached|4102444800"}]}}"#,
                r#"{"type":"result","subtype":"success","is_error":true,"result":"Claude AI usage limit reached|4102444800"}"#,
            ],
        );
        let stops = thread.limit_stops();
        assert_eq!(stops.len(), 1);
        let window = stops[0].window.as_ref().expect("the window");
        assert_eq!(window.kind, crate::usage::WindowKind::FiveHour);
        let notice = stops[0].notice.expect("the error notice");
        assert!(thread.limit_stop_at(notice).is_some());
        assert!(thread.limit_stop_at(stops[0].turn_end).is_some());
        assert_eq!(
            thread.limits().windows(std::time::SystemTime::now()).len(),
            2
        );
        // The next turn succeeds: no stop.
        thread.push_user("again", Vec::new(), now);
        feed(
            &mut thread,
            &[r#"{"type":"result","subtype":"success","is_error":false,"result":"ok"}"#],
        );
        assert_eq!(thread.limit_stops().len(), 1);
    }

    /// The main conversation's last request fills the context, with what it read from the cache and
    /// wrote there; a subagent's does not. The result says how large the window is: the largest of
    /// its models', since a smaller one may work beside.
    #[test]
    fn the_context_fill_follows_the_last_request() {
        let mut thread = Thread::new();
        thread.push_user("go", Vec::new(), Instant::now());
        #[rustfmt::skip]
        let lines = [
            (r#"{"type":"assistant","message":{"id":"a","content":[{"type":"text","text":"one"}]}}"#, None),
            (r#"{"type":"assistant","message":{"id":"b","content":[{"type":"text","text":"two"}],"usage":{"input_tokens":3,"cache_read_input_tokens":40000,"cache_creation_input_tokens":7997}}}"#,
                Some((48_000, None))),
            (r#"{"type":"assistant","parent_tool_use_id":"task-1","message":{"id":"c","content":[{"type":"text","text":"sub"}],"usage":{"input_tokens":190000}}}"#,
                Some((48_000, None))),
            (r#"{"type":"result","subtype":"success","usage":{"input_tokens":999999}}"#, Some((48_000, None))),
            (r#"{"type":"result","subtype":"success","modelUsage":{"claude-haiku":{"contextWindow":200000},"claude-opus[1m]":{"contextWindow":1000000}}}"#,
                Some((48_000, Some(1_000_000)))),
        ];
        for (line, fill) in lines {
            feed(&mut thread, &[line]);
            let shown = thread.context().map(|fill| (fill.tokens, fill.window));
            assert_eq!(shown, fill, "{line}");
        }
    }

    fn feed(thread: &mut Thread, lines: &[&str]) {
        let now = Instant::now();
        for line in lines {
            thread.apply(parse(line).expect("valid line"), now);
        }
    }

    fn kinds(thread: &Thread) -> Vec<String> {
        thread
            .entries()
            .iter()
            .map(|entry| match &entry.kind {
                EntryKind::User { text, .. } => format!("user:{text}"),
                EntryKind::Text { text, streaming } => {
                    format!("text{}:{text}", if *streaming { "~" } else { "" })
                }
                EntryKind::Thinking {
                    text, streaming, ..
                } => {
                    format!("think{}:{text}", if *streaming { "~" } else { "" })
                }
                EntryKind::Tool(tool) => format!("tool:{}:{:?}", tool.name, tool.status),
                EntryKind::Notice { level, text } => format!("{level:?}:{text}"),
                EntryKind::TurnEnd(end) => format!(
                    "end{}{}",
                    if end.stopped { ":stopped" } else { "" },
                    end.error
                        .as_ref()
                        .map_or(String::new(), |e| format!(":error:{e}"))
                ),
            })
            .collect()
    }

    #[test]
    fn a_streamed_turn_with_a_tool() {
        let mut thread = Thread::new();
        thread.push_user("Fix the bug", Vec::new(), Instant::now());
        assert!(thread.is_running());
        feed(
            &mut thread,
            &[
                r#"{"type":"system","subtype":"init","session_id":"s1","model":"claude-opus","permissionMode":"default"}"#,
                r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"m1"}}}"#,
                r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}}"#,
                r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Look at "}}}"#,
                r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"main.rs"}}}"#,
            ],
        );
        assert_eq!(
            kinds(&thread),
            ["user:Fix the bug", "think~:Look at main.rs"]
        );
        feed(
            &mut thread,
            &[
                r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
                r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"thinking","thinking":"Look at main.rs"}]}}"#,
                r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}}"#,
                r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"I'll read "}}}"#,
                r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"it."}}}"#,
                r#"{"type":"stream_event","event":{"type":"content_block_stop","index":1}}"#,
                r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"I'll read it."}]}}"#,
                r#"{"type":"stream_event","event":{"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"t1","name":"Read","input":{}}}}"#,
                r#"{"type":"stream_event","event":{"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"file_path\":"}}}"#,
            ],
        );
        assert_eq!(
            kinds(&thread),
            [
                "user:Fix the bug",
                "think:Look at main.rs",
                "text:I'll read it.",
                "tool:Read:Preparing"
            ],
            "complete blocks replace the streamed ones instead of duplicating them"
        );
        feed(
            &mut thread,
            &[
                r#"{"type":"stream_event","event":{"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"\"/p/main.rs\"}"}}}"#,
                r#"{"type":"stream_event","event":{"type":"content_block_stop","index":2}}"#,
            ],
        );
        let input = &thread.tool("t1").unwrap().input;
        assert_eq!(input["file_path"], "/p/main.rs");
        feed(
            &mut thread,
            &[
                r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"/p/main.rs"}}]}}"#,
                r#"{"type":"stream_event","event":{"type":"message_stop"}}"#,
            ],
        );
        assert_eq!(thread.tool("t1").unwrap().status, ToolStatus::Running);
        feed(
            &mut thread,
            &[
                r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"fn main() {}"}]},"tool_use_result":{"type":"text","file":{"filePath":"/p/main.rs","numLines":1}}}"#,
                r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"m2"}}}"#,
                r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
                r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Done."}}}"#,
                r#"{"type":"assistant","message":{"id":"m2","content":[{"type":"text","text":"Done."}]}}"#,
                r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":4200,"total_cost_usd":0.02,"result":"Done."}"#,
            ],
        );
        let tool = thread.tool("t1").unwrap();
        assert_eq!(tool.status, ToolStatus::Done);
        assert_eq!(tool.result.as_ref().unwrap().text, "fn main() {}");
        assert!(tool.result.as_ref().unwrap().structured.is_some());
        assert_eq!(
            kinds(&thread),
            [
                "user:Fix the bug",
                "think:Look at main.rs",
                "text:I'll read it.",
                "tool:Read:Done",
                "text:Done.",
                "end"
            ]
        );
        assert!(!thread.is_running());
        assert_eq!(thread.session_id(), Some("s1"));
        assert_eq!(thread.title(), Some("Fix the bug"));
        assert!((thread.cost_usd() - 0.02).abs() < 1e-9);
    }

    /// A step's question and an MCP server's (Claude Code's side; Codex's is `elicitation_is_asked`
    /// in `tests/codex.rs`) wait in the chat until they are answered or Claude Code withdraws them;
    /// nothing is declined unseen.
    #[test]
    fn permissions_denials_and_cancels() {
        use crate::mcp::question::{FieldKind, QuestionKind};
        let mut thread = Thread::new();
        thread.push_user("delete it", Vec::new(), Instant::now());
        feed(
            &mut thread,
            &[
                r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"rm -rf x"}}]}}"#,
                r#"{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"rm -rf x"},"tool_use_id":"t1"}}"#,
                r#"{"type":"control_request","request_id":"r2","request":{"subtype":"can_use_tool","tool_name":"Edit","input":{},"tool_use_id":"t2"}}"#,
                r#"{"type":"control_request","request_id":"e1","request":{"subtype":"elicitation","mcp_server_name":"linear","message":"Which team?","mode":"form","requested_schema":{"type":"object","properties":{"team":{"type":"string","enum":["eng","ops"]},"urgent":{"type":"boolean"}},"required":["team"]},"property_order":["team","urgent"]}}"#,
                r#"{"type":"control_request","request_id":"e2","request":{"subtype":"elicitation","mcp_server_name":"github","message":"Authorize","mode":"url","url":"https://github.com/login/device","elicitation_id":"x"}}"#,
            ],
        );
        let waiting = |thread: &Thread| {
            let steps = thread.pending_permissions().iter();
            let steps = steps.map(|one| format!("{}: {}", one.request_id, one.request.tool_name));
            let servers = thread.pending_mcp_questions().iter();
            let servers =
                servers.map(|one| format!("{}: {}, {}", one.request_id, one.server, one.message));
            steps.chain(servers).collect::<Vec<_>>()
        };
        assert_eq!(
            waiting(&thread),
            [
                "r1: Bash",
                "r2: Edit",
                "e1: linear, Which team?",
                "e2: github, Authorize"
            ]
        );
        let asked = thread.pending_mcp_questions();
        let QuestionKind::Form(fields) = &asked[0].kind else {
            panic!("a form")
        };
        assert_eq!(
            (fields[0].name.as_str(), fields[0].required),
            ("team", true)
        );
        assert!(matches!(fields[0].kind, FieldKind::Choice(_)));
        assert_eq!(fields[1].kind, FieldKind::Bool);
        let page = QuestionKind::Url("https://github.com/login/device".into());
        assert_eq!(asked[1].kind, page);

        thread.permission_resolved("r1", false);
        thread.mcp_question_resolved("e1");
        assert_eq!(waiting(&thread), ["r2: Edit", "e2: github, Authorize"]);
        feed(
            &mut thread,
            &[
                r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"The user said no","is_error":true}]}}"#,
                r#"{"type":"control_cancel_request","request_id":"r2"}"#,
            ],
        );
        assert_eq!(thread.tool("t1").unwrap().status, ToolStatus::Denied);
        assert_eq!(waiting(&thread), ["e2: github, Authorize"]);
        let withdrawn = r#"{"type":"control_cancel_request","request_id":"e2"}"#;
        feed(&mut thread, &[withdrawn]);
        assert!(waiting(&thread).is_empty());
    }

    #[test]
    fn stopping_closes_what_was_running() {
        let mut thread = Thread::new();
        thread.push_user("long task", Vec::new(), Instant::now());
        feed(
            &mut thread,
            &[
                r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"m1"}}}"#,
                r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":"Work"}}}"#,
                r#"{"type":"assistant","message":{"id":"m0","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"sleep 99"}}]}}"#,
                r#"{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{},"tool_use_id":"t9"}}"#,
            ],
        );
        thread.interrupt_requested();
        feed(
            &mut thread,
            &[
                r#"{"type":"result","subtype":"error_during_execution","is_error":true,"duration_ms":900}"#,
            ],
        );
        assert_eq!(
            kinds(&thread),
            [
                "user:long task",
                "text:Work",
                "tool:Bash:Stopped",
                "end:stopped"
            ],
            "a stop is not an error"
        );
        assert!(!thread.is_running());
        assert!(thread.pending_permissions().is_empty());
    }

    /// The CLI reports the session's running total with each turn: a turn
    /// shows what it added, the chat keeps the total. A reopened chat goes on
    /// from the total its transcript noted; without one, the next turn's own
    /// cost cannot be told. A failure that reports nothing keeps the total.
    #[test]
    fn a_turn_costs_what_it_added_to_the_running_total() {
        let result = |total: f64| {
            format!(
                r#"{{"type":"result","subtype":"success","is_error":false,"duration_ms":10,"total_cost_usd":{total}}}"#
            )
        };
        let failed = r#"{"type":"result","subtype":"success","is_error":true,"api_error_status":401,"duration_ms":10,"total_cost_usd":0,"result":"Failed to authenticate."}"#;
        let ends = |thread: &Thread| -> Vec<(Option<f64>, Option<f64>)> {
            thread
                .entries()
                .iter()
                .filter_map(|entry| match &entry.kind {
                    EntryKind::TurnEnd(end) => Some((
                        end.cost_usd.map(|c| (c * 1000.).round() / 1000.),
                        end.session_cost_usd.map(|c| (c * 1000.).round() / 1000.),
                    )),
                    _ => None,
                })
                .collect()
        };
        let turn = |thread: &mut Thread, line: &str| {
            thread.push_user("go", Vec::new(), Instant::now());
            feed(thread, &[line]);
        };

        // A new chat: 0.40, then 0.75 in all (0.35 for the second turn).
        let mut thread = Thread::new();
        turn(&mut thread, &result(0.40));
        turn(&mut thread, &result(0.75));
        // A failure that reports nothing: no price, the total stays.
        turn(&mut thread, failed);
        turn(&mut thread, &result(1.0));
        assert_eq!(
            ends(&thread),
            [
                (Some(0.40), Some(0.40)),
                (Some(0.35), Some(0.75)),
                (None, Some(0.75)),
                (Some(0.25), Some(1.0)),
            ]
        );
        assert!((thread.cost_usd() - 1.0).abs() < 1e-9, "the chat's total");

        // Reopened at 25.70 (as its transcript noted): the next turn is 0.02.
        let mut reopened = Thread::new();
        reopened.set_session_cost(Some(25.70));
        turn(&mut reopened, &result(25.72));
        assert_eq!(ends(&reopened), [(Some(0.02), Some(25.72))]);

        // Reopened with no total noted: the turn's own cost is not known, the
        // next one is.
        let mut unknown = Thread::new();
        unknown.set_session_cost(None);
        turn(&mut unknown, &result(25.72));
        turn(&mut unknown, &result(25.80));
        assert_eq!(
            ends(&unknown),
            [(None, Some(25.72)), (Some(0.08), Some(25.80))]
        );

        // A total lower than the last: the CLI started counting over.
        let mut over = Thread::new();
        turn(&mut over, &result(3.0));
        turn(&mut over, &result(1.0));
        turn(&mut over, &result(1.5));
        assert_eq!(
            ends(&over),
            [
                (Some(3.0), Some(3.0)),
                (None, Some(1.0)),
                (Some(0.5), Some(1.5))
            ]
        );
    }

    /// The service refuses a model to a CLI that is too old: the chat knows
    /// which versions, until the next message.
    #[test]
    fn an_outdated_cli_is_told_apart() {
        let refusal = "API Error: 400 Claude Code 2.1.183 does not support this model; \
                       version 2.1.280 or newer is required. Run 'claude update', or update \
                       the Claude desktop app, then try again.";
        assert_eq!(
            outdated_cli(refusal),
            Some(Outdated {
                have: "2.1.183".into(),
                need: "2.1.280".into(),
            })
        );
        for other in [
            "API Error: 400 The model does not exist",
            "Failed to authenticate. API Error: 401",
            "Claude Code 2.1.183 does not support this model",
            "",
        ] {
            assert_eq!(outdated_cli(other), None, "{other:?}");
        }

        let now = Instant::now();
        let mut thread = Thread::new();
        thread.push_user("hi", Vec::new(), now);
        let line = format!(
            r#"{{"type":"assistant","message":{{"id":"x","model":"<synthetic>","content":[{{"type":"text","text":"{refusal}"}}]}},"error":"invalid_request"}}"#
        );
        feed(
            &mut thread,
            &[
                line.as_str(),
                r#"{"type":"result","subtype":"success","is_error":true,"api_error_status":400,"duration_ms":300,"result":"x"}"#,
            ],
        );
        assert_eq!(
            thread.needs_update().map(|outdated| outdated.need.as_str()),
            Some("2.1.280")
        );
        assert!(!thread.needs_sign_in());
        // The next message starts clean.
        thread.push_user("again", Vec::new(), now);
        assert_eq!(thread.needs_update(), None);
    }

    #[test]
    fn an_authentication_failure_explains_what_to_do() {
        let mut thread = Thread::new();
        thread.push_user("hi", Vec::new(), Instant::now());
        feed(
            &mut thread,
            &[
                r#"{"type":"system","subtype":"api_retry","attempt":1,"max_retries":10,"error_status":401,"error":"authentication_failed"}"#,
            ],
        );
        assert_eq!(
            thread.status(),
            Some("Retrying (1/10): authentication failed…")
        );
        feed(
            &mut thread,
            &[
                r#"{"type":"assistant","message":{"id":"x","model":"<synthetic>","content":[{"type":"text","text":"Failed to authenticate. API Error: 401"}]},"error":"authentication_failed"}"#,
                r#"{"type":"result","subtype":"success","is_error":true,"api_error_status":401,"duration_ms":2783,"result":"Failed to authenticate. API Error: 401"}"#,
            ],
        );
        let kinds = kinds(&thread);
        assert_eq!(kinds.len(), 3, "{kinds:?}");
        assert!(
            kinds[1].starts_with("Error:Claude Code is not signed in"),
            "{kinds:?}"
        );
        assert!(kinds[1].contains("Sign in below") && kinds[1].contains("401"));
        assert!(thread.needs_sign_in());
        assert_eq!(kinds[2], "end:error:", "the notice already said why");
        assert_eq!(thread.status(), None);

        // After signing in the message is tried again: the failure goes away.
        assert_eq!(
            thread.retry_last_user(Instant::now()),
            Some(("hi".to_string(), Vec::new()))
        );
        assert_eq!(self::kinds(&thread), ["user:hi"]);
        assert!(thread.is_running() && !thread.needs_sign_in());
        assert_eq!(
            thread.retry_last_user(Instant::now()),
            None,
            "not while it runs"
        );
    }

    #[test]
    fn subagent_messages_nest_under_their_task() {
        let mut thread = Thread::new();
        thread.push_user("explore", Vec::new(), Instant::now());
        feed(
            &mut thread,
            &[
                r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"task1","name":"Task","input":{"description":"Find usages"}}]}}"#,
                r#"{"type":"assistant","parent_tool_use_id":"task1","message":{"id":"s1","content":[{"type":"tool_use","id":"g1","name":"Grep","input":{"pattern":"foo"}}]}}"#,
                r#"{"type":"user","parent_tool_use_id":"task1","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"g1","content":"a.rs"}]}}"#,
                r#"{"type":"assistant","parent_tool_use_id":"task1","message":{"id":"s2","content":[{"type":"text","text":"Found one."}]}}"#,
                r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"task1","content":"Found one."}]}}"#,
            ],
        );
        assert_eq!(kinds(&thread), ["user:explore", "tool:Task:Done"]);
        let task = thread.tool("task1").unwrap();
        assert_eq!(task.children.len(), 2);
        assert_eq!(thread.tool("g1").unwrap().status, ToolStatus::Done);
    }

    #[test]
    fn local_command_output_and_recorded_user_messages() {
        let mut thread = Thread::new();
        feed(
            &mut thread,
            &[
                r#"{"type":"user","isReplay":true,"message":{"role":"user","content":"<local-command-stdout>Set model to sonnet</local-command-stdout>"}}"#,
                r#"{"type":"user","message":{"role":"user","content":"What does this do?"}}"#,
                r#"{"type":"user","message":{"role":"user","content":"<system-reminder>ignore</system-reminder>"}}"#,
                r#"{"type":"user","isReplay":true,"message":{"role":"user","content":"echo of what the host sent"}}"#,
            ],
        );
        assert_eq!(
            kinds(&thread),
            ["Info:Set model to sonnet", "user:What does this do?"]
        );
    }

    #[test]
    fn an_unexpected_exit_is_reported_once() {
        let mut thread = Thread::new();
        thread.push_user("hi", Vec::new(), Instant::now());
        thread.process_exited(Some("Claude Code exited (code 1)".into()), Instant::now());
        assert_eq!(
            kinds(&thread),
            ["user:hi", "Error:Claude Code exited (code 1)"]
        );
        assert!(!thread.is_running());
        // After a failed turn that explained itself, the exit adds nothing.
        let mut thread = Thread::new();
        thread.push_user("hi", Vec::new(), Instant::now());
        feed(
            &mut thread,
            &[
                r#"{"type":"result","subtype":"success","is_error":true,"result":"Credit balance is too low"}"#,
            ],
        );
        thread.process_exited(Some("Claude Code exited (code 1)".into()), Instant::now());
        assert_eq!(
            kinds(&thread),
            ["user:hi", "end:error:Credit balance is too low"]
        );
    }

    /// What Claude Code sends of a workflow, one line at a time, as the session applies it.
    fn tell(thread: &mut Thread, steps: &[crate::fake::Step], now: Instant) {
        for step in steps {
            let crate::fake::Step::Say(line) = step else {
                panic!("not a line: {step:?}");
            };
            let message = parse(line).unwrap();
            thread.wake(&message, now);
            thread.apply(message, now);
        }
    }

    fn workflow_view(thread: &Thread) -> (String, Option<String>) {
        let view = crate::tools::describe(thread.tool("w1").unwrap(), None);
        (view.title, view.detail)
    }

    /// A workflow goes on after the turn that started it, and its block is drawn again as it does.
    /// It stops with its process, and in a fork of the chat, which has none of it running.
    #[test]
    fn a_workflow_runs_past_its_turn() {
        use crate::fake::workflow::{agent, ended, launched, phase, progress};
        use serde_json::json;
        let now = Instant::now();
        let mut thread = Thread::new();
        thread.push_user("greet me", Vec::new(), now);
        tell(&mut thread, &launched("w1", "greet"), now);
        tell(
            &mut thread,
            &[progress(
                "w1",
                json!([phase(1, "Greet"), agent("one", 1, "start")]),
            )],
            now,
        );
        let running = ("Running workflow: greet".into(), Some("0/1 agents".into()));
        assert_eq!(workflow_view(&thread), running);
        thread.apply(turn_done(), now);
        assert!(!thread.is_running(), "the turn ended");
        assert_eq!(workflow_view(&thread), running, "and the run goes on");
        assert!(thread.is_working(now) && thread.has_running_workflow());
        let mark = thread.change_mark();
        tell(
            &mut thread,
            &[
                progress("w1", json!([phase(1, "Greet"), agent("one", 1, "done")])),
                ended("w1", "completed"),
            ],
            now + Duration::from_secs(3),
        );
        assert_eq!(
            workflow_view(&thread),
            ("Ran workflow: greet".into(), Some("1 agent · 3s".into()))
        );
        assert!(!thread.has_running_workflow());
        assert_eq!(
            thread.changed_since(mark),
            Changed::Entries(vec![1]),
            "the block is drawn again"
        );

        let mut thread = Thread::new();
        thread.push_user("greet me", Vec::new(), now);
        tell(&mut thread, &launched("w1", "greet"), now);
        let copy = thread.copy_before(None);
        assert_eq!(workflow_view(&copy).0, "Stopped workflow: greet");
        assert!(!copy.is_working(now));
        thread.apply(turn_done(), now);
        let ended = now + Duration::from_secs(2);
        thread.process_exited(None, ended);
        assert_eq!(
            workflow_view(&thread),
            ("Stopped workflow: greet".into(), Some("2s".into()))
        );
        assert!(!thread.is_working(ended));
    }

    /// An agent of a workflow asks after the turn that started the workflow ended, and its question
    /// waits through the end of another turn; it goes with the workflow.
    #[test]
    fn a_workflows_agent_asks_past_the_turn() {
        use crate::fake::workflow::{ended, launched};
        let now = Instant::now();
        let mut thread = Thread::new();
        let ask = |id: &str, agent: &str| {
            parse(&format!(
                r#"{{"type":"control_request","request_id":"{id}","request":{{"subtype":"can_use_tool","tool_name":"Bash","input":{{"command":"cargo test"}},"tool_use_id":"b1"{agent}}}}}"#
            ))
            .unwrap()
        };
        thread.push_user("greet me", Vec::new(), now);
        tell(&mut thread, &launched("w1", "greet"), now);
        thread.apply(ask("own", ""), now);
        thread.apply(ask("agents", r#","agent_id":"a1""#), now);
        thread.apply(turn_done(), now);
        let waiting: Vec<_> = thread
            .pending_permissions()
            .iter()
            .map(|pending| pending.request_id.as_str())
            .collect();
        assert_eq!(waiting, ["agents"], "the turn's own question went with it");
        tell(&mut thread, &[ended("w1", "stopped")], now);
        assert!(thread.pending_permissions().is_empty());
    }

    /// The chat's turns and workflows against a plain model, over whatever Claude Code may
    /// say and the person may do between.
    #[test]
    fn random_workflows_follow_a_model() {
        use crate::fake::workflow::{self, ended, launched, own_turn_result, progress};
        use crate::workflow::{WorkflowAgentState, WorkflowState};
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Turn {
            None,
            Person,
            /// Claude Code's own, and whether it said something.
            Own(bool),
        }
        glint_platform::seeds::run("glint-agent", "random_workflows", 200, |rng| {
            let mut now = Instant::now();
            let mut thread = Thread::new();
            let (mut turn, mut stopping) = (Turn::None, false);
            let mut running: Vec<String> = Vec::new();
            let mut done: Vec<(String, WorkflowState)> = Vec::new();
            let (mut told_after, mut goes_on): (bool, Option<Instant>) = (false, None);
            let (mut ends, mut next) = (0, 0);
            for _ in 0..80 {
                next += 1;
                // What only a turn says begins one of Claude Code's own when none runs.
                let begin =
                    |turn: &mut Turn, goes_on: &mut Option<Instant>, stopping: &mut bool| {
                        if *turn == Turn::None {
                            (*turn, *goes_on, *stopping) = (Turn::Own(false), None, false);
                        }
                    };
                let step = rng.below(12);
                match step {
                    0 | 1 => {
                        thread.push_user("go on", Vec::new(), now);
                        if turn == Turn::None {
                            (goes_on, stopping) = (None, false);
                        }
                        if matches!(turn, Turn::None | Turn::Own(false)) {
                            turn = Turn::Person;
                        }
                    }
                    2 => {
                        let init = r#"{"type":"system","subtype":"init","session_id":"s"}"#;
                        thread.wake(&parse(init).unwrap(), now);
                        begin(&mut turn, &mut goes_on, &mut stopping);
                    }
                    3 | 4 => {
                        let tool = format!("w{next}");
                        tell(&mut thread, &launched(&tool, "greet"), now);
                        begin(&mut turn, &mut goes_on, &mut stopping);
                        if turn == Turn::Own(false) {
                            turn = Turn::Own(true);
                        }
                        running.push(tool);
                    }
                    // Of a run that goes, one that ended, or one never heard of.
                    5 => {
                        let tool = format!("w{}", rng.below(next + 1));
                        let agents = serde_json::json!([workflow::agent("a", 1, "start")]);
                        tell(&mut thread, &[progress(&tool, agents)], now);
                    }
                    6 | 7 => {
                        let tool = match rng.pick(&running) {
                            Some(tool) if rng.chance(90) => tool.clone(),
                            _ => format!("w{}", rng.below(next + 1)),
                        };
                        let status = *rng.pick(&["completed", "failed", "stopped"]).unwrap();
                        tell(&mut thread, &[ended(&tool, status)], now);
                        if let Some(at) = running.iter().position(|run| *run == tool) {
                            running.remove(at);
                            done.push((tool, WorkflowState::from_status(status)));
                            if status != "stopped" {
                                if turn == Turn::None {
                                    goes_on = Some(now + GOES_ON_WITHIN);
                                } else {
                                    told_after = true;
                                }
                            }
                        }
                    }
                    8 | 9 if turn != Turn::None => {
                        let notification = rng.chance(50);
                        if notification {
                            tell(&mut thread, &[own_turn_result()], now);
                        } else {
                            thread.apply(turn_done(), now);
                        }
                        match turn {
                            // Not the answer to the person's message.
                            Turn::Person if notification && !stopping => told_after = false,
                            Turn::Own(false) if notification && !stopping => {
                                (turn, told_after) = (Turn::None, false);
                            }
                            _ => {
                                ends += 1;
                                turn = Turn::None;
                                if std::mem::take(&mut told_after) && !stopping {
                                    goes_on = Some(now + GOES_ON_WITHIN);
                                }
                                stopping = false;
                            }
                        }
                    }
                    10 if turn != Turn::None => {
                        thread.interrupt_requested();
                        stopping = true;
                    }
                    11 if rng.chance(20) => {
                        thread.process_exited(None, now);
                        (turn, stopping, told_after, goes_on) = (Turn::None, false, false, None);
                        let gone = running.drain(..);
                        done.extend(gone.map(|run| (run, WorkflowState::Stopped)));
                    }
                    _ => now += Duration::from_secs(2),
                }
                assert_eq!(thread.is_running(), turn != Turn::None, "step {step}");
                let goes: Vec<_> = thread
                    .running_workflows()
                    .map(|(tool, _)| tool.tool_use_id.clone())
                    .collect();
                assert_eq!(goes, running);
                assert_eq!(
                    thread.is_working(now),
                    turn != Turn::None
                        || !running.is_empty()
                        || goes_on.is_some_and(|until| now < until),
                    "step {step}"
                );
                let shown = thread.entries().iter();
                let shown = shown.filter(|entry| matches!(entry.kind, EntryKind::TurnEnd(_)));
                assert_eq!(shown.count(), ends, "step {step}");
                for (tool, state) in &done {
                    let run = thread.tool(tool).unwrap().workflow.as_ref().unwrap();
                    assert_eq!(run.state, *state);
                    let mut agents = run.progress.agents.iter();
                    assert!(agents.all(|agent| agent.state != WorkflowAgentState::Running));
                }
            }
        });
    }

    fn parse_step(step: &crate::fake::Step) -> Incoming {
        let crate::fake::Step::Say(line) = step else {
            panic!("not a line: {step:?}");
        };
        parse(line).unwrap()
    }

    fn turn_done() -> Incoming {
        parse(r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5,"total_cost_usd":0.01}"#)
            .unwrap()
    }

    /// Once a workflow has ended Claude Code goes on in a turn of its own, which the chat runs and
    /// prices. The end of such a turn leaves a message of the person's that it did not take in; one
    /// that took it in ends the message's turn too.
    #[test]
    fn a_turn_the_cli_starts_itself_runs() {
        use crate::fake::workflow::{ended, launched, own_turn, own_turn_result};
        let now = Instant::now();
        let line = |line: &str| parse(line).expect("a line");
        let mut thread = Thread::new();
        thread.push_user("greet me", Vec::new(), now);
        tell(&mut thread, &launched("w1", "greet"), now);
        thread.apply(turn_done(), now);
        tell(&mut thread, &[ended("w1", "completed")], now);
        assert!(!thread.is_running());
        assert!(thread.is_working(now), "Claude Code is about to go on");
        let later = now + Duration::from_secs(60);
        assert!(!thread.is_working(later), "it did not");
        tell(&mut thread, &own_turn("s1", "All greeted."), now);
        assert!(thread.is_running());
        tell(&mut thread, &[own_turn_result()], now);
        assert!(!thread.is_running() && !thread.is_working(now));
        let Some(EntryKind::TurnEnd(end)) = thread.entries().last().map(|e| &e.kind) else {
            panic!("no turn end");
        };
        assert!((end.cost_usd.unwrap() - 0.01).abs() < 1e-9, "its own price");
        // A background agent's words are not the chat's turn.
        thread.wake(&line(r#"{"type":"assistant","parent_tool_use_id":"b1","message":{"id":"c","content":[{"type":"text","text":"reading"}]}}"#), now);
        assert!(!thread.is_running());

        // A message shown first and sent a moment later (it waits for the worktree's snapshot):
        // Claude Code's own turn, which says nothing, begins before it is shown or after.
        let init = || line(r#"{"type":"system","subtype":"init","session_id":"s1"}"#);
        for early in [true, false] {
            if early {
                thread.wake(&init(), now);
            }
            let shown = thread.show_user("and on", Vec::new());
            if !early {
                thread.wake(&init(), now);
            }
            thread.begin_shown_turn(shown, now);
            assert!(thread.starts_turn(shown));
            let entries = thread.entries().len();
            tell(&mut thread, &[own_turn_result()], now);
            assert!(thread.is_running(), "not answered yet, early: {early}");
            assert_eq!(thread.entries().len(), entries, "no end of a turn");
            thread.apply(turn_done(), now);
            assert!(!thread.is_running());
        }
        thread.push_user("go on", Vec::new(), now);
        thread.apply(line(r#"{"type":"result","subtype":"success","is_error":false,"origin":{"kind":"task-notification"},"user_message_uuids":["m1"]}"#), now);
        assert!(!thread.is_running(), "it took the message in");

        // A Claude Code found on another machine is in a turn that nobody here began.
        for result in [parse_step(&own_turn_result()), turn_done()] {
            let mut thread = Thread::new();
            thread.take_up_turn(now);
            tell(&mut thread, &own_turn("s1", "All greeted."), now);
            assert!(thread.is_running());
            thread.apply(result, now);
            assert!(!thread.is_running() && !thread.is_working(now));
        }
    }
}
