//! A chat whose agent runs on a machine paired by code: what was written to the agent there and
//! what it said arrive once each, whatever happens to the link, to Glint or to the machine, and the
//! chat's record ([`crate::remote_chat`]) keeps up with it.
//!
//! The link's helper outlives a lost link and says where the session is ([`LinkNote`]). While the
//! machine does not answer, the person's messages wait in the queue. Claude Code goes on there while
//! Glint is closed, and [`Session::reopen`] takes it up from the place its record names. Codex's
//! server cannot be taken up by another Glint, so its session ends with this one.

use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use glint_platform::remote::{Error, LinkNote, SSH_FAILED};

use super::Session;
use crate::agent::Agent;
use crate::attachment::Attachment;
use crate::models::{ModelInfo, SlashCommand};
use crate::process::Process;
use crate::protocol::{Incoming, TurnResult};
use crate::queue::Went;
use crate::remote::Remote;
use crate::remote_chat::{Commit, Head, Kept, Over, Record, State, There, Written};
use crate::thread::{ChangeMark, EntryId, Level};
use crate::worktree::ChatWorktree;

/// The exit code of the link's helper when the machine runs another version of Glint.
const VERSIONS_DIFFER: i32 = 254;

/// How long an ended helper is waited for before the session there is ended without it.
const HELPER_ENDS_WITHIN: Duration = Duration::from_secs(10);

/// How often a chat that goes on is kept.
const KEPT_EVERY: Duration = Duration::from_secs(2);

/// How a chat's agent stands on the other machine.
pub(super) struct Link {
    record: Record,
    there: There,
    /// The machine has had the session since the agent was started or taken up.
    reached: bool,
    /// The agent was started, not taken up: until the machine is reached it was given nothing.
    fresh: bool,
    /// While the machine does not answer: the time the chat is as of.
    away: Option<SystemTime>,
    /// When the machine said something last, as the record of a chat that was opened again has it.
    heard: Option<SystemTime>,
    /// How far in the session's output the chat is, as of the last whole line.
    at: u64,
    /// Nothing the agent said after `at` is in the chat yet.
    settled: bool,
    written: Written,
    /// Messages Codex's server was given before the machine was reached.
    early: Vec<EntryId>,
    /// The machine answers and has no such session.
    gone: bool,
    /// What the chat says once the agent is taken up.
    takes_up: Option<String>,
    /// The end of the session before, which the next start waits for.
    ending: Option<JoinHandle<()>>,
    kept: LastKept,
}

/// What the record has.
#[derive(Default)]
struct LastKept {
    /// Something may have changed since.
    stale: bool,
    /// It is kept as soon as it can be, not only every so often.
    urgent: bool,
    when: Option<Instant>,
    /// When the signal is to say that it is time to.
    due: Option<Instant>,
    mark: Option<ChangeMark>,
    revision: u64,
    state: State,
    head: Head,
    commands: Vec<SlashCommand>,
    models: Vec<ModelInfo>,
}

impl Link {
    fn new(record: Record, there: There) -> Self {
        Self {
            record,
            there,
            reached: false,
            fresh: true,
            away: None,
            heard: None,
            at: 0,
            settled: true,
            written: Written::default(),
            early: Vec::new(),
            gone: false,
            takes_up: None,
            ending: None,
            kept: LastKept::default(),
        }
    }

    /// The agent is started or taken up, or ended: nothing is known of its session yet.
    fn begin(&mut self, fresh: bool) {
        self.reached = false;
        self.fresh = fresh;
        self.away = None;
        self.gone = false;
        self.early.clear();
        if fresh {
            self.at = 0;
            self.settled = true;
            self.written.begin();
            // It takes nothing up: what went on without Glint was the one before.
            self.takes_up = None;
        }
    }
}

impl Session {
    // ----- where the chat works -----

    /// Gives a chat that has said nothing its place on another machine: its agent runs there from
    /// its first start on, in the worktree of `there`, and `record` keeps the chat here. Only Claude
    /// Code and Codex run on other machines; `false` for another agent, or once a turn runs.
    pub fn work_there(&mut self, remote: Remote, there: There, record: Record) -> bool {
        if self.agent.speaks_acp() || self.thread.is_running() {
            return false;
        }
        self.drop_process();
        self.drop_codex();
        self.initialize_request = None;
        self.mode_request = None;
        self.start_failed = false;
        self.settle_there(Some(remote), there, record);
        self.changed_now();
        true
    }

