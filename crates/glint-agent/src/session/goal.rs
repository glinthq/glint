//! How a chat's goal ends. Codex says it of its own accord. Claude Code says in its stream only
//! that a goal is not reached yet, so once a turn ends its record is read; where Glint has none to
//! read (another machine), Claude Code is asked with a `/goal` that shows nowhere. Clearing goes
//! the same way: at once in Codex, after the turn in Claude Code.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use super::Session;
use crate::agent::Agent;
use crate::codex;
use crate::goal::{CommandNote, Goal, GoalEvent, GoalLine, GoalRecord, GoalState};
use crate::history;
use crate::process::ProcessEvent;
use crate::protocol::{self, Control, Incoming};
use crate::thread::EntryId;

/// How often the record is read again when a turn ended well and the goal is still set in it,
/// and how long after: the last line may be on its way to the disk.
const READS: u32 = 4;
const READ_AGAIN_AFTER: Duration = Duration::from_millis(150);

/// How long the person's queued messages wait for Claude Code's word on the goal.
const HELD_FOR: Duration = Duration::from_secs(20);

/// Where a chat's goal is on its way to its end.
#[derive(Default)]
pub(super) struct GoalWork {
    /// What the record says, once it is read.
    reading: Option<Receiver<Option<GoalRecord>>>,
    /// A `/goal` or `/goal clear` of Glint's own that Claude Code has yet to answer.
    asked: Option<Asked>,
    /// The person cleared the goal while a turn ran: it goes once that ends.
    clear_waits: bool,
    /// The chat counts as working while the end is found out, which it stops doing after.
    holds: bool,
    /// The name of the last one answered, whose own end is still told of.
    answered: Option<String>,
    /// Claude Code ended before it took a `/goal clear`: it is told once more.
    clears_again: bool,
}

/// A message of Glint's own to Claude Code, which the conversation knows nothing of.
struct Asked {
    /// The name it went with.
    uuid: String,
    clears: bool,
    /// It is the second try of a clear.
    again: bool,
    /// Claude Code is at it: what it says until its result is the answer.
    began: bool,
    answer: Option<GoalLine>,
    since: Instant,
}

/// What happens to a goal the person cleared (see [`Session::goal_clearing`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoalClearing {
    /// It is cleared when the running turn ends, or its round towards the goal does; [`Session::keep_goal`] takes that back.
    AfterTurn,
    /// The agent was told.
    Now,
}

impl Session {
    /// The goal the chat has now: not one that is reached.
    pub fn open_goal(&self) -> Option<&Goal> {
        let goal = self.thread.goal();
        goal.filter(|goal| goal.state != GoalState::Reached)
    }

    /// Clears the chat's goal: at once, or in Claude Code after the running turn, which goes
    /// on. Without a goal a notice says there is none.
    pub fn clear_goal(&mut self, now: Instant) {
        if self.open_goal().is_none() {
            self.thread.push_command_note(CommandNote::NoGoal);
        } else if self.agent == Agent::Codex {
            self.run_command(codex::Command::ClearGoal, "/goal clear", &[], now, None);
        } else if self.goal.asked.as_ref().is_some_and(|asked| asked.clears) {
            // On its way.
        } else if self.thread.is_running()
            || self.goal.reading.is_some()
            || self.goal.asked.is_some()
        {
            self.goal.clear_waits = true;
            self.thread.goal_moved();
        } else {
            self.ask_claude(true);
        }
    }

    /// Takes back a [`clear_goal`](Self::clear_goal) that waits for the turn's end. Returns
    /// whether one did.
    pub fn keep_goal(&mut self) -> bool {
        if self.thread.ends_with_round() {
            return false;
        }
        let waited = std::mem::take(&mut self.goal.clear_waits);
        if waited {
            self.thread.goal_moved();
        }
        waited
    }

    /// Whether the goal is being cleared.
    pub fn goal_clearing(&self) -> Option<GoalClearing> {
        self.open_goal()?;
        if self.goal.clear_waits {
            return Some(if self.thread.ends_with_round() {
                GoalClearing::Now
            } else {
                GoalClearing::AfterTurn
            });
        }
        let asked = self.goal.asked.as_ref();
        asked
            .filter(|asked| asked.clears)
            .map(|_| GoalClearing::Now)
    }

    /// Sets a paused goal of Codex's going again, with the chat's mode. `false`: there is none.
    pub fn resume_goal(&mut self, now: Instant) -> bool {
        let paused = self
            .open_goal()
            .is_some_and(|goal| goal.state == GoalState::Paused);
        if paused && self.agent == Agent::Codex {
            self.run_command(codex::Command::ResumeGoal, "/goal resume", &[], now, None);
            return true;
        }
        false
    }

    /// Whether `text`, typed in a Claude Code chat with a goal, clears it: it goes as
    /// [`clear_goal`](Self::clear_goal) does, not as a message.
    pub fn clears_goal(&self, text: &str) -> bool {
        self.agent == Agent::Claude
            && self.open_goal().is_some()
            && codex::Command::of(text) == Some(codex::Command::ClearGoal)
    }

