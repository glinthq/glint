//! Going back in a chat and forking it.
//!
//! - **The actions.** Each of the person's messages offers Copy, Edit, Rewind and Fork
//!   under its bubble, on hover; a turn's last line offers Fork. An action that cannot be
//!   taken now is drawn dimmed, and says why on hover ([`MessageAction`],
//!   [`ActionState`]).
//! - **Going back** (Edit, Rewind). The chat goes on from just before the message, in a
//!   new session of its agent made from the old one up to there; the old session stays as
//!   it was. When the files changed since the message, a card asks first, as Claude Code's
//!   CLI does: put the files back as well, or only the conversation, or nothing
//!   ([`RewindCard`]). A worktree chat puts them back from Glint's own snapshot of the
//!   worktree, taken as each message went; a chat in the project's folder asks Claude
//!   Code to put back what its tools changed (other agents' changes there are not put
//!   back, and the card says so). Rewind puts the message's text in the field; Edit turns
//!   the bubble into a field and sends the new text.
//! - **Fork.** A new chat with the conversation up to the end of a turn, which the host
//!   opens beside this one ([`AgentEvent::Forked`]); it works in the same folder, and its
//!   first line names the chat it came from.
//!
//! Where an agent's new session starts, and going back or forking a session, is
//! [`glint_agent::Session`]'s; the snapshots are [`glint_agent::checkpoint`]'s.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use glint_agent::checkpoint::{self, CheckpointError};
use glint_agent::history::SessionSummary;
use glint_agent::skills;
use glint_agent::tools::{self as agent_tools, ToolKind};
use glint_agent::{
    Agent, Attachment, Entry, EntryId, EntryKind, FilesAnswer, FindError, ForkPoint, Found,
    Session, ToolStatus, WhyNot,
};
use glint_kit::attachment::AttachmentGroup;
use glint_kit::button::{Button, ButtonSize};
use glint_kit::link::Link;
use glint_kit::textarea::Textarea;
use glint_kit::tooltip::TooltipTrigger as _;
use glint_l10n::Locale;
use glint_project::git::GitOptions;
use glint_ui::{Card, IconName, icon};
use gpui_kit::base::input::{self as kit_input, TextareaState};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, ClipboardItem, Context, ElementId, Entity,
    EntityId, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Subscription, Task, Window, div, prelude::FluentBuilder as _, px,
};
use serde_json::{Value, json};

use super::{AgentEvent, AgentView, WorktreeInfo, fill};

/// How long finding out what changed may take before the card says it is looking: most
/// going back asks nothing, and a card that comes and goes in a blink is noise.
const BUSY_AFTER: Duration = Duration::from_millis(400);

/// How long Copy shows that it copied.
pub(super) const COPIED_FOR: Duration = Duration::from_millis(1500);

/// How many of the changed files the card names; the rest it counts.
const CARD_FILES: usize = 8;

/// How tall the row of a message's actions is (the kit's extra-small buttons).
pub(super) const ACTIONS_HEIGHT: f32 = 20.;

/// What the person can do with one of their messages (its buttons, on hover), or with a
/// turn (Fork, on the turn's last line).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageAction {
    /// Copy the message's text.
    Copy,
    /// Edit the message in place, then go back to just before it and send the new text.
    Edit,
    /// Go back to just before the message: its text waits in the field.
    Rewind,
    /// A new chat with the conversation up to the end of the turn.
    Fork,
}

/// Whether an action can be taken now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActionState {
    /// It can.
    Ready,
    /// It cannot: drawn dimmed, saying why on hover.
    Dimmed(String),
}

/// The card's answers: Claude Code's three, as its CLI asks them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreChoice {
    /// Put the files back as they were when the message went, and go back.
    CodeAndConversation,
    /// Go back; the files stay as they are.
    ConversationOnly,
    /// Neither.
    Cancel,
}

impl RestoreChoice {
    /// The button's words.
    pub fn label(self, locale: Locale) -> &'static str {
        match self {
            RestoreChoice::CodeAndConversation => {
                glint_l10n::tr!(locale, "Restore Code and Conversation")
            }
            RestoreChoice::ConversationOnly => {
                glint_l10n::tr!(locale, "Restore Conversation Only")
            }
            RestoreChoice::Cancel => glint_l10n::tr!(locale, "Cancel"),
        }
    }

    /// The end of the button's selector (`agent-rewind-card-code`).
    fn name(self) -> &'static str {
        match self {
            RestoreChoice::CodeAndConversation => "code",
            RestoreChoice::ConversationOnly => "conversation",
            RestoreChoice::Cancel => "cancel",
        }
    }
}

/// The card that asks what to restore, as it is drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RewindCard {
    /// What it says: how many files changed, or why they are not put back.
    pub title: String,
    /// The files, relative to the chat's folder, `/` between folders.
    pub files: Vec<String>,
    /// Its buttons, in order.
    pub choices: Vec<RestoreChoice>,
    /// Glint is finding out what changed, or putting the files back: the card waits.
    pub busy: bool,
    /// A line under the files: what going back leaves as it is (in the project's folder,
    /// what the agent's commands changed).
    pub note: Option<String>,
}

/// A chat forked from this one, for the host to open beside it ([`AgentEvent::Forked`],
/// [`AgentView::adopt_fork`]).
pub struct Fork {
    session: Session,
    title: String,
    from: ForkedFrom,
    worktree: Option<WorktreeInfo>,
}

impl Fork {
    /// Its agent: the chat's.
    pub fn agent(&self) -> Agent {
        self.session.agent()
    }

    /// The chat it came from.
    pub fn from(&self) -> &ForkedFrom {
        &self.from
    }

    /// The worktree it shares with that chat: a fork works in the same folder.
    pub fn worktree(&self) -> Option<&WorktreeInfo> {
        self.worktree.as_ref()
    }
}

/// The chat a fork came from: the fork's first line names it, and its link brings it to
/// the front.
#[derive(Clone, Debug, PartialEq)]
pub struct ForkedFrom {
    /// Its title when the fork was made.
    pub title: String,
    /// The chat (its entity), while this chat knows it: a fork opened again from its
    /// session knows the chat it came from by its session only.
    pub chat: Option<EntityId>,
    /// Its session as Past Chats lists it, if it had one: what reopens it once it is
    /// closed.
    pub session: Option<SessionSummary>,
}

/// What a chat knows about going back and forking.
#[derive(Default)]
pub(super) struct ChatRewind {
    /// The message being edited in place.
    editing: Option<Editing>,
    /// A going back under way.
    going: Option<Going>,
    /// Messages of a worktree chat shown and waiting for the snapshot of the files that
    /// is taken before they go.
    snapshot: Option<Snapshotting>,
    /// The chat this one was forked from.
    forked_from: Option<ForkedFrom>,
    /// A fork made, until the host takes it.
    fork: Option<Fork>,
    /// A fork being made: its point is being found.
    forking: Option<Task<()>>,
    /// The message Copy copied a moment ago.
    copied: Option<EntryId>,
    _copied_timer: Option<Task<()>>,
    /// Text that goes back in the field at the next frame (the field needs the window).
    field_back: Option<String>,
    /// What a restart kept, until the conversation is read back.
    restoring: Option<Restoring>,
    /// The session and the title this fork was kept with (in the forks file).
    kept_as: Option<(String, String)>,
}

/// The field a message is edited in, in the window it was opened in.
struct Editing {
    entry: EntryId,
    window: AnyWindowHandle,
    input: Entity<TextareaState>,
}

/// A going back under way: where the new session starts is being found, and what changed
/// in the files; then the card may ask, and the files may be put back.
struct Going {
    /// The message gone back to.
    entry: EntryId,
    after: After,
    /// Where the new session starts, once found.
    found: Option<Result<Found, FindError>>,
    /// What changed in the files since the message, once known.
    code: Option<Code>,
    stage: Stage,
    started: Instant,
    /// In the project's folder, the agent ran commands after the message: what they changed
    /// is not put back, and the card says so (the owner's choice, 2026-12-14).
    commands: bool,
    /// The title of another chat that runs a turn in this chat's worktree (a fork shares it), while
    /// the card offers to put the files back: that would undo its work.
    working_beside: Option<String>,
    _tasks: Vec<Task<()>>,
    /// The other chats in the worktree, watched while the card asks.
    _watching: Vec<Subscription>,
}

/// What follows the going back.
enum After {
    /// The message's text waits in the field (Rewind).
    Field,
    /// This text is sent (Edit).
    Send(String),
}

/// What changed in the files since the message.
#[derive(Clone)]
enum Code {
    Unchanged,
    /// These files changed, and can be put back.
    Changed {
        files: Vec<String>,
        restore: Restore,
    },
    /// Files may have changed, and are not put back: why, and those the agent's steps
    /// name.
    NotRestored {
        why: NotRestored,
        files: Vec<String>,
    },
}

impl Code {
    fn files(&self) -> Vec<String> {
        match self {
            Code::Unchanged => Vec::new(),
            Code::Changed { files, .. } | Code::NotRestored { files, .. } => files.clone(),
        }
    }
}

/// How the files are put back.
#[derive(Clone)]
enum Restore {
    /// From Glint's snapshot `key` of the worktree `folder` is in.
    Snapshot {
        folder: PathBuf,
        key: String,
        git: GitOptions,
    },
    /// Claude Code puts back what its tools changed.
    Claude,
}