    /// Where the chat is from now on. The MCP servers of this machine stay here.
    fn settle_there(&mut self, remote: Option<Remote>, there: There, record: Record) {
        self.mcp = super::McpState::default();
        self.worktree = Some(ChatWorktree {
            path: there.cwd.clone().into(),
            branch: there.branch.clone(),
        });
        self.remote = remote.map(|remote| Remote {
            cwd: there.cwd.clone(),
            session: None,
            chat: true,
            ..remote
        });
        self.link = Some(Box::new(Link::new(record, there)));
    }

    /// Opens a chat again as its record has it. `remote` is its machine; `None` when Glint no longer
    /// knows that one, and then the chat can only be read.
    ///
    /// A Claude Code that was at work is taken up from where the chat is, and `note` says so. What
    /// else still runs there is ended: Claude Code without work, which the next message starts
    /// again, Codex, whose turn was cut when Glint closed, and either in a worktree that is over.
    pub fn reopen(
        kept: Kept,
        remote: Option<Remote>,
        profile: Option<crate::Profile>,
        note: &str,
        now: Instant,
    ) -> Self {
        let Kept {
            record,
            head,
            thread,
            state,
            commands,
            models,
        } = kept;
        let agent = thread.agent();
        let mut session = Self::with_agent(agent, &head.folder, "");
        session.profile = profile.filter(|profile| profile.agent == agent);
        session.settle_there(remote, head.there.clone(), record);
        session.thread = thread;
        session.resume = state.resume.clone();
        session.mode = state.mode;
        session.model = state.model.clone();
        session.effort = state.effort.clone();
        session.fast = state.fast;
        session.ultracode.choice = state.ultracode;
        session.allowed = state.allowed.clone();
        session.allowed_dirs = state.allowed_dirs.clone();
        session.agents = state.agents.clone();
        session.background = state.background.clone();
        session.queue = state.queue.clone();
        session.carried = state.carried.clone();
        // Requests made after the chat was kept last have numbers too.
        session.next_request = state.next_request + 1000;
        if !commands.is_empty() {
            session.commands = commands.clone();
        }
        if !models.is_empty() {
            session.models = models.clone();
        }
        let works = session.at_work();
        if let Some(link) = &mut session.link {
            link.heard = Some(head.modified());
            link.at = state.at;
            link.written = state.written.clone();
            link.early = state.early.clone();
            link.kept = LastKept {
                mark: Some(session.thread.change_mark()),
                revision: session.thread.revision(),
                state: state.clone(),
                head,
                commands,
                models,
                ..LastKept::default()
            };
        }
        let runs_in = state.runs_in.filter(|_| session.remote.is_some());
        let over = session.there().is_some_and(|there| there.over.is_some());
        match runs_in {
            Some(id) if works && !over && state.reached && agent == Agent::Claude => {
                session.initialize_request = state.initialize_request;
                session.take_up_there(id, note);
            }
            runs_in => {
                if let (Some(id), Some(remote)) = (runs_in, &session.remote) {
                    let machine = remote.machine.clone();
                    let ending = std::thread::spawn(move || end_session(&machine, &id));
                    if let Some(link) = &mut session.link {
                        link.ending = Some(ending);
                    }
                }
                session.cut_short(state.reached, now);
            }
        }
        session
    }

    /// Takes up Claude Code in its session `id`, from where the chat is.
    fn take_up_there(&mut self, id: String, note: &str) {
        if let Some(remote) = &mut self.remote {
            remote.session = Some(id);
        }
        let Some(link) = &mut self.link else {
            return;
        };
        link.begin(false);
        link.takes_up = Some(note.to_owned());
        let at = link.at;
        self.process = Process::take_up_at(self.spawn_options(), at, self.signal.clone());
    }

    /// The chat was at work when Glint closed, and nothing of that can be taken up. A message the
    /// machine was not given goes yet; a turn it was at was cut.
    fn cut_short(&mut self, reached: bool, now: Instant) {
        if !reached || self.agent == Agent::Codex {
            self.take_unsent_back(true, now);
        }
        if let Some(link) = &mut self.link {
            link.begin(true);
        }
        self.agents.clear();
        self.background = None;
        if self.thread.is_working(now) {
            let cut = match self.remote {
                Some(_) => format!("{} stopped when Glint closed.", self.agent.product()),
                None => self.no_machine(),
            };
            self.thread.process_exited(Some(cut), now);
        }
        self.changed_now();
    }

    /// Where the chat works on another machine; `None` for a chat here, or a task's.
    pub fn there(&self) -> Option<&There> {
        self.link.as_ref().map(|link| &link.there)
    }