    /// Claude Code looked, and the goal is not reached: it goes on in the same turn, nine times
    /// in a row at most. If the person cleared the goal, the turn ends here, between two rounds,
    /// so that no other starts; `/goal clear` goes after it.
    pub(super) fn goal_round_over(&mut self) {
        if self.goal.clear_waits
            && self.thread.is_running()
            && !self.thread.is_stopping()
            && self.control(Control::Interrupt).is_some()
        {
            self.thread.end_with_round();
        }
    }

    /// Whether the chat works for its goal though no turn runs: Claude Code goes on by itself
    /// when its background subagents end.
    pub(super) fn goal_works_behind(&self) -> bool {
        self.open_goal().is_some_and(Goal::is_active) && self.has_background_agents()
    }

    /// Whether the queued messages wait until the end of the goal is known, or it is cleared.
    pub(super) fn goal_holds_queue(&self) -> bool {
        let asked = self.goal.asked.as_ref();
        self.goal.reading.is_some() || asked.is_some_and(|asked| asked.since.elapsed() < HELD_FOR)
    }

    /// The file Claude Code records this chat in; `None` where Glint cannot read it.
    fn record(&self) -> Option<PathBuf> {
        if self.remote.is_some() {
            return None;
        }
        let folder = history::project_dir_of(self.profile.as_ref(), &self.cwd)?;
        Some(folder.join(format!("{}.jsonl", self.session_id()?)))
    }

    /// A turn of Claude Code ended. `stopped`: by the person, after which the goal is still set.
    pub(super) fn goal_after_turn(&mut self, stopped: bool, now: Instant) {
        if self.open_goal().is_none() {
            self.goal.clear_waits = false;
            return;
        }
        if stopped {
            self.goal_still_set(now);
            return;
        }
        // One still being read may say how it stood before this turn: it is read anew.
        match self.record() {
            Some(record) => self.read_goal(record, now),
            None => self.ask_goal(now),
        }
    }

    /// The chat counts as working while the goal's end is found out: it does not read as
    /// finished a moment before "Goal reached". Not after a turn that failed or was stopped:
    /// what the person writes then would wait in the queue, which goes on only after a good one.
    fn hold_for_goal(&mut self, now: Instant) {
        if self.thread.goes_on_until().is_none()
            && !self.thread.is_running()
            && self.thread.last_turn_went_well()
        {
            self.goal.holds = true;
            self.thread.goal_goes_on(now);
        }
    }

    /// The chat no longer counts as working for the goal's sake.
    pub(super) fn let_go_of_goal(&mut self) {
        if std::mem::take(&mut self.goal.holds) {
            self.thread.goal_waits();
        }
    }

    /// Reads the record off the thread that draws.
    fn read_goal(&mut self, record: PathBuf, now: Instant) {
        let (sender, receiver) = mpsc::channel();
        let signal = self.signal.clone();
        let reads = if self.thread.last_turn_went_well() {
            READS
        } else {
            1
        };
        std::thread::spawn(move || {
            let mut last = None;
            for read in 0..reads {
                if read > 0 {
                    std::thread::sleep(READ_AGAIN_AFTER);
                }
                last = match history::last_goal(&record) {
                    Ok(last) => last,
                    Err(error) => {
                        log::debug!("claude: {} was not read: {error}", record.display());
                        None
                    }
                };
                if last.as_ref().is_none_or(|last| !last.is_set()) {
                    break;
                }
            }
            // The chat may have been closed meanwhile.
            sender.send(last).ok();
            signal.notify();
        });
        self.goal.reading = Some(receiver);
        self.hold_for_goal(now);
    }