/// Why the files are not put back.
#[derive(Clone)]
enum NotRestored {
    /// Glint kept no snapshot of the worktree when the message went.
    NoSnapshot,
    /// The snapshot could not be compared with the files: git's words.
    Unreadable(String),
    /// Claude Code cannot put its files back: its words.
    Claude(String),
    /// An agent whose changes in the project's folder Glint does not put back.
    Agent(&'static str),
    /// In the project's folder, only commands of the agent's changed files after the
    /// message: what they changed is not put back.
    Commands,
}

impl NotRestored {
    fn text(&self, locale: Locale) -> String {
        match self {
            NotRestored::NoSnapshot => glint_l10n::tr!(
                locale,
                "Glint kept no snapshot of the files at this message: they are not restored"
            )
            .to_owned(),
            NotRestored::Unreadable(error) => glint_l10n::tr!(
                locale,
                "Could not compare the files with this message's snapshot: {error}",
                error = error
            ),
            NotRestored::Claude(why) if why.trim().is_empty() => {
                glint_l10n::tr!(locale, "Claude Code cannot restore the files here").to_owned()
            }
            NotRestored::Claude(why) => glint_l10n::tr!(
                locale,
                "Claude Code cannot restore the files: {why}",
                why = why
            ),
            NotRestored::Agent(agent) => glint_l10n::tr!(
                locale,
                "{agent}'s changes in this folder are not restored: undo them in Git",
                agent = agent
            ),
            NotRestored::Commands => commands_text(locale),
        }
    }
}

/// What going back in the project's folder leaves of what the agent's commands changed.
fn commands_text(locale: Locale) -> String {
    glint_l10n::tr!(
        locale,
        "Changes made by commands are not restored: undo them in Git"
    )
    .to_owned()
}

/// Where a going back is.
#[derive(Clone)]
enum Stage {
    /// Finding where the new session starts, and what changed.
    Checking,
    /// The card asks.
    Asking,
    /// The files are being put back.
    Restoring,
    /// They could not be: why.
    Failed(String),
}

/// Messages shown and waiting for a snapshot of the worktree before they go.
struct Snapshotting {
    messages: Vec<Waiting>,
    /// Read the project's servers again as they go, as a message sent at once does.
    reread: bool,
    _task: Task<()>,
}

/// A message shown in the thread that has not gone yet.
pub(super) struct Waiting {
    pub(super) shown: EntryId,
    pub(super) text: String,
    pub(super) attachments: Vec<Attachment>,
}

/// How git runs for the snapshots of a chat's worktree: as for its other git work.
/// [`GitOptions::program_path`] may wait for the login shell: call it off the UI thread.
pub(super) fn checkpoint_git(options: &GitOptions) -> checkpoint::Git {
    let mut env = Vec::new();
    if let Some(path) = options.program_path() {
        env.push(("PATH".into(), path));
    }
    // After `PATH`, so a `PATH` there wins, as for the chat's other git work.
    env.extend(options.env.iter().cloned());
    checkpoint::Git {
        program: options.git_binary.clone(),
        env,
        untrusted: options.untrusted,
    }
}

/// Whether worktree chats keep a snapshot before each message (`glint.agent.worktreeSnapshots`,
/// which the app sets): on unless set.
struct Snapshots(bool);

impl gpui_kit::Global for Snapshots {}

/// Turns the snapshots of worktree chats on or off (`glint.agent.worktreeSnapshots`). Off,
/// messages go at once and going back puts back the conversation only; a snapshot under way
/// still holds the messages behind it.
pub fn set_worktree_snapshots(on: bool, cx: &mut App) {
    cx.set_global(Snapshots(on));
}

/// Whether worktree chats keep a snapshot before each message.
fn snapshots_on(cx: &App) -> bool {
    cx.try_global::<Snapshots>()
        .is_none_or(|snapshots| snapshots.0)
}

// ----- forks kept with their sessions -----

/// What Glint keeps of a fork once it has a session of its own, so that opened again (from
/// Past Chats, after a restart) it is still a fork: its title and the chat it came from.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct KeptFork {
    /// The fork's agent and session.
    agent: String,
    session: String,
    /// Its title: "<title> (fork)".
    title: String,
    /// The chat it came from: its title, and its session when it had one.
    from_title: String,
    from: Option<KeptSession>,
}

/// A session as Past Chats lists it, as far as reopening it needs.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct KeptSession {
    id: String,
    title: String,
    path: PathBuf,
    agent: String,
    folder: PathBuf,
    branch: Option<String>,
    /// When it last changed, in seconds since 1970 (the order Past Chats lists it in).
    #[serde(default)]
    modified: u64,
    /// The profile it ran with; `None`: its agent's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<String>,
    /// The name of the other machine it works on; `path` is Glint's own record of it then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    machine: Option<String>,
}

impl KeptSession {
    pub(super) fn of(summary: &SessionSummary) -> Self {
        Self {
            id: summary.id.clone(),
            title: summary.title.clone(),
            path: summary.path.clone(),
            agent: summary.agent.as_str().to_string(),
            folder: summary.folder.clone(),
            branch: summary.branch.clone(),
            modified: summary
                .modified
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_secs()),
            profile: summary.profile.clone(),
            machine: summary.machine.clone(),
        }
    }

    /// Its session.
    #[cfg(test)]
    pub(super) fn id(&self) -> &str {
        &self.id
    }

    /// Its transcript; empty for an agent that keeps its chats itself.
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    /// Whether it is `agent`'s session `id`.
    pub(super) fn is(&self, agent: Agent, id: &str) -> bool {
        self.id == id && self.agent == agent.as_str()
    }

    /// Its chat goes on in the session `id`, whose transcript is beside its own.
    pub(super) fn went_on(&mut self, id: &str) {
        self.id = id.to_string();
        if !self.path.as_os_str().is_empty() {
            self.path.set_file_name(format!("{id}.jsonl"));
        }
    }

    /// The session again, while Glint knows its agent.
    pub(super) fn summary(&self, cx: &App) -> Option<SessionSummary> {
        Some(SessionSummary {
            id: self.id.clone(),
            title: self.title.clone(),
            modified: std::time::UNIX_EPOCH + Duration::from_secs(self.modified),
            path: self.path.clone(),
            agent: glint_tools::agents::find(&self.agent, cx)?,
            folder: self.folder.clone(),
            branch: self.branch.clone(),
            profile: self.profile.clone(),
            machine: self.machine.clone(),
        })
    }
}

/// A session as a tab keeps it, as far as reopening it needs (a continued chat's origin keeps it as
/// a fork's does).
pub(super) fn kept_session(summary: &SessionSummary) -> Value {
    serde_json::to_value(KeptSession::of(summary)).unwrap_or(Value::Null)
}

/// The session [`kept_session`] kept, while Glint knows its agent.
pub(super) fn read_kept_session(kept: &Value, cx: &App) -> Option<SessionSummary> {
    serde_json::from_value::<KeptSession>(kept.clone())
        .ok()?
        .summary(cx)
}

/// The messages a chat that went back keeps: by their names, where they had them, else by
/// their count.
pub(super) struct Kept {
    count: usize,
    names: Vec<String>,
}

/// What a chat read back after a restart takes back of going back and forking once its
/// conversation comes: where its next session starts, and the chat it was forked from.
pub(super) struct Restoring {
    /// The session read back.
    session: String,
    /// It went back, or is a fork that sent nothing yet: its next session starts at `at` of
    /// that session, and it keeps the conversation before its message number `kept`.
    point: Option<(Option<String>, Kept)>,
    from: Option<ForkedFrom>,
}

/// The forks kept (in `<data dir>/forks.json` once the app names it; in memory in tests).
#[derive(Default)]
struct Forks {
    file: Option<PathBuf>,
    kept: Vec<KeptFork>,
    /// The last write of the file: each waits for the one before, so the newest list is
    /// the one written and two writes never share the file being written.
    writing: Option<Task<()>>,
}

impl gpui_kit::Global for Forks {}

/// Keeps forks in `file` (`<data dir>/forks.json`) from now on, reading what it holds: the
/// app names it as it starts. With none, they are kept in memory only.
pub fn keep_forks_in(file: Option<PathBuf>, cx: &mut App) {
    let kept = file
        .as_ref()
        .and_then(|file| std::fs::read(file).ok())
        .and_then(|bytes| serde_json::from_slice::<Vec<KeptFork>>(&bytes).ok())
        .unwrap_or_default();
    cx.set_global(Forks {
        file,
        kept,
        writing: None,
    });
}

/// The fork kept for `agent`'s session `session`.
fn kept_fork(agent: Agent, session: &str, cx: &App) -> Option<KeptFork> {
    cx.try_global::<Forks>()?
        .kept
        .iter()
        .find(|fork| fork.agent == agent.as_str() && fork.session == session)
        .cloned()
}

/// The first message of `thread` (read back) that a chat which went back no longer has:
/// the one after the last kept message it finds by name, else by count.
fn first_not_kept(thread: &glint_agent::Thread, kept: &Kept) -> Option<EntryId> {
    let messages: Vec<EntryId> = thread
        .entries()
        .iter()
        .filter(|entry| matches!(entry.kind, EntryKind::User { .. }))
        .map(|entry| entry.id)
        .collect();
    let last_named = messages.iter().rposition(|entry| {
        thread
            .message_uuid(*entry)
            .is_some_and(|name| kept.names.iter().any(|kept| kept == name))
    });
    let keep = match last_named {
        Some(index) => index + 1,
        None => kept.count,
    };
    messages.get(keep).copied()
}

/// Keeps `fork`, in place of what was kept for its session, and writes the file.
fn keep_fork(fork: KeptFork, cx: &mut App) {
    if !cx.has_global::<Forks>() {
        cx.set_global(Forks::default());
    }
    let forks = cx.global_mut::<Forks>();
    forks
        .kept
        .retain(|kept| !(kept.agent == fork.agent && kept.session == fork.session));
    forks.kept.push(fork);
    let (Some(file), Ok(bytes)) = (forks.file.clone(), serde_json::to_vec_pretty(&forks.kept))
    else {
        return;
    };
    let before = forks.writing.take();
    let writing = cx.background_spawn(async move {
        if let Some(before) = before {
            before.await;
        }
        let written = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| {
                // Written beside and renamed, so a crash mid-write leaves the old file whole.
                let temporary = file.with_extension("json.tmp");
                std::fs::write(&temporary, &bytes).and_then(|()| std::fs::rename(&temporary, &file))
            });
        if let Err(error) = written {
            log::warn!("agent chat: the forks are not kept: {error}");
        }
    });
    cx.global_mut::<Forks>().writing = Some(writing);
}

