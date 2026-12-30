//! A chat going on with the next profile of its agent when a usage limit runs out.
//!
//! When a turn of Claude Code or Codex ends on a limit (`LimitStop`) and another account of the
//! same agent has room ([`glint_agent::switch::next`]), the chat carries its session to that
//! account's folder, restarts its agent there and goes on: the turn's message again when the turn
//! did nothing, else a short note asking the agent to continue. `glint.agent.switchOnLimit` makes
//! that automatic (`on`), a button on the limit card (`ask`), or nothing (`off`). The app's one
//! [`SwitchState`] keeps the setting and what is known of each account: paused, signed out, left by
//! a switch.

use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use glint_agent::switch::{self as core, Account, Key, Known};
use glint_agent::thread::{EntryKind, Level};
use glint_agent::usage::Usage;
use glint_agent::{Agent, Attachment, EntryId, handoff};
use glint_kit::link::Link;
use glint_l10n::{Locale, tr};
use glint_settings::settings::SwitchOnLimit;
use gpui_kit::{
    App, AppContext as _, Context, Global, InteractiveElement as _, IntoElement,
    ParentElement as _, Styled as _, Task, WeakEntity, div, prelude::FluentBuilder as _, px,
};

use super::usage::{self, LimitCard};
use super::{AgentEvent, AgentView};
use glint_tools::agents;

/// What a continued turn sends when its turn did something before the limit: resending its message
/// would do the work twice.
pub const CONTINUE_NOTE: &str =
    "The usage limit stopped your last turn. Continue from where you stopped.";

/// The setting and what is known of each account, for every chat.
#[derive(Default)]
pub struct SwitchState {
    mode: Option<SwitchOnLimit>,
    known: Known,
    /// What is known of the accounts on other machines, by the machine's id: a profile is signed
    /// in there on its own.
    there: HashMap<String, Known>,
}

impl Global for SwitchState {}

fn state(cx: &mut App) -> &mut SwitchState {
    cx.default_global::<SwitchState>()
}

/// Takes `glint.agent.switchOnLimit` (the app hands it over when it reads the settings).
pub fn set_mode(mode: SwitchOnLimit, cx: &mut App) {
    state(cx).mode = Some(mode);
}

/// The setting in effect (`on` before the app said).
pub fn mode(cx: &App) -> SwitchOnLimit {
    cx.try_global::<SwitchState>()
        .and_then(|state| state.mode)
        .unwrap_or_default()
}

/// Takes the paused accounts of `glint.agent.profiles` (the app hands them over when it
/// reads the settings).
pub fn set_paused(paused: Vec<Key>, cx: &mut App) {
    state(cx).known.set_paused(paused);
}

/// What the Agent Profiles page or a chat saw of an account's sign-in.
pub fn note_signed_in(agent: Agent, profile: Option<&str>, signed_in: bool, cx: &mut App) {
    if !glint_agent::profile::has_profiles(agent) {
        return;
    }
    state(cx)
        .known
        .set_signed_in(Key::new(agent, profile), signed_in);
}

/// What is known of every account now.
pub fn known(cx: &App) -> Known {
    cx.try_global::<SwitchState>()
        .map(|state| state.known.clone())
        .unwrap_or_default()
}

/// The account a chat of `agent` on `from` would go on with now, on this machine.
pub fn next_of(agent: Agent, from: Option<&str>, cx: &App) -> Option<Account> {
    next_by(agent, from, &known(cx), &usage::usage(cx), cx)
}

/// [`next_of`] for a chat that goes by `known` and `usage`.
fn next_by(
    agent: Agent,
    from: Option<&str>,
    known: &Known,
    usage: &Usage,
    cx: &App,
) -> Option<Account> {
    core::next(
        agent,
        from,
        &agents::profiles(cx),
        known,
        usage,
        SystemTime::now(),
    )
}