    /// Takes what the record says, once it is read. Returns whether it was.
    pub(super) fn pump_goal(&mut self, now: Instant) -> bool {
        let Some(reading) = &self.goal.reading else {
            return false;
        };
        let last = match reading.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Ok(last) => last,
            Err(TryRecvError::Disconnected) => None,
        };
        self.goal.reading = None;
        match last {
            Some(last) if last.is_set() => {
                self.thread.goal_named(&last.goal);
                self.goal_still_set(now);
            }
            Some(last) => {
                self.goal.clear_waits = false;
                self.let_go_of_goal();
                self.thread.goal_over(last);
            }
            None => self.ask_goal(now),
        }
        true
    }

    /// The turn is over and the goal is not: it waits for the person's next message, or goes,
    /// if they cleared it.
    fn goal_still_set(&mut self, now: Instant) {
        self.let_go_of_goal();
        // A message the agent took meanwhile has its turn first.
        if self.goal.clear_waits && !self.thread.is_running() {
            self.goal.clear_waits = false;
            self.ask_claude(true);
            self.hold_for_goal(now);
        }
        self.thread.goal_moved();
    }

    /// The person set another goal: what was to be found out, or done, was of the one before.
    pub(super) fn goal_set_anew(&mut self) {
        self.goal.reading = None;
        self.goal.clear_waits = false;
        self.let_go_of_goal();
    }

    /// Claude Code ended by itself, and maybe the turn with it: the goal stays in the record.
    /// One the person cleared goes with a new process, unless none can start.
    pub(super) fn goal_after_exit(&mut self, now: Instant) {
        if self.lost || self.start_failed {
            self.goal.clear_waits = false;
        }
        if self.goal.clear_waits {
            self.goal_still_set(now);
        }
    }

    /// Asks Claude Code how the goal stands, or clears it if the person wants that.
    fn ask_goal(&mut self, now: Instant) {
        self.let_go_of_goal();
        if self.thread.is_running() || self.goal.asked.is_some() {
            return;
        }
        let clears = std::mem::take(&mut self.goal.clear_waits);
        self.ask_claude(clears);
        self.hold_for_goal(now);
    }

    fn ask_claude(&mut self, clears: bool) {
        self.ensure_started();
        let again = std::mem::take(&mut self.goal.clears_again);
        let uuid = protocol::message_uuid();
        if let Some(process) = &self.process {
            let words = if clears { "/goal clear" } else { "/goal" };
            process.send(protocol::user_line(words, &[], &uuid));
            self.goal.asked = Some(Asked {
                uuid,
                clears,
                again,
                began: false,
                answer: None,
                since: Instant::now(),
            });
            self.thread.goal_moved();
        }
    }

    /// Takes a message of Claude Code's that belongs to Glint's own question. `None`: it did.
    pub(super) fn not_of_goal(
        &mut self,
        event: ProcessEvent,
        now: Instant,
    ) -> Option<ProcessEvent> {
        let ProcessEvent::Message(message) = &event else {
            return Some(event);
        };
        // The question's last word comes after its result, when nobody asks any more.
        if let Incoming::Lifecycle { message, .. } = message
            && self.goal.answered.as_ref() == Some(message)
        {
            return None;
        }
        let Some(asked) = &mut self.goal.asked else {
            return Some(event);
        };
        let idle = !self.thread.is_running();
        match message {
            Incoming::Lifecycle { message, state } if *message == asked.uuid => {
                asked.began |= state == "started";
                None
            }
            // One that does not say what it is at has begun with this when nothing else runs.
            // A fork's session starts here: its name is the chat's.
            Incoming::Init(init) if asked.began || idle => {
                self.thread.session_named(&init.session_id);
                None
            }
            Incoming::Goal(line) if asked.began || idle => {
                asked.answer = Some(line.clone());
                None
            }
            Incoming::Result(result)
                if result.answered.contains(&asked.uuid)
                    || (result.answered.is_empty()
                        && result.local_command.as_deref() == Some("goal")) =>
            {
                self.goal.answered = Some(asked.uuid.clone());
                if let Some(asked) = self.goal.asked.take() {
                    self.goal_question_answered(asked, now);
                }
                None
            }
            _ => Some(event),
        }
    }

    fn goal_question_answered(&mut self, asked: Asked, now: Instant) {
        self.let_go_of_goal();
        let goal = self.open_goal().map(|goal| goal.text.clone());
        match asked.answer {
            Some(line @ GoalLine::Is { .. }) => self.thread.goal_answered(line),
            Some(line @ GoalLine::Cleared(_)) => self.thread.goal_told(line),
            // It ended by itself, and only the turn that did it can tell why.
            Some(GoalLine::None) if goal.is_some() => {
                let after_error = self.thread.last_failure();
                self.thread.goal_over(GoalRecord {
                    goal: goal.unwrap_or_default(),
                    event: match after_error {
                        Some(_) => GoalEvent::Cleared,
                        None => GoalEvent::Ended,
                    },
                    after_error,
                });
            }
            _ => {}
        }
        if self.open_goal().is_none() {
            self.goal.clear_waits = false;
        }
        self.goal_still_set(now);
    }

    /// Claude Code is gone, and with it what it was asked. The goal is in its record. A clear it
    /// did not get to waits for the next process, once: one that ends each time is not
    /// started forever.
    pub(super) fn goal_process_ended(&mut self) {
        if let Some(asked) = self.goal.asked.take() {
            if asked.clears && !asked.again {
                self.goal.clear_waits = true;
                self.goal.clears_again = true;
            }
            self.let_go_of_goal();
            self.thread.goal_moved();
        }
        self.goal.answered = None;
    }

    /// The agent was let go of, and nothing runs that a clear could wait for; or the chat went
    /// back, and what was asked was of the session before.
    pub(super) fn goal_let_be(&mut self) {
        self.goal = GoalWork::default();
    }

    /// Shows a goal, and that it is being cleared, with no agent running (screenshots).
    pub fn stand_in_goal(&mut self, goal: Goal, cleared: bool) {
        self.thread.set_goal(Some(goal));
        self.goal.clear_waits = cleared;
    }

    /// Takes the message `shown` out of the conversation, and clears the goal it asked to.
    pub(super) fn clear_goal_shown(&mut self, shown: Option<EntryId>, now: Instant) {
        if let Some(shown) = shown {
            self.thread.remove_entry(shown);
        }
        self.clear_goal(now);
    }
}