    /// The chat's worktree on the other machine is over: its record says so from now on.
    pub fn worktree_there_is(&mut self, over: Over) {
        if let Some(link) = &mut self.link {
            link.there.over = Some(over);
            self.changed_now();
        }
    }

    /// The record of a chat on another machine.
    pub fn record(&self) -> Option<&Record> {
        self.link.as_ref().map(|link| &link.record)
    }

    /// While the machine the chat works on does not answer, the time the chat is as of.
    pub fn machine_away(&self) -> Option<SystemTime> {
        self.link.as_ref()?.away
    }

    /// Whether the chat holds one of the places of its machine: its agent runs there, or is being
    /// started.
    pub fn holds_a_place(&self) -> bool {
        self.link.is_some() && (self.process.is_some() || self.codex.is_some())
    }

    /// Gives the place on the machine back: a chat with nothing to do there needs no agent. The
    /// next message starts it again, in the same conversation. `false`: there is something to do,
    /// or nothing runs.
    pub fn give_place_back(&mut self) -> bool {
        let busy = self.at_work()
            || self.machine_away().is_some()
            || self.queue.waits()
            || self.side.waiting().is_some()
            || !self.thread.pending_permissions().is_empty();
        if busy || !self.holds_a_place() {
            return false;
        }
        self.drop_process();
        self.drop_codex();
        self.initialize_request = None;
        self.mode_request = None;
        self.changed_now();
        true
    }

    /// Whether the agent does anything by itself: a turn, a workflow, or subagents in the
    /// background.
    fn at_work(&self) -> bool {
        self.is_working() || self.has_background_agents()
    }

    // ----- what goes there -----

    /// Writes `line` to Claude Code; it carries `message` of the person's if it does.
    pub(super) fn tell(&mut self, line: String, message: Option<EntryId>) {
        let line = match &mut self.link {
            Some(link) if self.process.is_some() => link.written.push(line, message),
            _ => Some(line),
        };
        if let (Some(process), Some(line)) = (&self.process, line) {
            process.send(line);
        }
        self.changed_now();
    }

    /// Codex's server is given the message `entry`: until the machine is reached it is still the
    /// chat's.
    pub(super) fn given_to_codex(&mut self, entry: Option<EntryId>) {
        if let Some(link) = &mut self.link
            && !link.reached
        {
            link.early.extend(entry);
        }
        self.changed_now();
    }

    /// Why no message can go now, where the chat's machine is the reason.
    pub(super) fn waits_for_machine(&self) -> bool {
        self.link
            .as_ref()
            .is_some_and(|link| link.away.is_some() || self.remote.is_none())
    }

    /// Queues a message for when the machine answers again. Returns its number.
    pub(super) fn send_when_back(&mut self, text: &str, attachments: &[Attachment]) -> Went {
        let id = self.queue.push_unheld(text, attachments);
        if self.remote.is_none() {
            let words = self.no_machine();
            self.thread.push_notice(Level::Error, words);
        }
        self.changed_now();
        Went::Queued(id)
    }

    /// What the chat says when its machine was taken out of `glint.machines`.
    fn no_machine(&self) -> String {
        let name = self.there().map_or("", |there| there.name.as_str());
        format!("{name} is no longer among Glint's machines.")
    }

    /// The messages the machine was not given go back to the front of the queue, as the person wrote
    /// them. With `goes` they go again by themselves, else when the person says so. Returns whether
    /// there were any.
    fn take_unsent_back(&mut self, goes: bool, now: Instant) -> bool {
        let Some(link) = &mut self.link else {
            return false;
        };
        let mut unsent = link.written.take_messages();
        unsent.append(&mut link.early);
        let mut any = false;
        for entry in unsent.into_iter().rev() {
            let Some((text, attachments)) = self.thread.take_back(entry, now) else {
                continue;
            };
            if let Some((_, history)) = self.carried_sent.take_if(|(sent, _)| *sent == entry) {
                self.carried = Some(history);
            }
            let id = self.queue.push_front(&text, &attachments);
            if goes {
                self.queue.unhold(id);
            }
            any = true;
        }
        if any && !goes {
            self.queue.hold();
        }
        any
    }

    /// The person stopped a turn the machine knows nothing of yet: it never starts. Returns whether
    /// it was one.
    pub(super) fn stop_unsent(&mut self, now: Instant) -> bool {
        let Some(link) = &mut self.link else {
            return false;
        };
        if link.reached || !link.fresh {
            return false;
        }
        link.written.take_messages();
        link.early.clear();
        if self.agent == Agent::Codex {
            // It holds the message already.
            self.drop_codex();
        }
        self.thread.interrupt_requested();
        self.thread
            .apply(Incoming::Result(TurnResult::default()), now);
        self.changed_now();
        true
    }