/// The account that frees up first and when, when every one of `agent`'s is spent.
fn earliest_reset(
    agent: Agent,
    from: Option<&str>,
    known: &Known,
    usage: &Usage,
    cx: &App,
) -> Option<(Account, SystemTime)> {
    core::earliest_reset(
        agent,
        from,
        &agents::profiles(cx),
        known,
        usage,
        SystemTime::now(),
    )
}

/// The line that says a chat moved to another account.
fn moved_line(
    from: &str,
    to: &str,
    reset: Option<SystemTime>,
    carried_over: bool,
    locale: Locale,
) -> String {
    let now = SystemTime::now();
    match (reset.filter(|at| *at > now), carried_over) {
        (Some(at), false) => tr!(
            locale,
            "{from} limit used up (resets {time}). Continuing on {to}.",
            from = from,
            time = usage::when(at, now, locale),
            to = to
        ),
        (None, false) => tr!(
            locale,
            "{from} limit used up. Continuing on {to}.",
            from = from,
            to = to
        ),
        (Some(at), true) => tr!(
            locale,
            "{from} limit used up (resets {time}). Continuing on {to} with the conversation carried over.",
            from = from,
            time = usage::when(at, now, locale),
            to = to
        ),
        (None, true) => tr!(
            locale,
            "{from} limit used up. Continuing on {to} with the conversation carried over.",
            from = from,
            to = to
        ),
    }
}

/// A line of the thread that says the chat moved to another account: its old account's
/// name, which links to the Agent Profiles page.
#[derive(Clone, Debug, PartialEq)]
pub struct SwitchLine {
    /// The account the chat left ("Claude · personal").
    pub from: String,
    /// The whole line.
    pub text: String,
}

/// A move under way: the copy runs off the UI thread.
struct Moving {
    to: Account,
    /// The line's entry, which says how it went.
    line: EntryId,
    reset: Option<SystemTime>,
    from: String,
    /// What goes once the agent is on the new account; nothing when its parent stopped it
    /// meanwhile.
    send: Option<Send>,
    _task: Task<()>,
}

/// How a chat's last turn ended ([`AgentView::last_turn`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LastTurn {
    /// The agent did what it was told, as far as it says.
    Done,
    /// The person stopped it.
    Stopped,
    /// The plan's limit stopped the turn with this end, and the chat went on with no other
    /// account.
    Limit(EntryId),
    /// It failed: the error.
    Failed(String),
}

/// What a moved chat sends.
#[derive(Clone, Debug, PartialEq)]
enum Send {
    /// The turn's message again: the turn did nothing before the limit.
    Again(String, Vec<Attachment>),
    /// [`CONTINUE_NOTE`]: the turn did something.
    Continue,
}

/// What the chat keeps of its moves.
#[derive(Default)]
pub(super) struct ChatSwitch {
    /// The limit stops already looked at, by their turn's end.
    seen: HashSet<EntryId>,
    /// The stops that moved the chat: no card is drawn for them.
    moved: HashSet<EntryId>,
    /// The lines of the thread that say a move, by their entry.
    lines: HashMap<EntryId, SwitchLine>,
    /// The messages Glint sent for the person ([`CONTINUE_NOTE`]): drawn as a faint line.
    notes: HashSet<EntryId>,
    moving: Option<Moving>,
    /// What the person sent while the chat was moving: it goes once the move is done, on
    /// the new account, instead of to the spent one.
    held: Vec<(String, Vec<Attachment>)>,
    /// The turn after a move, whose failure to resume carries the history instead: the
    /// turn's message, the account, the line.
    resumed: Option<(EntryId, Send, String, Option<SystemTime>)>,
    /// The chat moved and resumed its session with nothing to send (its parent stopped it): the
    /// next message after this line is the turn `resumed` is about.
    resumes_with_next: Option<(EntryId, String, Option<SystemTime>)>,
}

impl AgentView {
    /// The account the chat runs on.
    fn account(&self) -> Account {
        Account {
            agent: self.session.agent(),
            profile: self.session.profile().cloned(),
        }
    }