/// `path` as the card names it: relative to `folder` when it is in it, `/` between
/// folders on every system.
fn shown_path(path: &Path, folder: &Path) -> String {
    let relative = path.strip_prefix(folder).unwrap_or(path);
    relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// Why an action cannot be taken, in words.
fn why_text(why: WhyNot, action: MessageAction, agent: Agent, locale: Locale) -> String {
    match why {
        WhyNot::Running => glint_l10n::tr!(locale, "Stop the agent first").to_owned(),
        WhyNot::WorkflowRuns => glint_l10n::tr!(locale, "Stop the workflow first").to_owned(),
        WhyNot::TurnRunning => glint_l10n::tr!(locale, "Wait for this turn to end").to_owned(),
        WhyNot::SentDuringTurn => glint_l10n::tr!(
            locale,
            "Sent while the agent was working: go back to the message that started its turn"
        )
        .to_owned(),
        WhyNot::Compacted => glint_l10n::tr!(
            locale,
            "The conversation was compacted after this: the agent no longer has it"
        )
        .to_owned(),
        WhyNot::NoPoint if action == MessageAction::Fork => glint_l10n::tr!(
            locale,
            "{agent} gives no point to fork from here",
            agent = agent.product()
        ),
        WhyNot::NoPoint => glint_l10n::tr!(
            locale,
            "{agent} gives no point to go back to here",
            agent = agent.product()
        ),
        WhyNot::NotReopened if action == MessageAction::Fork => glint_l10n::tr!(
            locale,
            "{agent} cannot open a chat again to fork it",
            agent = agent.product()
        ),
        WhyNot::NotReopened => glint_l10n::tr!(
            locale,
            "{agent} cannot open a chat again to go back in it",
            agent = agent.product()
        ),
        WhyNot::NotAMessage => glint_l10n::tr!(locale, "Not a message of yours").to_owned(),
        WhyNot::OtherMachine => {
            glint_l10n::tr!(locale, "Not in a chat that works on another machine").to_owned()
        }
    }
}

impl AgentView {
    // ----- what each message offers -----

    /// What `action` offers now on the entry `entry`: a message of the person's (Fork
    /// also on a reply or a turn's end). Copy always can; the others not while a turn
    /// runs, nor where the agent gives no point to start a session from, and they say why
    /// (in English; the buttons say it in the interface's language).
    pub fn message_action(&self, entry: EntryId, action: MessageAction) -> ActionState {
        self.message_action_in(entry, action, Locale::En)
    }

    fn message_action_in(
        &self,
        entry: EntryId,
        action: MessageAction,
        locale: Locale,
    ) -> ActionState {
        if action == MessageAction::Copy {
            return ActionState::Ready;
        }
        // A chat whose worktree is gone is there to read: its agent would work nowhere.
        if let Some(ended) = self.worktree_ended() {
            return ActionState::Dimmed(ended.text());
        }
        if self.rewind.going.is_some() {
            return ActionState::Dimmed(
                glint_l10n::tr!(locale, "Wait for the chat to go back").to_owned(),
            );
        }
        // A message shown that has not gone yet: the agent has nothing of it.
        if self.messages_wait() {
            return ActionState::Dimmed(
                glint_l10n::tr!(locale, "Wait for the message to be sent").to_owned(),
            );
        }
        // What Glint wrote is no words of the person's to change.
        if action != MessageAction::Fork && self.is_results(entry) {
            return ActionState::Dimmed(
                glint_l10n::tr!(locale, "Not a message of yours").to_owned(),
            );
        }
        let why = match action {
            MessageAction::Copy => None,
            MessageAction::Edit | MessageAction::Rewind => self.session.why_not_back(entry),
            MessageAction::Fork => self.session.why_not_fork(entry),
        };
        match why {
            None => ActionState::Ready,
            Some(why) => ActionState::Dimmed(why_text(why, action, self.session.agent(), locale)),
        }
    }

    /// What the person's message `entry` says.
    fn message_text(&self, entry: EntryId) -> Option<String> {
        self.session
            .thread()
            .entries()
            .iter()
            .find(|e| e.id == entry)
            .and_then(|e| match &e.kind {
                // Without what Glint put around another chat's words.
                EntryKind::User { text, .. } => Some(
                    glint_agent::children::letters::said(text)
                        .map_or_else(|| text.clone(), |said| said.into_owned()),
                ),
                _ => None,
            })
    }

    /// Copies the message `entry`'s text; its Copy shows a check for a moment.
    pub fn copy_message(&mut self, entry: EntryId, cx: &mut Context<Self>) {
        let Some(text) = self.message_text(entry) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.rewind.copied = Some(entry);
        self.rewind._copied_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            this.update(cx, |this, cx| {
                this.rewind.copied = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// A message's button was pressed.
    fn message_button(
        &mut self,
        entry: EntryId,
        action: MessageAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.used_in(window);
        match action {
            MessageAction::Copy => self.copy_message(entry, cx),
            MessageAction::Edit => self.edit_message(entry, window, cx),
            MessageAction::Rewind => self.rewind_to(entry, cx),
            MessageAction::Fork => self.fork_from(entry, cx),
        }
    }

    // ----- editing a message -----

    /// Turns the bubble of the message `entry` into a field holding its text, with the
    /// keyboard (Edit): Enter goes back to just before the message and sends the field's
    /// text, Shift+Enter breaks the line, Esc leaves everything as it was.
    pub fn edit_message(&mut self, entry: EntryId, window: &mut Window, cx: &mut Context<Self>) {
        if self.message_action(entry, MessageAction::Edit) != ActionState::Ready {
            return;
        }
        let Some(text) = self.message_text(entry) else {
            return;
        };
        self.used_in(window);
        let input = cx.new(|cx| {
            let mut input = TextareaState::new(window, cx).auto_grow(1, 10);
            fill(&mut input, &text, window, cx);
            input
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        self.rewind.editing = Some(Editing {
            entry,
            window: window.window_handle(),
            input,
        });
        self.remeasure(cx);
    }

    /// The message being edited.
    pub fn editing(&self) -> Option<EntryId> {
        self.rewind.editing.as_ref().map(|editing| editing.entry)
    }

    /// What the field of the message being edited holds.
    pub fn edit_text(&self, cx: &App) -> Option<String> {
        let editing = self.rewind.editing.as_ref()?;
        Some(editing.input.read(cx).value().to_string())
    }

    /// Closes the field the message is edited in: nothing changes (Esc, Cancel). A going
    /// back its Enter started stops too, unless the files are being put back.
    pub fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rewind.editing.take().is_none() {
            return;
        }
        let edit_going = self.rewind.going.as_ref().is_some_and(|going| {
            matches!(going.after, After::Send(_)) && !matches!(going.stage, Stage::Restoring)
        });
        if edit_going {
            self.rewind.going = None;
        }
        self.remeasure(cx);
        self.focus_prompt(window, cx);
    }

    /// Goes back to just before the message being edited and sends the field's text
    /// (Enter, Send), asking about the files first when they changed since.
    pub fn send_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = &self.rewind.editing else {
            return;
        };
        let text = editing.input.read(cx).value().trim().to_string();
        let entry = editing.entry;
        // An empty message would only go back: Rewind does that.
        if text.is_empty() {
            return;
        }
        self.used_in(window);
        self.start_going_back(entry, After::Send(text), cx);
    }

    // ----- going back -----

    /// Goes back to just before the message `entry` (Rewind): the chat goes on from there
    /// in a new session of its agent, and the message's text, attachments included, waits
    /// in the field. When the files changed since, the card asks first
    /// ([`rewind_card`](Self::rewind_card)).
    pub fn rewind_to(&mut self, entry: EntryId, cx: &mut Context<Self>) {
        self.start_going_back(entry, After::Field, cx);
    }

    /// Whether a going back is under way: what changed is being found, the card asks, or
    /// the files are being put back.
    pub fn going_back(&self) -> bool {
        self.rewind.going.is_some()
    }

    /// The card that asks what to restore, while a going back is under way (in English;
    /// the card is drawn in the interface's language).
    pub fn rewind_card(&self) -> Option<RewindCard> {
        self.rewind_card_in(Locale::En)
    }

    fn rewind_card_in(&self, locale: Locale) -> Option<RewindCard> {
        use RestoreChoice::*;
        let going = self.rewind.going.as_ref()?;
        let files = going.code.as_ref().map(Code::files).unwrap_or_default();
        // In the project's folder, what the agent's commands changed stays as it is whatever the
        // person picks: the card says so under the files it does put back.
        let note = going.commands.then(|| commands_text(locale));
        let card = match (&going.stage, &going.code) {
            (Stage::Checking, _) => RewindCard {
                title: glint_l10n::tr!(locale, "Checking what changed since this message…")
                    .to_owned(),
                files: Vec::new(),
                choices: vec![Cancel],
                busy: true,
                note: None,
            },
            (Stage::Asking, Some(Code::Changed { files, .. })) => match &going.working_beside {
                // Putting the files back would undo what the other chat is doing.
                Some(chat) => RewindCard {
                    title: glint_l10n::tr!(
                        locale,
                        "'{chat}' is working in this worktree: stop it to restore the files",
                        chat = chat
                    ),
                    files: files.clone(),
                    choices: vec![ConversationOnly, Cancel],
                    busy: false,
                    note,
                },
                None => RewindCard {
                    title: glint_l10n::trn!(
                        locale,
                        files.len(),
                        "{n} file changed since this message",
                        "{n} files changed since this message"
                    ),
                    files: files.clone(),
                    choices: vec![CodeAndConversation, ConversationOnly, Cancel],
                    busy: false,
                    note,
                },
            },
            (Stage::Asking, Some(Code::NotRestored { why, files })) => RewindCard {
                title: why.text(locale),
                files: files.clone(),
                choices: vec![ConversationOnly, Cancel],
                busy: false,
                // These titles already say that the commands' changes stay.
                note: note
                    .filter(|_| !matches!(why, NotRestored::Commands | NotRestored::Agent(_))),
            },
            // Nothing changed: it goes back without asking.
            (Stage::Asking, _) => return None,
            (Stage::Restoring, _) => RewindCard {
                title: glint_l10n::tr!(locale, "Restoring the files…").to_owned(),
                files,
                choices: Vec::new(),
                busy: true,
                note,
            },
            (Stage::Failed(why), _) => RewindCard {
                title: glint_l10n::tr!(locale, "Could not restore the files: {why}", why = why),
                files,
                choices: vec![ConversationOnly, Cancel],
                busy: false,
                note,
            },
        };
        Some(card)
    }

    /// The person's answer to the card: put the files back and go back, only go back, or
    /// neither.
    pub fn answer_rewind(&mut self, choice: RestoreChoice, cx: &mut Context<Self>) {
        let Some(going) = &self.rewind.going else {
            return;
        };
        let (stage, code, entry) = (going.stage.clone(), going.code.clone(), going.entry);
        match choice {
            RestoreChoice::Cancel => {
                // Files half put back cannot be left so.
                if !matches!(stage, Stage::Restoring) {
                    self.rewind.going = None;
                }
            }
            RestoreChoice::ConversationOnly => {
                if matches!(stage, Stage::Asking | Stage::Failed(_)) {
                    self.finish_going_back(cx);
                }
            }
            RestoreChoice::CodeAndConversation => {
                let (Stage::Asking, Some(Code::Changed { restore, .. })) = (stage, code) else {
                    return;
                };
                // Another chat began working in the worktree since the card asked: the
                // card says so, and nothing is put back.
                if matches!(restore, Restore::Snapshot { .. }) {
                    self.check_beside(cx);
                    if self
                        .rewind
                        .going
                        .as_ref()
                        .is_some_and(|going| going.working_beside.is_some())
                    {
                        return;
                    }
                }
                self.set_stage(Stage::Restoring);
                match restore {
                    Restore::Snapshot { folder, key, git } => {
                        let put_back = cx.background_spawn(async move {
                            checkpoint::restore(&folder, &key, &checkpoint_git(&git))
                        });
                        let task = cx.spawn(async move |this, cx| {
                            let done = put_back.await;
                            this.update(cx, |this, cx| match done {
                                Ok(_) => this.finish_going_back(cx),
                                Err(error) => this.restore_failed(error.to_string(), cx),
                            })
                            .ok();
                        });
                        if let Some(going) = &mut self.rewind.going {
                            going._tasks.push(task);
                        }
                    }
                    // Claude Code answers through the pump (`files_answered`).
                    Restore::Claude => {
                        if !self.session.rewind_files(entry, false) {
                            let locale = glint_ui::locale(cx);
                            self.restore_failed(
                                glint_l10n::tr!(locale, "Claude Code is not running").to_owned(),
                                cx,
                            );
                        }
                    }
                }
            }
        }
        cx.notify();
    }

    fn set_stage(&mut self, stage: Stage) {
        if let Some(going) = &mut self.rewind.going {
            going.stage = stage;
        }
    }

    fn restore_failed(&mut self, why: String, cx: &mut Context<Self>) {
        self.set_stage(Stage::Failed(why));
        cx.notify();
    }

    /// Starts going back to just before the message `entry`: where the new session starts
    /// is found off the UI thread, and so is what changed in the files since. `false`: the
    /// chat cannot go back there now.
    fn start_going_back(&mut self, entry: EntryId, after: After, cx: &mut Context<Self>) -> bool {
        if self.message_action(entry, MessageAction::Rewind) != ActionState::Ready {
            return false;
        }
        let Ok(plan) = self.session.plan_back(entry) else {
            return false;
        };
        let find = cx.background_spawn(async move { plan.find() });
        let mut tasks = vec![cx.spawn(async move |this, cx| {
            let found = find.await;
            this.update(cx, |this, cx| this.point_found(found, cx)).ok();
        })];
        // Looking takes a moment: then the card says it is looking.
        tasks.push(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(BUSY_AFTER).await;
            this.update(cx, |_, cx| cx.notify()).ok();
        }));
        self.rewind.going = Some(Going {
            entry,
            after,
            found: None,
            code: None,
            stage: Stage::Checking,
            started: Instant::now(),
            commands: self.worktree.worktree.is_none() && self.ran_commands_after(entry),
            working_beside: None,
            _tasks: tasks,
            _watching: Vec::new(),
        });
        if let Some(code) = self.check_code(entry, cx) {
            self.code_found(code, cx);
        }
        cx.notify();
        true
    }

    /// What changed in the files since the message `entry`: known now, or found off the UI
    /// thread (a worktree's snapshot) or by Claude Code (its own checkpoints), which come
    /// to [`code_found`](Self::code_found) later.
    fn check_code(&mut self, entry: EntryId, cx: &mut Context<Self>) -> Option<Code> {
        let edited = self.edited_after(entry);
        if let Some(worktree) = &self.worktree.worktree {
            let folder = worktree.cwd.clone();
            let git = self.worktree.options.git.clone();
            let Some(key) = self.session.thread().message_uuid(entry).map(str::to_owned) else {
                return Some(self.without_snapshot(entry, edited));
            };
            let quiet = !self.steps_after(entry);
            let compare = cx.background_spawn(async move {
                let changes = checkpoint::changed_since(&folder, &key, &checkpoint_git(&git));
                (changes, folder, key, git)
            });
            let task = cx.spawn(async move |this, cx| {
                let (changes, folder, key, git) = compare.await;
                let code = match changes {
                    Ok(changes) if changes.is_empty() => Code::Unchanged,
                    Ok(changes) => Code::Changed {
                        files: changes
                            .iter()
                            .map(|change| shown_path(&change.path, Path::new("")))
                            .collect(),
                        restore: Restore::Snapshot { folder, key, git },
                    },
                    // Nothing ran after the message: nothing changed.
                    Err(CheckpointError::NoSnapshot(_)) if quiet => Code::Unchanged,
                    Err(CheckpointError::NoSnapshot(_)) => Code::NotRestored {
                        why: NotRestored::NoSnapshot,
                        files: edited,
                    },
                    Err(error) => Code::NotRestored {
                        why: NotRestored::Unreadable(error.to_string()),
                        files: edited,
                    },
                };
                this.update(cx, |this, cx| this.code_found(code, cx)).ok();
            });
            if let Some(going) = &mut self.rewind.going {
                going._tasks.push(task);
            }
            return None;
        }
        // In the project's folder only what the agent's tools changed is known: nothing
        // edited, nothing to put back; but what its commands changed stays, which the card
        // says (the owner, 2026-12-14).
        if edited.is_empty() {
            return Some(self.only_commands(entry));
        }
        let agent = self.session.agent();
        if agent == Agent::Claude && self.session.rewind_files(entry, true) {
            return None;
        }
        // Claude Code answers for its files only in a session: a chat that went back has
        // none until its next message.
        let why = if agent == Agent::Claude {
            NotRestored::Claude(String::new())
        } else {
            NotRestored::Agent(agent.product())
        };
        Some(Code::NotRestored { why, files: edited })
    }

    /// What a worktree chat's message without a snapshot gives: nothing changed when
    /// nothing ran after it; otherwise the files are not put back, and the card says so.
    fn without_snapshot(&self, entry: EntryId, edited: Vec<String>) -> Code {
        if self.steps_after(entry) {
            Code::NotRestored {
                why: NotRestored::NoSnapshot,
                files: edited,
            }
        } else {
            Code::Unchanged
        }
    }

    /// What going back to `entry` in the project's folder leaves when nothing it can put
    /// back changed: what the agent's commands changed, if it ran any; else nothing.
    fn only_commands(&self, entry: EntryId) -> Code {
        if self.worktree.worktree.is_none() && self.ran_commands_after(entry) {
            Code::NotRestored {
                why: NotRestored::Commands,
                files: Vec::new(),
            }
        } else {
            Code::Unchanged
        }
    }

    /// Whether the agent ran a command (a shell step that was not refused nor failed to
    /// start) after the message `entry`: what it changed no checkpoint of the agent's
    /// keeps.
    fn ran_commands_after(&self, entry: EntryId) -> bool {
        fn any(entries: &[Entry], folder: &Path) -> bool {
            entries.iter().any(|entry| {
                let EntryKind::Tool(tool) = &entry.kind else {
                    return false;
                };
                (tool.status != ToolStatus::Denied
                    && agent_tools::describe(tool, Some(folder)).kind == ToolKind::Command)
                    || any(&tool.children, folder)
            })
        }
        let entries = self.session.thread().entries();
        entries
            .iter()
            .position(|e| e.id == entry)
            .is_some_and(|at| any(&entries[at + 1..], self.session.cwd()))
    }

    /// The files the agent's steps after the message `entry` edited or wrote, as the card
    /// names them, by name.
    fn edited_after(&self, entry: EntryId) -> Vec<String> {
        fn visit(entries: &[Entry], folder: &Path, files: &mut BTreeSet<String>) {
            for entry in entries {
                let EntryKind::Tool(tool) = &entry.kind else {
                    continue;
                };
                if !matches!(tool.status, ToolStatus::Failed | ToolStatus::Denied) {
                    let view = agent_tools::describe(tool, Some(folder));
                    if matches!(view.kind, ToolKind::Edit | ToolKind::Write)
                        && let Some(path) = &view.path
                    {
                        files.insert(shown_path(Path::new(path), folder));
                    }
                }
                visit(&tool.children, folder, files);
            }
        }
        let entries = self.session.thread().entries();
        let Some(at) = entries.iter().position(|e| e.id == entry) else {
            return Vec::new();
        };
        let mut files = BTreeSet::new();
        visit(&entries[at + 1..], self.session.cwd(), &mut files);
        files.into_iter().collect()
    }

    /// Whether any step of the agent's (a tool it ran) came after the message `entry`.
    fn steps_after(&self, entry: EntryId) -> bool {
        let entries = self.session.thread().entries();
        entries
            .iter()
            .position(|e| e.id == entry)
            .is_some_and(|at| {
                entries[at + 1..]
                    .iter()
                    .any(|e| matches!(e.kind, EntryKind::Tool(_)))
            })
    }

    /// Where the new session starts was found.
    fn point_found(&mut self, found: Result<Found, FindError>, cx: &mut Context<Self>) {
        if let Some(going) = &mut self.rewind.going {
            going.found = Some(found);
        }
        self.advance(cx);
    }

    /// What changed in the files is known.
    fn code_found(&mut self, code: Code, cx: &mut Context<Self>) {
        if let Some(going) = &mut self.rewind.going
            && going.code.is_none()
        {
            going.code = Some(code);
        }
        self.advance(cx);
    }

    /// Claude Code answered about putting its files back: what it would put back (the card's
    /// question), or that it did.
    pub(super) fn files_answered(&mut self, answer: FilesAnswer, cx: &mut Context<Self>) {
        let Some(going) = &self.rewind.going else {
            return;
        };
        let (entry, stage, asked) = (going.entry, going.stage.clone(), going.code.is_none());
        if answer.dry_run {
            if !matches!(stage, Stage::Checking) || !asked {
                return;
            }
            let folder = self.session.cwd().to_path_buf();
            let code = match answer.result {
                Ok(rewound) if rewound.can_rewind && rewound.error.is_none() => {
                    let files: BTreeSet<String> = rewound
                        .files
                        .iter()
                        .map(|file| shown_path(Path::new(file), &folder))
                        .collect();
                    if files.is_empty() {
                        self.only_commands(entry)
                    } else {
                        Code::Changed {
                            files: files.into_iter().collect(),
                            restore: Restore::Claude,
                        }
                    }
                }
                Ok(rewound) => Code::NotRestored {
                    why: NotRestored::Claude(rewound.error.unwrap_or_default()),
                    files: self.edited_after(entry),
                },
                Err(error) => Code::NotRestored {
                    why: NotRestored::Claude(error.to_string()),
                    files: self.edited_after(entry),
                },
            };
            self.code_found(code, cx);
        } else if matches!(stage, Stage::Restoring) {
            match answer.result {
                Ok(rewound) if rewound.error.is_none() => self.finish_going_back(cx),
                Ok(rewound) => self.restore_failed(rewound.error.unwrap_or_default(), cx),
                Err(error) => self.restore_failed(error.to_string(), cx),
            }
        }
    }

    /// Goes on once both where the new session starts and what changed are known: back at
    /// once when nothing changed, else the card asks.
    fn advance(&mut self, cx: &mut Context<Self>) {
        enum Next {
            Wait,
            Fail(String),
            Go,
            Ask,
        }
        let next = match &self.rewind.going {
            Some(Going {
                stage: Stage::Checking,
                found,
                code,
                ..
            }) => match (found, code) {
                (Some(Err(why)), _) => Next::Fail(why.to_string()),
                (Some(Ok(_)), Some(Code::Unchanged)) => Next::Go,
                (Some(Ok(_)), Some(_)) => Next::Ask,
                _ => Next::Wait,
            },
            _ => Next::Wait,
        };
        match next {
            Next::Wait => {}
            Next::Fail(why) => {
                self.rewind.going = None;
                self.session.note_error(glint_l10n::tr!(
                    glint_ui::locale(cx),
                    "Could not go back to this message: {why}",
                    why = why
                ));
                self.sync(cx);
            }
            Next::Go => self.finish_going_back(cx),
            Next::Ask => {
                self.set_stage(Stage::Asking);
                let snapshot = self.rewind.going.as_ref().is_some_and(|going| {
                    matches!(
                        going.code,
                        Some(Code::Changed {
                            restore: Restore::Snapshot { .. },
                            ..
                        })
                    )
                });
                if snapshot {
                    self.watch_beside(cx);
                }
            }
        }
        cx.notify();
    }

    /// Watches the other live chats in this chat's worktree while the card offers to put
    /// its files back: one that runs a turn there would lose its work.
    fn watch_beside(&mut self, cx: &mut Context<Self>) {
        let watching = self
            .chats_beside(cx)
            .iter()
            .map(|chat| cx.observe(chat, |this, _, cx| this.check_beside(cx)))
            .collect();
        if let Some(going) = &mut self.rewind.going {
            going._watching = watching;
        }
        self.check_beside(cx);
    }

    /// Notes which other chat in this chat's worktree runs a turn now, for the card.
    fn check_beside(&mut self, cx: &mut Context<Self>) {
        let working = Self::working_among(&self.chats_beside(cx), cx);
        if let Some(going) = &mut self.rewind.going
            && going.working_beside != working
        {
            going.working_beside = working;
            cx.notify();
        }
    }

    /// The title of one of `chats` that works now.
    fn working_among(chats: &[Entity<AgentView>], cx: &App) -> Option<String> {
        chats.iter().find_map(|chat| {
            let chat = chat.read(cx);
            chat.is_working().then(|| chat.title().unwrap_or_default())
        })
    }

    /// The other live chats that work in this chat's worktree.
    fn chats_beside(&self, cx: &mut Context<Self>) -> Vec<Entity<AgentView>> {
        match self.worktree.worktree.as_ref() {
            Some(worktree) => self.chats_in(&worktree.path.clone(), cx),
            None => Vec::new(),
        }
    }

    /// Why the worktree at `path` cannot be removed now: another live chat, a fork that shares it,
    /// runs a turn in it.
    pub(super) fn removal_blocked(&self, path: &Path, cx: &mut Context<Self>) -> Option<String> {
        let chat = Self::working_among(&self.chats_in(path, cx), cx)?;
        Some(glint_l10n::tr!(
            glint_ui::locale(cx),
            "'{chat}' is working in this worktree: stop it to remove the worktree",
            chat = chat
        ))
    }

    /// The other live chats in the worktree at `path` let their agents go before it is
    /// removed: no program may hold the folder while it goes (Windows refuses).
    pub(super) fn let_go_in(&self, path: &Path, cx: &mut Context<Self>) -> Vec<Entity<AgentView>> {
        let chats = self.chats_in(path, cx);
        for chat in &chats {
            chat.update(cx, |chat, _| chat.session.end_agent());
        }
        chats
    }

    /// The other live chats that work in the worktree at `path`.
    pub(super) fn chats_in(&self, path: &Path, cx: &mut Context<Self>) -> Vec<Entity<AgentView>> {
        let me = cx.entity_id();
        super::chats_list::chats(cx)
            .read(cx)
            .live()
            .into_iter()
            .filter(|chat| chat.entity_id() != me)
            .filter(|chat| {
                chat.read(cx)
                    .chat_worktree()
                    .is_some_and(|worktree| worktree.path == path)
            })
            .collect()
    }

    /// Goes back: the message and what followed leave the chat, the agent is let go, and
    /// the message's text goes to the field (Rewind) or the edited text is sent (Edit).
    fn finish_going_back(&mut self, cx: &mut Context<Self>) {
        let Some(going) = self.rewind.going.take() else {
            return;
        };
        let Some(Ok(found)) = going.found else {
            return;
        };
        let before = self.session.session_id().map(str::to_string);
        match self.session.go_back(&found) {
            Ok((text, attachments)) => {
                // Gone back twice before a message was sent: the first session is still the one.
                if let Some(session) = before {
                    let agent = self.session.agent();
                    super::chats_list::went_back(cx.entity_id(), agent, session, cx);
                }
                self.rewind.editing = None;
                self.went_back(cx);
                match going.after {
                    After::Field => {
                        self.attachments.extend(attachments);
                        self.rewind.field_back = self.words_back(&text, cx);
                    }
                    After::Send(edited) => {
                        // What came of started chats and went with it goes with it again.
                        if glint_agent::children::letters::split_words(&text).is_some() {
                            self.words_back(&text, cx);
                        }
                        // The message goes with its own attachments; what the field holds
                        // stays there for the person's next one.
                        let mut kept = std::mem::replace(&mut self.attachments, attachments);
                        super::chats_list::wrote(cx.entity_id(), cx);
                        self.send(&edited, cx);
                        kept.extend(std::mem::take(&mut self.attachments));
                        self.attachments = kept;
                    }
                }
            }
            Err(why) => {
                let locale = glint_ui::locale(cx);
                let why = why_text(why, MessageAction::Rewind, self.session.agent(), locale);
                self.session.note_error(glint_l10n::tr!(
                    glint_ui::locale(cx),
                    "Could not go back to this message: {why}",
                    why = why
                ));
                self.sync(cx);
            }
        }
        cx.notify();
    }

    /// The thread lost its end: the list, the find bars and the findings follow.
    fn went_back(&mut self, cx: &mut Context<Self>) {
        self.family_went_back();
        self.sync(cx);
        self.find_conversation_replaced(cx);
        self.findings_thread_replaced(cx);
        self.each_list(cx, |scroller, cx| scroller.scroll_to_end(cx));
        self.remeasure(cx);
    }

    /// Whether the files are being put back to a message gone back to.
    pub(super) fn restoring_files(&self) -> bool {
        self.rewind
            .going
            .as_ref()
            .is_some_and(|going| matches!(going.stage, Stage::Restoring))
    }

    /// Whether the chat is going back to a message, or asks how.
    pub(super) fn is_going_back(&self) -> bool {
        self.rewind.going.is_some()
    }

    /// A message is sent: a going back that only asks is dropped (the person went on).
    /// `false`: the files are being put back, and the message waits for that.
    pub(super) fn sending_moves_on(&mut self) -> bool {
        match &self.rewind.going {
            Some(going) if matches!(going.stage, Stage::Restoring) => false,
            Some(_) => {
                self.rewind.going = None;
                true
            }
            None => true,
        }
    }

    // ----- the snapshots of a worktree chat -----

    /// Shows a worktree chat's message and sends it once Glint took a snapshot of the worktree's
    /// files, which going back to it puts back. Messages sent meanwhile wait behind it. `false`: no
    /// snapshot for this one (not a worktree chat, or a turn runs and the message joins it): it
    /// goes as usual. A message that calls a skill waits the same way for the skills to be read, in
    /// any chat.
    pub(super) fn snapshot_first(
        &mut self,
        text: &str,
        attachments: &[Attachment],
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(snapshot) = &mut self.rewind.snapshot {
            let shown = self.session.show_message(text, attachments);
            snapshot.messages.push(Waiting {
                shown,
                text: text.to_owned(),
                attachments: attachments.to_vec(),
            });
            self.sync(cx);
            self.each_list(cx, |scroller, cx| scroller.scroll_to_end(cx));
            cx.notify();
            return true;
        }
        let snapshot = self.worktree.worktree.is_some() && snapshots_on(cx);
        let running = self.session.thread().is_running();
        let skills = self.skills_wanted(std::iter::once(text), cx);
        if running || !(snapshot || skills.is_some() || self.before_message.is_some()) {
            return false;
        }
        let shown = self.session.show_message(text, attachments);
        let waiting = Waiting {
            shown,
            text: text.to_owned(),
            attachments: attachments.to_vec(),
        };
        self.send_after_snapshot(vec![waiting], true, cx);
        true
    }

    /// Sends `messages`, shown in the thread already, once Glint took a snapshot of the chat's
    /// worktree under the first one's name. A snapshot that fails is logged, and they go anyway:
    /// going back to the first then says its files are not put back. The skills are read meanwhile,
    /// when a message calls one.
    pub(super) fn send_after_snapshot(
        &mut self,
        messages: Vec<Waiting>,
        reread: bool,
        cx: &mut Context<Self>,
    ) {
        let key = messages
            .first()
            .and_then(|first| self.session.thread().message_uuid(first.shown))
            .map(str::to_owned);
        let snapshot = match (key, &self.worktree.worktree, snapshots_on(cx)) {
            (Some(key), Some(worktree), true) => {
                Some((key, worktree.cwd.clone(), self.worktree.options.git.clone()))
            }
            _ => None,
        };
        let texts = messages.iter().map(|message| message.text.as_str());
        let skills = self.skills_wanted(texts, cx);
        let before = self.before_message.clone().map(|before| before(cx));
        if snapshot.is_none() && skills.is_none() && before.is_none() {
            self.send_shown_now(messages, reread, cx);
            return;
        }
        let take = cx.background_spawn(async move {
            let taken = snapshot.map_or(Ok(()), |(key, folder, git)| {
                checkpoint::take(&folder, &key, &checkpoint_git(&git))
            });
            (taken, skills.map(|folder| skills::read_for(&folder)))
        });
        let task = cx.spawn(async move |this, cx| {
            if let Some(before) = before {
                before.await;
            }
            let (taken, mut skills) = take.await;
            if skills.is_none() {
                // A message that joined these meanwhile may call one.
                let wanted = this.update(cx, |this, cx| this.skills_wanted_by_waiting(cx));
                if let Ok(Some(folder)) = wanted {
                    let read = cx.background_spawn(async move { skills::read_for(&folder) });
                    skills = Some(read.await);
                }
            }
            this.update(cx, |this, cx| {
                if let Some(skills) = skills {
                    this.skills_came(skills, cx);
                }
                this.snapshot_taken(taken, cx);
            })
            .ok();
        });
        self.rewind.snapshot = Some(Snapshotting {
            messages,
            reread,
            _task: task,
        });
        self.sync(cx);
        self.each_list(cx, |scroller, cx| scroller.scroll_to_end(cx));
        cx.notify();
    }

    /// Stop while messages wait for the snapshot: they do not go. They leave the chat, and
    /// their text and attachments go back to the field. `false`: none waited.
    pub(super) fn take_back_waiting(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(snapshot) = self.rewind.snapshot.take() else {
            return false;
        };
        let mut texts = Vec::new();
        for message in snapshot.messages {
            self.session.remove_entry(message.shown);
            texts.extend(self.words_back(&message.text, cx));
            self.attachments.extend(message.attachments);
        }
        // Only what came of started chats waited: the field stays as it is.
        if !texts.is_empty() {
            let draft = self.draft.trim();
            if !draft.is_empty() {
                texts.push(draft.to_owned());
            }
            self.rewind.field_back = Some(texts.join("\n\n"));
        }
        self.sync(cx);
        cx.notify();
        true
    }

    /// The folder whose skills the waiting messages call for, those that joined them included.
    fn skills_wanted_by_waiting(&mut self, cx: &App) -> Option<PathBuf> {
        let messages = &self.rewind.snapshot.as_ref()?.messages;
        let texts: Vec<String> = messages.iter().map(|m| m.text.clone()).collect();
        self.skills_wanted(texts.iter().map(String::as_str), cx)
    }

    fn snapshot_taken(&mut self, taken: Result<(), CheckpointError>, cx: &mut Context<Self>) {
        let Some(snapshot) = self.rewind.snapshot.take() else {
            return;
        };
        if let Err(error) = taken {
            log::warn!("agent chat: no snapshot of the worktree before a message: {error}");
        }
        self.send_shown_now(snapshot.messages, snapshot.reread, cx);
    }

    /// Sends messages shown in the thread already, in order.
    fn send_shown_now(&mut self, messages: Vec<Waiting>, reread: bool, cx: &mut Context<Self>) {
        let mut texts = Vec::new();
        self.name_review_source();
        for message in messages {
            self.session.send_shown(
                message.shown,
                &message.text,
                &message.attachments,
                Instant::now(),
            );
            texts.push(message.text);
        }
        if reread {
            // As a message sent at once does (see `send_now`).
            self.reread_project_servers(cx);
        }
        self.sync(cx);
        // A Find Issues request that waited with them went now.
        for text in texts {
            self.request_went(&text, cx);
        }
        self.each_list(cx, |scroller, cx| scroller.scroll_to_end(cx));
        cx.notify();
    }

    /// Whether messages shown in the chat wait to go: the first for its worktree to be
    /// made, or any for the snapshot of the worktree's files taken before them. The chat
    /// counts as working meanwhile, as while a turn runs: they start one soon.
    pub fn messages_wait(&self) -> bool {
        self.has_pending_worktree() || self.rewind.snapshot.is_some()
    }

    /// Whether the message saying `text`, sent a moment ago, went: a turn runs with it, or
    /// it waits for a snapshot and starts one after it. A caller that reads the reply at
    /// that turn's end keeps its request then; else the message did not go as a turn.
    pub(super) fn message_went(&self, text: &str) -> bool {
        self.session.thread().is_running() || self.waits_for_snapshot(text)
    }

    /// Whether a message saying `text` waits for a snapshot before it goes.
    pub(super) fn waits_for_snapshot(&self, text: &str) -> bool {
        self.rewind
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.messages.iter().any(|m| m.text == text))
    }

    // ----- forking -----

    /// Forks the chat after the turn of `entry` (a message, a reply or a turn's end): a new
    /// chat of the same agent, in the same folder, with the conversation up to the end of
    /// that turn, whose first message starts a session of its own from this one's. The
    /// host hears [`AgentEvent::Forked`] and opens it beside this chat; this chat is not
    /// changed.
    pub fn fork_from(&mut self, entry: EntryId, cx: &mut Context<Self>) {
        if self.rewind.forking.is_some()
            || self.message_action(entry, MessageAction::Fork) != ActionState::Ready
        {
            return;
        }
        let Ok(plan) = self.session.plan_fork(entry) else {
            return;
        };
        let find = cx.background_spawn(async move { plan.find() });
        self.rewind.forking = Some(cx.spawn(async move |this, cx| {
            let found = find.await;
            this.update(cx, |this, cx| this.fork_found(found, cx)).ok();
        }));
    }

    fn fork_found(&mut self, found: Result<Found, FindError>, cx: &mut Context<Self>) {
        self.rewind.forking = None;
        let locale = glint_ui::locale(cx);
        let session = match found.map(|found| self.session.forked(&found)) {
            Ok(Ok(session)) => session,
            Ok(Err(why)) => {
                let why = why_text(why, MessageAction::Fork, self.session.agent(), locale);
                self.session.note_error(glint_l10n::tr!(
                    locale,
                    "Could not fork the chat: {why}",
                    why = why
                ));
                self.sync(cx);
                return;
            }
            Err(why) => {
                self.session.note_error(glint_l10n::tr!(
                    locale,
                    "Could not fork the chat: {why}",
                    why = why
                ));
                self.sync(cx);
                return;
            }
        };
        let title = self.shown_title(locale).unwrap_or_default();
        self.rewind.fork = Some(Fork {
            session,
            title: glint_l10n::tr!(locale, "{title} (fork)", title = title),
            from: ForkedFrom {
                title,
                chat: Some(cx.entity_id()),
                session: self.summary(),
            },
            worktree: self.worktree.worktree.clone(),
        });
        cx.emit(AgentEvent::Forked);
        cx.notify();
    }

    /// Whether a fork waits for the host.
    pub fn has_fork(&self) -> bool {
        self.rewind.fork.is_some()
    }

    /// The fork made, for the host to open ([`adopt_fork`](Self::adopt_fork)).
    pub fn take_fork(&mut self) -> Option<Fork> {
        self.rewind.fork.take()
    }

    /// Makes this new chat the fork `fork`: its conversation, agent and settings, its
    /// name, the worktree it shares with the chat it came from, and a first line that
    /// names that chat.
    pub fn adopt_fork(&mut self, fork: Fork, window: &mut Window, cx: &mut Context<Self>) {
        let Fork {
            session,
            title,
            from,
            worktree,
        } = fork;
        if let Some(info) = worktree {
            self.worktree.worktree = Some(info);
            self.worktree.ended = None;
        }
        // It goes on with the account of the chat it came from, whatever new chats start with.
        self.profile = session.profile().cloned();
        self.custom_title = Some(title);
        self.replace_session(session, cx);
        // Its row right under the chat it came from, in the Agents window's list.
        if let Some(chat) = from.chat {
            super::chats_list::place_after(cx.entity_id(), chat, cx);
        }
        self.rewind.forked_from = Some(from);
        if self.worktree.worktree.is_some() {
            self.read_worktree_state(cx);
        }
        // An added agent: whether the folder lets it start, and how it starts.
        self.check_trust(cx);
        self.get_ready(cx);
        self.focus_prompt(window, cx);
        self.check_tab(cx);
        cx.notify();
    }

    /// The end of a fork's title that says it is one (" (fork)", in `locale`), while the title
    /// still ends so: a tab that cuts the title keeps it, since it tells the fork from the
    /// chat it came from.
    pub fn fork_mark(&self, locale: Locale) -> Option<String> {
        self.rewind.forked_from.as_ref()?;
        let mark = glint_l10n::tr!(locale, "{title} (fork)", title = "");
        self.title()?.ends_with(&mark).then_some(mark)
    }

    /// The title of the chat this one was forked from.
    pub fn forked_from(&self) -> Option<&str> {
        self.rewind
            .forked_from
            .as_ref()
            .map(|from| from.title.as_str())
    }

    /// Brings the chat this one was forked from to the front (its first line's link).
    pub fn open_original(&mut self, cx: &mut Context<Self>) {
        let Some(from) = &self.rewind.forked_from else {
            return;
        };
        // A fork opened again knows the chat by its session: open, it is that chat.
        let chat = from.chat.or_else(|| {
            let session = from.session.as_ref()?;
            let me = cx.entity_id();
            super::chats_list::chats(cx)
                .read(cx)
                .live()
                .into_iter()
                .find(|chat| {
                    chat.entity_id() != me
                        && chat.read(cx).known_session() == Some(session.id.as_str())
                })
                .map(|chat| chat.entity_id())
        });
        cx.emit(AgentEvent::ShowChat {
            chat,
            session: from.session.clone(),
        });
    }

    // ----- what the chat's other parts tell -----

    /// The thread was replaced (another chat in this one's place): nothing of the old
    /// one is edited, gone back to or sent any more.
    pub(super) fn rewind_thread_replaced(&mut self) {
        self.rewind.editing = None;
        self.rewind.going = None;
        self.rewind.snapshot = None;
        self.rewind.forking = None;
        self.rewind.forked_from = None;
        self.rewind.copied = None;
        self.rewind.kept_as = None;
    }

    // ----- across a restart -----

    /// What the tab keeps of going back and forking: the session to read back when the chat waits
    /// to start a session of its own (none of its own yet), where that one starts, and the chat a
    /// fork came from.
    pub(super) fn saved_rewind(&self) -> (Option<String>, Value, Value) {
        let point = match self.session.starts_at() {
            Some(ForkPoint::From { session, at }) => {
                let thread = self.session.thread();
                let messages: Vec<&Entry> = thread
                    .entries()
                    .iter()
                    .filter(|entry| matches!(entry.kind, EntryKind::User { .. }))
                    .collect();
                // The messages by the names they went to the agent with, where they have
                // them (Claude Code): the record read back names them the same, and one that
                // never reached it (its start failed, a slash command) is not in it.
                let names: Vec<&str> = messages
                    .iter()
                    .filter_map(|entry| thread.message_uuid(entry.id))
                    .collect();
                Some((
                    session.clone(),
                    json!({ "at": at, "kept": messages.len(), "names": names }),
                ))
            }
            Some(ForkPoint::Fresh) | None => None,
        };
        let from = self.rewind.forked_from.as_ref().map(|from| {
            json!({
                "title": from.title,
                "session": from.session.as_ref().map(KeptSession::of),
            })
        });
        let (session, starts_at) = point.unzip();
        (
            session,
            starts_at.unwrap_or(Value::Null),
            from.unwrap_or(Value::Null),
        )
    }

    /// Takes back what [`saved_rewind`](Self::saved_rewind) kept, to apply once the
    /// session `session` is read back.
    pub(super) fn restore_rewind(&mut self, state: &Value, session: Option<&str>, cx: &App) {
        let point = state.get("startsAt").and_then(|point| {
            let count = usize::try_from(point.get("kept")?.as_u64()?).ok()?;
            let names = point
                .get("names")
                .and_then(Value::as_array)
                .map(|names| {
                    names
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let at = point.get("at").and_then(Value::as_str).map(str::to_string);
            Some((at, Kept { count, names }))
        });
        let from = state.get("forkedFrom").and_then(|from| {
            Some(ForkedFrom {
                title: from.get("title")?.as_str()?.to_string(),
                chat: None,
                session: from
                    .get("session")
                    .and_then(|kept| serde_json::from_value::<KeptSession>(kept.clone()).ok())
                    .and_then(|kept| kept.summary(cx)),
            })
        });
        self.rewind.restoring =
            session
                .filter(|_| point.is_some() || from.is_some())
                .map(|session| Restoring {
                    session: session.to_string(),
                    point,
                    from,
                });
    }

    /// The session `id` of `agent` was read back into this chat: it starts its next session where
    /// it waited to after a restart, and a fork is a fork again (the owner, 2026-12-14: finish it
    /// now).
    pub(super) fn resumed_rewind(&mut self, agent: Agent, id: &str, cx: &mut Context<Self>) {
        let restoring = self
            .rewind
            .restoring
            .take()
            .filter(|restoring| restoring.session == id);
        let (point, mut from) =
            restoring.map_or((None, None), |restoring| (restoring.point, restoring.from));
        if let Some((at, kept)) = point {
            let keep_before = first_not_kept(self.session.thread(), &kept);
            let found = Found {
                keep_before,
                point: ForkPoint::From {
                    session: id.to_string(),
                    at,
                },
            };
            match self.session.forked(&found) {
                Ok(session) => {
                    self.replace_session(session, cx);
                    // A fork has a pin of its own, or none.
                    if from.is_none() {
                        let session = id.to_string();
                        super::chats_list::went_back(cx.entity_id(), agent, session, cx);
                    }
                }
                Err(why) => log::warn!("agent chat: where it went back is lost: {why:?}"),
            }
        } else if let Some(kept) = kept_fork(agent, id, cx) {
            // Its own session, kept as a fork's, with the name it had last (a rename is kept).
            self.custom_title = Some(kept.title.clone());
            from = from.or_else(|| {
                Some(ForkedFrom {
                    title: kept.from_title,
                    chat: None,
                    session: kept.from.and_then(|from| from.summary(cx)),
                })
            });
            self.rewind.kept_as = Some((id.to_string(), kept.title));
        }
        if from.is_some() {
            self.rewind.forked_from = from;
            self.check_tab(cx);
            cx.notify();
        }
    }

    /// Keeps a fork with its own session once it has one, so that it opens again as a fork.
    pub(super) fn keep_fork_once(&mut self, cx: &mut Context<Self>) {
        let Some(from) = &self.rewind.forked_from else {
            return;
        };
        let Some(id) = self.session.session_id() else {
            return;
        };
        let title = self.title().unwrap_or_default();
        if self
            .rewind
            .kept_as
            .as_ref()
            .is_some_and(|(kept, kept_title)| kept == id && *kept_title == title)
        {
            return;
        }
        let fork = KeptFork {
            agent: self.session.agent().as_str().to_string(),
            session: id.to_string(),
            title: title.clone(),
            from_title: from.title.clone(),
            from: from.session.as_ref().map(KeptSession::of),
        };
        self.rewind.kept_as = Some((id.to_string(), title));
        keep_fork(fork, cx);
    }

    /// Puts what goes back in the field there, in `window` (a frame begins).
    pub(super) fn apply_field_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.rewind.field_back.take() {
            self.append_to_prompt(&text, window, cx);
        }
    }

    // ----- the commands -----

    /// The entry the message commands act on in `window`: the message (or reply) whose
    /// text has the keyboard there, else the person's last message.
    fn command_entry(&self, window: &Window, cx: &App) -> Option<EntryId> {
        let handle = window.window_handle();
        let focused = self
            .surfaces
            .iter()
            .find(|surface| surface.window == handle)
            .and_then(|surface| {
                surface.messages.borrow().focused(window, cx).or_else(|| {
                    surface
                        .replies
                        .iter()
                        .find(|(_, reply)| reply.view.read(cx).focus_handle().is_focused(window))
                        .map(|(id, _)| *id)
                })
            });
        focused.or_else(|| {
            self.session
                .thread()
                .entries()
                .iter()
                .rev()
                .find(|entry| matches!(entry.kind, EntryKind::User { .. }))
                .map(|entry| entry.id)
        })
    }

    /// The message the command acts on: a reply's is the message that began its turn.
    fn command_message(&self, window: &Window, cx: &App) -> Option<EntryId> {
        let entry = self.command_entry(window, cx)?;
        let thread = self.session.thread();
        let message = thread
            .entries()
            .iter()
            .any(|e| e.id == entry && matches!(e.kind, EntryKind::User { .. }));
        if message {
            Some(entry)
        } else {
            thread.turn_start(entry)
        }
    }

    /// `glint.agent.editMessage`.
    pub(super) fn edit_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A terminal chat has no messages to go back to.
        if !self.offers(super::terminal_chat::Feature::Rewind) {
            return;
        }
        if let Some(entry) = self.command_message(window, cx) {
            self.edit_message(entry, window, cx);
        }
    }

    /// `glint.agent.rewind`.
    pub(super) fn rewind_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A terminal chat has no messages to go back to.
        if !self.offers(super::terminal_chat::Feature::Rewind) {
            return;
        }
        if let Some(entry) = self.command_message(window, cx) {
            self.used_in(window);
            self.rewind_to(entry, cx);
        }
    }

    /// `glint.agent.fork`.
    pub(super) fn fork_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A terminal chat has no messages to go back to.
        if !self.offers(super::terminal_chat::Feature::Rewind) {
            return;
        }
        if let Some(entry) = self.command_entry(window, cx) {
            self.used_in(window);
            self.fork_from(entry, cx);
        }
    }

    // ----- drawing -----

    /// The person's message `entry`: its attachments, its bubble (or the field it is
    /// edited in) and, under it at its right, its actions on hover (or the field's
    /// buttons).
    pub(super) fn render_person_message(
        &mut self,
        entry: EntryId,
        text: &str,
        attachments: &[Attachment],
        // The chat that wrote it, when the person did not.
        from: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chips: Vec<AnyElement> = attachments
            .iter()
            .map(|attachment| self.attachment_chip(attachment, false, cx))
            .collect();
        let window = self.surface().window;
        let editing = self
            .rewind
            .editing
            .as_ref()
            .filter(|editing| editing.entry == entry && editing.window == window)
            .map(|editing| editing.input.clone());
        let group = SharedString::from(format!("agent-message-{}", entry.0));
        let body = match &editing {
            Some(input) => Some(self.render_edit_field(entry, input, cx)),
            None => (!text.is_empty()).then(|| self.render_message(entry, text, cx)),
        };
        let footer = match editing {
            Some(_) => self.render_edit_buttons(entry, cx),
            None => self.render_message_actions(entry, &group, cx),
        };
        div()
            .id(ElementId::NamedInteger("agent-message".into(), entry.0))
            .debug_selector(move || format!("agent-message-{}", entry.0))
            .group(group)
            .w_full()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(2.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(6.))
                    .when(!chips.is_empty(), |this| {
                        this.child(
                            // At the end of the row as the message is; more than fit scroll.
                            AttachmentGroup::new(("agent-sent-attachments", entry.0))
                                .ground(glint_theme::theme(cx).surface.panel)
                                .children(chips.into_iter().enumerate().map(|(at, chip)| {
                                    div()
                                        .flex_none()
                                        .when(at == 0, |chip| chip.ml_auto())
                                        .child(chip)
                                })),
                        )
                    })
                    .children(body)
                    // Sent into the running turn.
                    .when(self.session.thread().is_steered(entry), |this| {
                        this.child(self.render_steered_mark(entry, cx))
                    })
                    .children(from.map(|title| self.render_from_mark(entry, title, cx))),
            )
            .child(footer)
            .into_any_element()
    }

    /// A message's actions, drawn when the pointer is over it: Copy, Edit, Rewind, Fork.
    fn render_message_actions(
        &self,
        entry: EntryId,
        group: &SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let locale = glint_ui::locale(cx);
        let copied = self.rewind.copied == Some(entry);
        let mut row = div()
            .h(px(ACTIONS_HEIGHT))
            .flex()
            .items_center()
            .gap(px(2.))
            .invisible()
            .group_hover(group.clone(), |style| style.visible());
        for action in [
            MessageAction::Copy,
            MessageAction::Edit,
            MessageAction::Rewind,
            MessageAction::Fork,
        ] {
            let (glyph, label, name) = match action {
                MessageAction::Copy if copied => {
                    (IconName::Check, glint_l10n::tr!(locale, "Copied"), "copy")
                }
                MessageAction::Copy => (IconName::Copy, glint_l10n::tr!(locale, "Copy"), "copy"),
                MessageAction::Edit => (
                    IconName::Pencil,
                    glint_l10n::tr!(locale, "Edit", in "message"),
                    "edit",
                ),
                MessageAction::Rewind => (
                    IconName::RotateCcw,
                    glint_l10n::tr!(locale, "Rewind"),
                    "rewind",
                ),
                MessageAction::Fork => {
                    (IconName::GitBranch, glint_l10n::tr!(locale, "Fork"), "fork")
                }
            };
            let state = self.message_action_in(entry, action, locale);
            row = row.child(self.action_button(
                ("agent-message", name, entry),
                glyph,
                label,
                state,
                cx.listener(move |this, _, window, cx| {
                    this.message_button(entry, action, window, cx)
                }),
            ));
        }
        row.into_any_element()
    }

    /// One action's button, dimmed with why when it cannot be taken; `selector` is
    /// `(prefix, name, entry)`: `agent-message-edit-7`.
    fn action_button(
        &self,
        (prefix, name, entry): (&'static str, &'static str, EntryId),
        glyph: IconName,
        label: &'static str,
        state: ActionState,
        on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let (dimmed, tip) = match state {
            ActionState::Ready => (false, label.to_owned()),
            ActionState::Dimmed(why) => (true, why),
        };
        let tip = SharedString::from(tip);
        let id = format!("{prefix}-{name}");
        let button = Button::new(ElementId::NamedInteger(id.clone().into(), entry.0))
            .ghost()
            .size(ButtonSize::IconXs)
            .icon(glyph)
            .disabled(dimmed)
            .on_click(on_click);
        // The why of a dimmed button shows on hover: a disabled button shows no tooltip of
        // its own.
        div()
            .id(ElementId::NamedInteger(format!("{id}-tip").into(), entry.0))
            .debug_selector(move || format!("{id}-{}", entry.0))
            .tip(move |_, _| glint_ui::tooltip(tip.clone()))
            .child(button)
            .into_any_element()
    }

    /// The field the message `entry` is edited in, in place of its bubble and as wide as the
    /// widest one.
    fn render_edit_field(
        &self,
        entry: EntryId,
        input: &Entity<TextareaState>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(ElementId::NamedInteger(
                "agent-message-editor".into(),
                entry.0,
            ))
            .debug_selector(move || format!("agent-message-editor-{}", entry.0))
            .w(gpui_kit::relative(super::message::BUBBLE_SHARE))
            // Enter sends, Shift+Enter breaks the line (the field's own), Esc cancels.
            .capture_action(cx.listener(|this, action: &kit_input::Enter, window, cx| {
                if !action.shift && !action.secondary {
                    this.send_edit(window, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &kit_input::Escape, window, cx| {
                this.cancel_edit(window, cx);
                cx.stop_propagation();
            }))
            .child(Textarea::new(input))
            .into_any_element()
    }

    /// Cancel and Send, under the field a message is edited in.
    fn render_edit_buttons(&self, entry: EntryId, cx: &mut Context<Self>) -> AnyElement {
        let locale = glint_ui::locale(cx);
        let going = self.rewind.going.is_some();
        div()
            // Clear of the ring around the field that has the keyboard.
            .h(px(ACTIONS_HEIGHT + 10.))
            .flex()
            .items_end()
            .gap(px(6.))
            .child(
                div()
                    .debug_selector(move || format!("agent-message-edit-cancel-{}", entry.0))
                    .child(
                        Button::new(ElementId::NamedInteger(
                            "agent-message-edit-cancel".into(),
                            entry.0,
                        ))
                        .ghost()
                        .small()
                        .label(glint_l10n::tr!(locale, "Cancel"))
                        .on_click(cx.listener(|this, _, window, cx| this.cancel_edit(window, cx))),
                    ),
            )
            .child(
                div()
                    .debug_selector(move || format!("agent-message-edit-send-{}", entry.0))
                    .child(
                        Button::new(ElementId::NamedInteger(
                            "agent-message-edit-send".into(),
                            entry.0,
                        ))
                        .primary()
                        .small()
                        .label(glint_l10n::tr!(locale, "Send"))
                        .disabled(going)
                        .on_click(cx.listener(|this, _, window, cx| this.send_edit(window, cx))),
                    ),
            )
            .into_any_element()
    }

    /// Fork on a turn's last line: shown when the pointer is over the line, always on the
    /// last finished turn.
    pub(super) fn render_turn_fork(&self, entry: EntryId, cx: &mut Context<Self>) -> AnyElement {
        let locale = glint_ui::locale(cx);
        let thread = self.session.thread();
        // The last turn that ended, with nothing said after it.
        let last = !thread.is_running()
            && thread
                .entries()
                .iter()
                .rev()
                .find(|e| matches!(e.kind, EntryKind::TurnEnd(_) | EntryKind::User { .. }))
                .is_some_and(|e| e.id == entry);
        let group = SharedString::from(format!("agent-turn-end-{}", entry.0));
        let state = self.message_action_in(entry, MessageAction::Fork, locale);
        div()
            .flex_none()
            .when(!last, |this| {
                this.invisible().group_hover(group, |style| style.visible())
            })
            .child(self.action_button(
                ("agent-turn", "fork", entry),
                IconName::GitBranch,
                glint_l10n::tr!(locale, "Fork Chat from Here"),
                state,
                cx.listener(move |this, _, window, cx| {
                    this.used_in(window);
                    this.fork_from(entry, cx)
                }),
            ))
            .into_any_element()
    }

    /// The card that asks what to restore, above the field, while a going back asks or
    /// works. Finding out what changed shows it only once that takes a moment.
    pub(super) fn render_rewind_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let going = self.rewind.going.as_ref()?;
        if matches!(going.stage, Stage::Checking) && going.started.elapsed() < BUSY_AFTER {
            return None;
        }
        let locale = glint_ui::locale(cx);
        let card = self.rewind_card_in(locale)?;
        let t = glint_theme::theme(cx).clone();
        let tint = match going.stage {
            Stage::Failed(_) => t.status.error,
            _ => t.accent.primary,
        };
        let glyph = if card.busy {
            glint_ui::spinner(px(14.), tint, cx)
        } else {
            icon(IconName::RotateCcw, px(14.), tint).into_any_element()
        };
        let mut body = Card::new("agent-rewind-card")
            .debug_selector(|| "agent-rewind-card".into())
            .tinted(tint)
            .title(glyph, card.title.clone());
        if !card.files.is_empty() {
            let mut files = div().flex().flex_col().gap(px(2.));
            for file in card.files.iter().take(CARD_FILES) {
                files = files.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.secondary)
                        .child(file.clone()),
                );
            }
            let more = card.files.len().saturating_sub(CARD_FILES);
            if more > 0 {
                files = files.child(
                    div()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.muted)
                        .child(glint_l10n::trn!(
                            locale,
                            more,
                            "and {n} more file",
                            "and {n} more files"
                        )),
                );
            }
            body = body.child(files);
        }
        if let Some(note) = card.note.clone() {
            body = body.child(
                div()
                    .debug_selector(|| "agent-rewind-card-note".into())
                    .min_w_0()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.secondary)
                    .child(note),
            );
        }
        if !card.choices.is_empty() {
            let mut buttons = Vec::new();
            for (index, choice) in card.choices.iter().copied().enumerate() {
                let button = Button::new(SharedString::from(format!(
                    "agent-rewind-card-{}",
                    choice.name()
                )))
                .outline()
                .debug_selector(move || format!("agent-rewind-card-{}", choice.name()))
                .small()
                // In a narrow chat a long label is cut rather than drawn past the card.
                .max_w_full()
                .label(choice.label(locale));
                let button = match (index, choice) {
                    (_, RestoreChoice::Cancel) => button.ghost(),
                    (0, _) => button.primary(),
                    _ => button.outline(),
                };
                buttons.push(
                    button.on_click(
                        cx.listener(move |this, _, _, cx| this.answer_rewind(choice, cx)),
                    ),
                );
            }
            body = body.actions(buttons);
        }
        Some(body.into_any_element())
    }

    /// A fork's first line: "Forked from" and the chat it came from, which a click brings
    /// to the front.
    pub(super) fn render_forked_from(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let from = self.rewind.forked_from.as_ref()?;
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let title = SharedString::from(from.title.clone());
        let chat = cx.entity().downgrade();
        // A link only where it opens something: the chat, live or by its session. A fork of
        // a chat that had no session yet, read back after a restart, names it only.
        let opens = from.chat.is_some() || from.session.is_some();
        Some(
            div()
                .debug_selector(|| "agent-forked-from".into())
                .w_full()
                .min_w_0()
                .pb(px(10.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(icon(IconName::GitBranch, px(12.), t.text.muted))
                .child(
                    div()
                        .flex_none()
                        .child(glint_l10n::tr!(locale, "Forked from")),
                )
                .child(if opens {
                    div()
                        .debug_selector(|| "agent-forked-from-link".into())
                        .min_w_0()
                        .child(
                            Link::new("agent-forked-from-link")
                                .inline(true)
                                .min_w_0()
                                .truncate()
                                .child(title)
                                .on_click(move |_, window, cx| {
                                    chat.update(cx, |this, cx| {
                                        this.used_in(window);
                                        this.open_original(cx)
                                    })
                                    .ok();
                                }),
                        )
                } else {
                    div().min_w_0().truncate().child(title)
                })
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;

    /// A fork kept in the forks file is known again after a restart (the app reads the file
    /// as it starts), with the session it came from.
    #[gpui_kit::test]
    fn forks_are_kept_in_their_file(cx: &mut TestAppContext) {
        let dir = glint_platform::temp::run_dir("glint-rewind-forks");
        let file = dir.join("data").join("forks.json");
        let from = SessionSummary {
            id: "s1".into(),
            title: "first".into(),
            modified: std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000),
            path: dir.join("s1.jsonl"),
            agent: Agent::Claude,
            folder: dir.clone(),
            branch: None,
            profile: None,
            machine: None,
        };
        let fork = KeptFork {
            agent: Agent::Claude.as_str().to_string(),
            session: "s2".into(),
            title: "first (fork)".into(),
            from_title: "first".into(),
            from: Some(KeptSession::of(&from)),
        };
        cx.update(|cx| {
            keep_forks_in(Some(file.clone()), cx);
            keep_fork(fork.clone(), cx);
        });
        cx.run_until_parked();
        let deadline = Instant::now() + glint_platform::timing::HANG_GUARD;
        while !file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            cx.run_until_parked();
        }
        cx.update(|cx| {
            // The app starts again.
            cx.remove_global::<Forks>();
            keep_forks_in(Some(file.clone()), cx);
            assert_eq!(kept_fork(Agent::Claude, "s2", cx), Some(fork));
            assert_eq!(kept_fork(Agent::Claude, "s1", cx), None);
            let again = kept_fork(Agent::Claude, "s2", cx)
                .and_then(|fork| fork.from)
                .and_then(|from| from.summary(cx));
            assert_eq!(again, Some(from));
        });
    }
}