    // ----- what comes from there -----

    /// The agent said something: the chat is past the last place it was told of.
    pub(super) fn heard_agent(&mut self) {
        if let Some(link) = &mut self.link {
            link.settled = false;
        }
    }

    /// The link's helper said how the session stands.
    pub(super) fn link_said(&mut self, note: LinkNote, now: Instant) {
        let Some(link) = &mut self.link else {
            return;
        };
        link.kept.stale = true;
        match note {
            LinkNote::On => {
                link.reached = true;
                link.away = None;
                link.heard = None;
                link.early.clear();
                link.kept.urgent = true;
                if let Some(note) = link.takes_up.take() {
                    self.push_note(Level::Info, note);
                    self.read_settings();
                }
            }
            LinkNote::Away => {
                let heard = link.heard.take().unwrap_or_else(SystemTime::now);
                link.away.get_or_insert(heard);
                link.kept.urgent = true;
                if link.fresh && !link.reached && self.take_unsent_back(true, now) {
                    self.start_again_without();
                }
            }
            LinkNote::At(at) => {
                link.at = at;
                link.settled = true;
            }
            LinkNote::Took(bytes) => {
                for rest in link.written.took(bytes) {
                    if let Some(process) = &self.process {
                        process.send_bytes(rest);
                    }
                }
            }
            LinkNote::Gone => link.gone = true,
        }
    }

    /// Codex's server was given a message that the queue has again: another one, which knows
    /// nothing of it, waits for the machine.
    fn start_again_without(&mut self) {
        if self.agent != Agent::Codex {
            return;
        }
        let away = self.machine_away();
        self.codex = None;
        self.ensure_started();
        if let Some(link) = &mut self.link {
            link.away = away;
        }
    }

    /// The helper of this chat's session ended, with `code` and what it and the agent wrote to
    /// stderr. Returns what the chat has to say about it; `None` when nothing was lost.
    pub(super) fn link_ended(
        &mut self,
        code: Option<i32>,
        stderr: &str,
        now: Instant,
    ) -> Option<String> {
        let agent = self.agent.product();
        let link = self.link.as_mut()?;
        let machine = link.there.name.clone();
        let (gone, refused) = (link.gone, link.fresh && !link.reached);
        let lost = gone || refused || matches!(code, Some(SSH_FAILED | VERSIONS_DIFFER));
        // Its session is over there, or was never started: nothing is left to end.
        if let Some(remote) = &mut self.remote
            && (gone || refused || !lost)
        {
            remote.session = None;
        }
        let back = lost && self.take_unsent_back(false, now);
        let cut = self.at_work();
        if gone {
            return (back || cut).then(|| {
                format!("{agent}'s session on {machine} ended while the connection was down.")
            });
        }
        if lost {
            return Some(match code {
                Some(VERSIONS_DIFFER) => Error::VersionsDiffer(stderr.to_owned()).to_string(),
                _ if stderr.is_empty() => format!("Lost {machine}."),
                _ => stderr.to_owned(),
            });
        }
        let named = code.map_or("signal".to_string(), |code| format!("code {code}"));
        (code != Some(0) || cut).then(|| match stderr {
            "" => format!("{agent} exited ({named})."),
            _ => format!("{agent} exited ({named}).\n{stderr}"),
        })
    }

    // ----- the session there -----

    /// The agent is about to be started: in a session of its own, whose name no other has had.
    /// Returns the end of the one before, which the start waits for: together they could be more
    /// than the machine takes.
    pub(super) fn begins_there(&mut self) -> Option<JoinHandle<()>> {
        let link = self.link.as_mut()?;
        link.begin(true);
        if let Some(remote) = &mut self.remote {
            remote.session = Some(link.record.session());
        }
        let ending = link.ending.take();
        self.changed_now();
        ending
    }

    /// The agent `helper` carries was let go of: its session there ends too.
    pub(super) fn ends_there(&mut self, helper: Helper) {
        let Some(link) = &mut self.link else {
            return;
        };
        link.begin(true);
        let Some(remote) = &mut self.remote else {
            return;
        };
        let Some(id) = remote.session.take() else {
            return;
        };
        let machine = remote.machine.clone();
        let before = link.ending.take();
        link.ending = Some(std::thread::spawn(move || {
            if let Some(before) = before {
                before.join().ok();
            }
            helper(HELPER_ENDS_WITHIN);
            end_session(&machine, &id);
        }));
        self.changed_now();
    }

    // ----- the record -----