    /// Whether `turn_end` (or its error notice) is a limit the chat moved on from: its
    /// line says so, and no card is drawn.
    pub fn limit_moved_on(&self, entry: EntryId) -> bool {
        self.session
            .thread()
            .limit_stop_at(entry)
            .is_some_and(|stop| self.switch.moved.contains(&stop.turn_end))
    }

    /// The line at `entry`, when it says the chat moved to another account.
    pub fn switch_line_at(&self, entry: EntryId) -> Option<&SwitchLine> {
        self.switch.lines.get(&entry)
    }

    /// Whether the message at `entry` is one Glint sent to continue a turn the limit cut.
    pub fn is_continue_note(&self, entry: EntryId) -> bool {
        self.switch.notes.contains(&entry)
    }

    /// Whether the chat is moving to another account now (the copy runs).
    pub fn switching(&self) -> bool {
        self.switch.moving.is_some()
    }

    /// Holds a message sent while the chat is moving; true when it was held.
    pub(super) fn hold_while_moving(&mut self, text: &str) -> bool {
        if self.switch.moving.is_none() {
            return false;
        }
        let attachments = std::mem::take(&mut self.attachments);
        self.switch.held.push((text.to_string(), attachments));
        true
    }

    /// Nothing goes once the chat has moved: the turn's message and what was held meanwhile
    /// are back in the field. Glint's own note is nobody's words, and is dropped.
    pub(super) fn take_moving_back(&mut self, cx: &mut Context<Self>) {
        let send = self
            .switch
            .moving
            .as_mut()
            .and_then(|moving| moving.send.take());
        let again = match send {
            Some(Send::Again(text, attachments)) => Some((text, attachments)),
            Some(Send::Continue) | None => None,
        };
        let held = std::mem::take(&mut self.switch.held);
        for (text, attachments) in again.into_iter().chain(held) {
            self.attachments.extend(attachments);
            self.back_to_field(&text, cx);
        }
    }

    /// Sends what was held while the chat moved, after the move's own message.
    fn send_held(&mut self, cx: &mut Context<Self>) {
        for (text, attachments) in std::mem::take(&mut self.switch.held) {
            let draft = std::mem::replace(&mut self.attachments, attachments);
            self.send(&text, cx);
            self.attachments = draft;
        }
    }

    /// What is known of the accounts where this chat's agent runs.
    fn known(&self, cx: &App) -> Known {
        let Some(remote) = self.session.remote() else {
            return known(cx);
        };
        let there = cx
            .try_global::<SwitchState>()
            .and_then(|state| state.there.get(&remote.id).cloned())
            .unwrap_or_default();
        // The person pauses a profile, not one machine's sign-in to it.
        there.paused_as(&known(cx))
    }

    fn known_mut<'a>(&self, cx: &'a mut App) -> &'a mut Known {
        let state = state(cx);
        match self.session.remote() {
            Some(remote) => state.there.entry(remote.id.clone()).or_default(),
            None => &mut state.known,
        }
    }

    /// Somebody signed in from this chat: its account is not the spent one any more.
    pub(super) fn left_no_more(&mut self, cx: &mut Context<Self>) {
        let key = self.account().key();
        self.known_mut(cx).signed_in_again(&key);
    }

    /// The limit card with what a switch adds: with `ask`, Continue on the next account; with every
    /// account spent, Retry at the earliest reset and on which account.
    pub(super) fn add_switch_to_card(&self, card: &mut LimitCard, cx: &App) {
        let agent = self.session.agent();
        if !core::has_others(agent, &agents::profiles(cx)) || mode(cx) == SwitchOnLimit::Off {
            return;
        }
        let locale = glint_ui::locale(cx);
        let from = self.session.profile().map(|profile| profile.id.as_str());
        let usage = self.known_usage(cx);
        match next_by(agent, from, &self.known(cx), &usage, cx) {
            Some(next) => {
                if mode(cx) == SwitchOnLimit::Ask {
                    card.continue_on =
                        Some(tr!(locale, "Continue on {profile}", profile = next.name()));
                }
            }
            None => {
                if let Some((account, at)) =
                    earliest_reset(agent, from, &self.known(cx), &usage, cx)
                {
                    let now = SystemTime::now();
                    card.resets_at = Some(at);
                    card.retry = Some(tr!(
                        locale,
                        "Retry at {time} on {profile}",
                        time = usage::when(at, now, locale),
                        profile = account.name()
                    ));
                    card.retry_on = Some(account);
                }
            }
        }
    }

    /// After the chat took in what its agent did: a turn that just ended on a limit moves
    /// the chat on (`on`); a turn after a move that could not resume carries the history.
    pub(super) fn pump_switch(&mut self, cx: &mut Context<Self>) {
        // Another account means another Claude Code: a workflow would end with this one, so the
        // move waits for it.
        if self.is_working() || self.switch.moving.is_some() {
            return;
        }
        self.resume_failed(cx);
        let stops: Vec<_> = self
            .session
            .thread()
            .limit_stops()
            .iter()
            .filter(|stop| !self.switch.seen.contains(&stop.turn_end))
            .cloned()
            .collect();
        let Some(last) = stops.last() else {
            return;
        };
        for stop in &stops {
            self.switch.seen.insert(stop.turn_end);
        }
        // Only the stop at the thread's end: an older one was the person's to answer.
        let at_end = self
            .session
            .thread()
            .entries()
            .iter()
            .rev()
            .find(|entry| matches!(entry.kind, EntryKind::TurnEnd(_)))
            .is_some_and(|entry| entry.id == last.turn_end);
        if at_end && mode(cx) == SwitchOnLimit::On {
            self.continue_on_next(last.turn_end, cx);
        }
    }

    /// Continue on the next account (the card's button with `ask`, by itself with `on`):
    /// nothing when no account is left.
    pub fn continue_on_next(&mut self, turn_end: EntryId, cx: &mut Context<Self>) {
        let from = self.session.profile().map(|profile| profile.id.clone());
        let Some(next) = next_by(
            self.session.agent(),
            from.as_deref(),
            &self.known(cx),
            &self.known_usage(cx),
            cx,
        ) else {
            return;
        };
        let send = self.what_to_send(turn_end);
        self.move_to(turn_end, next, send, cx);
    }

    /// What goes on the new account: the turn's message again when the turn did nothing
    /// before the limit — no step, no reply — else [`CONTINUE_NOTE`].
    fn what_to_send(&self, turn_end: EntryId) -> Send {
        let entries = self.session.thread().entries();
        let Some(end) = entries.iter().position(|entry| entry.id == turn_end) else {
            return Send::Continue;
        };
        let Some(start) = entries[..end]
            .iter()
            .rposition(|entry| matches!(entry.kind, EntryKind::User { .. }))
        else {
            return Send::Continue;
        };
        let did = entries[start + 1..end]
            .iter()
            .any(|entry| match &entry.kind {
                EntryKind::Tool(_) => true,
                EntryKind::Text { text, .. } => !text.trim().is_empty(),
                _ => false,
            });
        match (&entries[start].kind, did) {
            (EntryKind::User { text, attachments }, false)
                if !self.switch.notes.contains(&entries[start].id) =>
            {
                Send::Again(text.clone(), attachments.clone())
            }
            _ => Send::Continue,
        }
    }

    /// How the chat's last turn ended, for one who waits for the chat to be done with what it was
    /// told (a task's loop). `None` while it works or will go on by itself: a message waits to go,
    /// subagents work in the background, the chat moves to another account, or waits for a reset.
    pub fn last_turn(&self) -> Option<LastTurn> {
        if self.is_working()
            || self.session.has_background_agents()
            || self.switching()
            || self.retry_waiting().is_some()
            || self.messages_wait()
            || self.setup_holds_messages()
            || !self.queued().is_empty()
        {
            return None;
        }
        let entries = self.session.thread().entries();
        let said = entries
            .iter()
            .rposition(|entry| matches!(entry.kind, EntryKind::User { .. }))?;
        let after = &entries[said + 1..];
        let notice = after.iter().rev().find_map(|entry| match &entry.kind {
            EntryKind::Notice {
                level: Level::Error,
                text,
                ..
            } => Some(text.clone()),
            _ => None,
        });
        let ended = after.iter().rev().find_map(|entry| match &entry.kind {
            EntryKind::TurnEnd(summary) => Some((entry.id, summary)),
            _ => None,
        });
        let Some((id, summary)) = ended else {
            // An agent that exits instead of ending its turn leaves only what it said.
            return notice.map(LastTurn::Failed);
        };
        Some(if summary.stopped {
            LastTurn::Stopped
        } else if self.session.thread().limit_stop_at(id).is_some() {
            LastTurn::Limit(id)
        } else if let Some(error) = &summary.error {
            LastTurn::Failed(match notice {
                Some(notice) if error.trim().is_empty() => notice,
                _ => error.clone(),
            })
        } else {
            LastTurn::Done
        })
    }

    /// Goes on with the turn that failed: its message again when it did nothing, else
    /// [`CONTINUE_NOTE`].
    pub fn go_on(&mut self, cx: &mut Context<Self>) {
        let send = match self.last_turn_end() {
            Some(turn_end) => self.what_to_send(turn_end),
            None => Send::Continue,
        };
        self.send_moved(&send, cx);
    }

    /// Goes on with the turn the plan's limit stopped once it resets, on the account that
    /// frees up first, and says when. `None` when nobody knows that. Unlike the card's Retry
    /// it needs no one to press it, and it works with the limits' card off too.
    pub fn go_on_at_reset(&mut self, cx: &mut Context<Self>) -> Option<SystemTime> {
        let turn_end = self.last_turn_end()?;
        let agent = self.session.agent();
        let from = self.session.profile().map(|profile| profile.id.clone());
        let usage = self.known_usage(cx);
        let others = mode(cx) != SwitchOnLimit::Off
            && core::has_others(agent, &agents::profiles(cx))
            && next_by(agent, from.as_deref(), &self.known(cx), &usage, cx).is_none();
        let first = others
            .then(|| earliest_reset(agent, from.as_deref(), &self.known(cx), &usage, cx))
            .flatten();
        let (account, at) = match first {
            Some((account, at)) => (Some(account), at),
            None => {
                let stop = self.session.thread().limit_stop_at(turn_end)?;
                (None, stop.window.as_ref()?.resets_at?)
            }
        };
        self.wait_for_reset(at, cx, move |this, cx| {
            let send = this.what_to_send(turn_end);
            match account.filter(|account| *account != this.account()) {
                Some(account) => this.move_to(turn_end, account, send, cx),
                None => {
                    this.send_moved(&send, cx);
                }
            }
        });
        Some(at)
    }

    fn last_turn_end(&self) -> Option<EntryId> {
        self.session
            .thread()
            .entries()
            .iter()
            .rev()
            .find(|entry| matches!(entry.kind, EntryKind::TurnEnd(_)))
            .map(|entry| entry.id)
    }

    /// Moves the chat to `to` after the limit stop at `turn_end`, then sends `send`.
    fn move_to(&mut self, turn_end: EntryId, to: Account, send: Send, cx: &mut Context<Self>) {
        if self.switch.moving.is_some() || self.is_working() {
            return;
        }
        let from = self.account();
        let stop = self.session.thread().limit_stop_at(turn_end).cloned();
        let reset = stop
            .as_ref()
            .and_then(|stop| stop.window.as_ref())
            .and_then(|window| window.resets_at);
        // The account just left is spent until its reset, so a chain never comes back.
        let now = SystemTime::now();
        if stop.is_some() {
            self.known_mut(cx).left(from.key(), reset, now);
            self.switch.moved.insert(turn_end);
            // Its card gives way to a line: the row is measured again.
            self.remeasure_entry(turn_end, cx);
        }
        self.cancel_retry();
        let locale = glint_ui::locale(cx);
        let line_text = moved_line(&from.name(), &to.name(), reset, false, locale);
        let line = self.session.push_note(Level::Info, line_text.clone());
        self.switch.lines.insert(
            line,
            SwitchLine {
                from: from.name(),
                text: line_text,
            },
        );
        // Claude Code's transcript is copied into the new folder off the UI thread;
        // Codex's rollout file is read where it is.
        let carry = match (self.session.agent(), self.session.session_id()) {
            (Agent::Claude, Some(session)) => {
                let session = session.to_string();
                let cwd = self.session.cwd().to_path_buf();
                let old = from.profile.clone();
                let new = to.profile.clone();
                Some(cx.background_spawn(async move {
                    core::carry_claude(&session, &cwd, old.as_ref(), new.as_ref()).map(|_| ())
                }))
            }
            _ => None,
        };
        let task = cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let carried = match carry {
                Some(copy) => copy.await.map_err(anyhow::Error::from),
                None => Ok(()),
            };
            this.update(cx, |this, cx| this.moved(carried, cx)).ok();
        });
        self.switch.moving = Some(Moving {
            to,
            line,
            reset,
            from: from.name(),
            send: Some(send),
            _task: task,
        });
        cx.notify();
    }

    /// The copy is done (or failed): the agent goes on with the new account.
    fn moved(&mut self, carried: anyhow::Result<()>, cx: &mut Context<Self>) {
        let Some(moving) = self.switch.moving.take() else {
            return;
        };
        let resumes = match self.session.agent() {
            Agent::Claude => carried.is_ok() && self.session.session_id().is_some(),
            Agent::Codex => self.session.rollout_path().is_some(),
            _ => false,
        };
        if let Err(error) = &carried {
            log::warn!("agent chat: the session was not carried to the next profile: {error}");
        }
        let went = if resumes {
            self.session
                .move_to_profile(moving.to.profile.clone(), None)
        } else {
            self.carry_history_to(&moving, cx)
        };
        if !went {
            // The move did not happen: what was held goes where the chat is.
            self.send_held(cx);
            return;
        }
        // The chat is the new account's from here on: its label, meter and saved state.
        self.take_profile(moving.to.profile.clone(), false, cx);
        self.switch.resumes_with_next = None;
        match moving.send {
            Some(send) => {
                if let Some(message) = self.send_moved(&send, cx)
                    && resumes
                {
                    self.switch.resumed = Some((message, send, moving.from, moving.reset));
                }
            }
            None if resumes => {
                self.switch.resumes_with_next = Some((moving.line, moving.from, moving.reset));
            }
            None => {}
        }
        self.send_held(cx);
        cx.emit(AgentEvent::TitleChanged);
        cx.notify();
    }

    /// The handoff, on the new account: a session of its own there, with the history in front of
    /// the next message; the line says so.
    fn carry_history_to(&mut self, moving: &Moving, cx: &mut Context<Self>) -> bool {
        let id = self
            .session
            .session_id()
            .map(str::to_string)
            .unwrap_or_else(|| format!("switch-{}", cx.entity_id().as_u64()));
        let file = handoff::file_in(&handoff::folder(), &id);
        let product = self.session.agent().product();
        let entries = self.session.thread().entries();
        let history = handoff::prepare(entries, product, &file).history;
        let transcript = handoff::transcript(entries, product, "Chat");
        cx.background_spawn(async move {
            if let Err(error) = handoff::write(&file, &transcript) {
                log::warn!("agent chat: the carried-over chat was not written: {error}");
            }
        })
        .detach();
        if !self
            .session
            .move_to_profile_afresh(moving.to.profile.clone(), history)
        {
            return false;
        }
        let text = moved_line(
            &moving.from,
            &moving.to.name(),
            moving.reset,
            true,
            glint_ui::locale(cx),
        );
        self.session
            .set_note(moving.line, Level::Info, text.clone());
        if let Some(line) = self.switch.lines.get_mut(&moving.line) {
            line.text = text;
        }
        true
    }

    /// Sends what goes after a move; returns the message's entry.
    fn send_moved(&mut self, send: &Send, cx: &mut Context<Self>) -> Option<EntryId> {
        let before = self.session.thread().last_message();
        match send {
            Send::Again(text, attachments) => {
                // The message goes with its own files; a draft's stay in the field.
                let text = self.told_again(text, cx);
                let draft = std::mem::replace(&mut self.attachments, attachments.clone());
                self.send(&text, cx);
                let left = std::mem::take(&mut self.attachments);
                self.attachments = draft;
                self.attachments.extend(left);
            }
            Send::Continue => {
                let draft = std::mem::take(&mut self.attachments);
                self.send(CONTINUE_NOTE, cx);
                self.attachments = draft;
            }
        }
        // A send can stop short of adding a message (a removed worktree, a held draft):
        // then nothing new is marked as the note.
        let message = self
            .session
            .thread()
            .last_message()
            .filter(|message| Some(*message) != before)?;
        if *send == Send::Continue {
            self.switch.notes.insert(message);
        }
        Some(message)
    }

    /// The first turn after a move that resumed the session: when it failed at once, with nothing
    /// done and no limit, the session did not resume there; the chat goes on with the history
    /// carried instead.
    fn resume_failed(&mut self, cx: &mut Context<Self>) {
        if let Some((line, from, reset)) = &self.switch.resumes_with_next {
            let next = self.session.thread().entries().iter().find_map(|entry| {
                let EntryKind::User { text, attachments } = &entry.kind else {
                    return None;
                };
                let send = Send::Again(text.clone(), attachments.clone());
                (entry.id > *line).then_some((entry.id, send))
            });
            if let Some((message, send)) = next {
                self.switch.resumed = Some((message, send, from.clone(), *reset));
                self.switch.resumes_with_next = None;
            }
        }
        let Some((message, _, _, _)) = &self.switch.resumed else {
            return;
        };
        let message = *message;
        let entries = self.session.thread().entries();
        let Some(start) = entries.iter().position(|entry| entry.id == message) else {
            self.switch.resumed = None;
            return;
        };
        let end = entries[start..]
            .iter()
            .find(|entry| matches!(entry.kind, EntryKind::TurnEnd(_)));
        // Claude Code that cannot find the session exits instead of ending a turn: the
        // turn is over, with an error notice and no turn end.
        let exited = end.is_none()
            && !self.session.thread().is_running()
            && entries[start..].iter().any(|entry| {
                matches!(
                    entry.kind,
                    EntryKind::Notice {
                        level: Level::Error,
                        ..
                    }
                )
            });
        if end.is_none() && !exited {
            return;
        }
        let ended_in_error = match end {
            Some(end) => {
                matches!(&end.kind, EntryKind::TurnEnd(summary) if summary.error.as_deref().is_some_and(|error| !error.is_empty()))
                    && self.session.thread().limit_stop_at(end.id).is_none()
            }
            None => exited,
        };
        let failed = ended_in_error && !entries[start..].iter().any(|entry| {
            matches!(&entry.kind, EntryKind::Tool(_))
                || matches!(&entry.kind, EntryKind::Text { text, .. } if !text.trim().is_empty())
        });
        let Some((_, send, from, reset)) = self.switch.resumed.take() else {
            return;
        };
        if !failed {
            return;
        }
        let to = self.account();
        let locale = glint_ui::locale(cx);
        let text = moved_line(&from, &to.name(), reset, true, locale);
        let line = self.session.push_note(Level::Info, text.clone());
        self.switch.lines.insert(line, SwitchLine { from, text });
        let id = self
            .session
            .session_id()
            .map(str::to_string)
            .unwrap_or_else(|| format!("switch-{}", cx.entity_id().as_u64()));
        let file = handoff::file_in(&handoff::folder(), &id);
        let product = self.session.agent().product();
        let entries = self.session.thread().entries();
        let history = handoff::prepare(entries, product, &file).history;
        // The history names the whole chat's file, so the file is written too.
        let transcript = handoff::transcript(entries, product, "Chat");
        cx.background_spawn(async move {
            if let Err(error) = handoff::write(&file, &transcript) {
                log::warn!("agent chat: the carried-over chat was not written: {error}");
            }
        })
        .detach();
        if self.session.move_to_profile_afresh(to.profile, history) {
            self.send_moved(&send, cx);
        }
    }

    /// A new chat (or a role's, or Continue in) whose account is spent starts on the next one, with
    /// `on`, and its first line says so. Called before its first message.
    pub(super) fn start_off_spent(&mut self, cx: &mut Context<Self>) {
        if mode(cx) != SwitchOnLimit::On
            || self.session.session_id().is_some()
            || self
                .session
                .thread()
                .entries()
                .iter()
                .any(|entry| matches!(entry.kind, EntryKind::User { .. }))
        {
            return;
        }
        let agent = self.session.agent();
        let from = self.account();
        let Some((next, until)) = core::instead_of_spent(
            agent,
            from.id(),
            &agents::profiles(cx),
            &self.known(cx),
            &self.known_usage(cx),
            SystemTime::now(),
        ) else {
            return;
        };
        let locale = glint_ui::locale(cx);
        let text = tr!(
            locale,
            "{from} is used up until {time}; started on {to}.",
            from = from.name(),
            time = usage::when(until, SystemTime::now(), locale),
            to = next.name()
        );
        let line = self.session.push_note(Level::Info, text.clone());
        self.switch.lines.insert(
            line,
            SwitchLine {
                from: from.name(),
                text,
            },
        );
        self.take_profile(next.profile, false, cx);
    }

    /// Retry at the card's time, on another account when the card names one: the chat
    /// moves there first, then sends the turn's message.
    pub(super) fn retry_on(
        &mut self,
        turn_end: EntryId,
        account: Account,
        text: String,
        attachments: Vec<Attachment>,
        cx: &mut Context<Self>,
    ) {
        if account == self.account() {
            let text = self.told_again(&text, cx);
            let draft = std::mem::replace(&mut self.attachments, attachments);
            self.send(&text, cx);
            let left = std::mem::take(&mut self.attachments);
            self.attachments = draft;
            self.attachments.extend(left);
            return;
        }
        self.move_to(turn_end, account, Send::Again(text, attachments), cx);
    }

    /// The line that says the chat moved: the old account's name links to the Agent
    /// Profiles page.
    pub(super) fn render_switch_line(
        &mut self,
        entry: EntryId,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let t = glint_theme::theme(cx).clone();
        let Some(line) = self.switch.lines.get(&entry).cloned() else {
            return div().into_any_element();
        };
        let id = entry.0;
        let chat = cx.entity().downgrade();
        let rest = line.text.strip_prefix(line.from.as_str());
        div()
            .debug_selector(move || format!("agent-switch-line-{id}"))
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.muted)
            .child(glint_ui::icon(
                glint_ui::IconName::Clock,
                px(12.),
                t.text.muted,
            ))
            .map(|row| match rest {
                Some(rest) => row
                    .child(
                        div()
                            .debug_selector(move || format!("agent-switch-from-{id}"))
                            .child(
                                Link::new(("agent-switch-from", id))
                                    .inline(true)
                                    .child(line.from.clone())
                                    .on_click(move |_, _, cx| {
                                        chat.update(cx, |_, cx| cx.emit(AgentEvent::OpenProfiles))
                                            .ok();
                                    }),
                            ),
                    )
                    .child(div().min_w_0().ml(px(-6.)).child(rest.to_string())),
                None => row.child(div().min_w_0().child(line.text.clone())),
            })
            .into_any_element()
    }

    /// A message Glint sent to continue a cut turn: a faint line, not the person's bubble.
    pub(super) fn render_continue_note(
        &mut self,
        entry: EntryId,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let id = entry.0;
        div()
            .debug_selector(move || format!("agent-continue-note-{id}"))
            .w_full()
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.muted)
            .child(tr!(
                locale,
                "The usage limit stopped your last turn. Continue from where you stopped."
            ))
            .into_any_element()
    }
}