    /// Something changed that the record keeps as soon as it can: with the next
    /// [`pump`](Self::pump).
    pub(super) fn changed_now(&mut self) {
        if let Some(link) = &mut self.link {
            link.kept.stale = true;
            link.kept.urgent = true;
            self.signal.notify();
        }
    }

    /// The agent said something: the record follows, at once when a turn that `ran` is over.
    pub(super) fn moved_on(&mut self, ran: bool) {
        let over = ran && !self.thread.is_running();
        if let Some(link) = &mut self.link {
            link.kept.stale = true;
            link.kept.urgent |= over;
        }
    }

    /// Keeps what the chat has come to, if it is time to.
    pub(super) fn keep(&mut self, now: Instant) {
        let Some(link) = &mut self.link else {
            return;
        };
        if !link.kept.stale || !link.settled {
            return;
        }
        let since = link
            .kept
            .when
            .map(|when| now.saturating_duration_since(when));
        if let Some(since) = since.filter(|since| !link.kept.urgent && *since < KEPT_EVERY) {
            if link.kept.due.is_none_or(|due| due <= now) {
                let left = KEPT_EVERY.saturating_sub(since);
                link.kept.due = Some(now + left);
                self.signal.notify_after(left);
            }
            return;
        }
        self.keep_all(now);
    }

    /// Keeps a chat on another machine as it stands, before Glint closes;
    /// [`crate::remote_chat::flush`] waits until that is on the disk.
    pub fn keep_now(&mut self, now: Instant) {
        if self.link.is_some() {
            self.changed_now();
            self.pump(now);
        }
    }

    fn keep_all(&mut self, now: Instant) {
        let runs_in = self
            .remote
            .as_ref()
            .filter(|_| self.holds_a_place())
            .and_then(|remote| remote.session.clone());
        let busy = self.at_work();
        let session = self.session_id().map(str::to_owned);
        let Some(link) = &mut self.link else {
            return;
        };
        let state = State {
            runs_in: runs_in.clone(),
            reached: link.reached || !link.fresh,
            at: link.at,
            written: link.written.clone(),
            early: link.early.clone(),
            resume: self.resume.clone(),
            mode: self.mode,
            model: self.model.clone(),
            effort: self.effort.clone(),
            fast: self.fast,
            ultracode: self.ultracode.choice,
            allowed: self.allowed.clone(),
            allowed_dirs: self.allowed_dirs.clone(),
            agents: self.agents.clone(),
            background: self.background.clone(),
            queue: self.queue.clone(),
            carried: self.carried.clone(),
            next_request: self.next_request,
            initialize_request: self.initialize_request.clone(),
        };
        let revision = self.thread.revision();
        let said = link.kept.mark.is_none() || revision != link.kept.revision;
        let head = Head {
            agent: self.agent.as_str().to_owned(),
            title: self.thread.title().unwrap_or_default().to_owned(),
            renamed: None,
            there: link.there.clone(),
            folder: self.cwd.clone(),
            profile: self.profile.as_ref().map(|profile| profile.id.clone()),
            session,
            runs_in,
            busy,
            modified: match said {
                true => crate::saved::millis(SystemTime::now()),
                false => link.kept.head.modified,
            },
        };
        let commands = (link.kept.commands != self.commands).then(|| self.commands.clone());
        let models = (link.kept.models != self.models).then(|| self.models.clone());
        link.kept.stale = false;
        link.kept.urgent = false;
        // The person's title is the record's own.
        let known = Head {
            renamed: None,
            ..link.kept.head.clone()
        };
        let new_head = (head != known).then(|| head.clone());
        if said
            || state != link.kept.state
            || new_head.is_some()
            || commands.is_some()
            || models.is_some()
        {
            let commit = Commit::of(
                &self.thread,
                link.kept.mark,
                state.clone(),
                commands,
                models,
            );
            link.record.keep(commit, new_head);
        }
        link.kept.when = Some(now);
        link.kept.mark = Some(self.thread.change_mark());
        link.kept.revision = revision;
        link.kept.state = state;
        link.kept.head = head;
        link.kept.commands.clone_from(&self.commands);
        link.kept.models.clone_from(&self.models);
    }
}

/// Waits so long for a helper that was let go of to end.
pub(super) type Helper = Box<dyn FnOnce(Duration) + Send>;

/// Ends the session `id` on `machine`. One that cannot be ended now is ended when the machine's
/// sessions are looked at next. Blocking.
fn end_session(machine: &glint_platform::remote::Machine, id: &str) {
    if let Err(error) = machine.end_session(id) {
        log::info!("the session {id} was not ended: {error}");
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests;
