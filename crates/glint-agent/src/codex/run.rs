//! How the commands of a Codex chat run: a compaction, a review and a goal as requests of the
//! protocol, the turns Codex starts by itself for a goal, and the chat's rights holding for all of
//! them.
//!
//! Neither `review/start` nor a goal's turns take a sandbox or an approval policy: they run with
//! the thread's last ones. `thread/settings/update` changes those, and an older Codex refuses
//! it; then a command whose rights would not be the chat's does not run.

use std::collections::VecDeque;
use std::time::Instant;

use serde_json::{Value, json};

use super::commands::{Command, Finding, NoTarget};
use super::{Client, Request, Settings, approval, sandbox, task_policy};
use crate::goal::{CommandNote, Goal, GoalState};
use crate::protocol::{Compaction, Incoming, Refusal};
use crate::thread::{EntryId, Level, Thread};

/// The JSON-RPC id of the question for a reopened thread's goal: a name, not a number, as
/// [`super::RATE_LIMITS_ID`] is.
pub(super) const GOAL_ID: &str = "glint-goal";

/// What a thread's turns run with, as Codex was last told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Told {
    /// The approval policy and the sandbox.
    rights: (&'static str, &'static str),
    model: String,
    effort: Option<String>,
}

impl Told {
    pub(super) fn of(settings: &Settings) -> Self {
        Self {
            rights: (approval(settings.mode), sandbox(settings.mode)),
            model: settings.model.to_string(),
            effort: settings.effort.map(str::to_string),
        }
    }
}

/// Whether Glint keeps Codex from starting the goal's next turn, for a message of the person's
/// that waits for the running one to end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Hold {
    #[default]
    No,
    /// Codex was asked to pause the goal.
    Asked,
    /// It did.
    Held,
    /// It would not: the message goes when it can.
    Refused,
}

/// A command on its way to Codex.
pub(super) struct Job {
    command: Command,
    /// The person's message it came as.
    entry: Option<EntryId>,
    /// The turn in flight is this command's.
    began: bool,
    /// A review's target while it is found out, and once it is.
    finding: Option<Finding>,
    target: Value,
}

/// What a chat's commands and its goal are at.
#[derive(Default)]
pub(super) struct Commands {
    /// Commands waiting for the thread to open, or for their target.
    jobs: VecDeque<Job>,
    pub(super) told: Option<Told>,
    /// What the last `thread/settings/update` asks for, until it is answered.
    asked: Option<Told>,
    hold: Hold,
    /// The goal just asked for, until Codex says it is set.
    setting: Option<String>,
    /// The turn in flight is the first of a goal, which Codex is to start.
    awaits_goal: bool,
    /// Glint asked to pause the goal for good, and said why.
    pausing: bool,
    /// The person asked to pause it (`/goal pause`): what Codex says next is their doing.
    resting: bool,
    /// How the goal ended, to be said once its turn has.
    end_note: Option<CommandNote>,
    /// The turn in flight is `/compact`'s.
    compacts: bool,
    /// The compactions the turn told of, as an item and as a notification.
    compacted: (u32, u32),
}

impl Commands {
    /// A new turn begins.
    pub(super) fn turn_begins(&mut self) {
        self.compacts = false;
        self.compacted = (0, 0);
        self.awaits_goal = false;
    }

    /// The turn in flight has its id.
    pub(super) fn turn_known(&mut self) {
        self.awaits_goal = false;
    }

    /// What waited goes with what failed.
    pub(super) fn clear(&mut self) {
        self.jobs.clear();
    }
}

impl Client {
    /// Runs `command`; `entry` is the message it came as, whose turn has begun in the thread
    /// unless one ran already. A review comes with its target being found out.
    pub fn command(
        &mut self,
        command: Command,
        entry: Option<EntryId>,
        finding: Option<Finding>,
        thread: &mut Thread,
        settings: &Settings,
        now: Instant,
    ) {
        if !self.is_busy() {
            self.stop_wanted = false;
        }
        let began = command.starts_turn() && !self.turn_active && self.queued.is_empty();
        if began {
            self.fresh_turn();
            self.turn_active = true;
            self.commands.awaits_goal = matches!(command, Command::SetGoal(_));
        }
        self.commands.jobs.push_back(Job {
            command,
            entry,
            began,
            finding,
            target: Value::Null,
        });
        self.run_jobs(thread, settings, now);
    }

    /// Sends the commands that can go.
    pub(super) fn run_jobs(&mut self, thread: &mut Thread, settings: &Settings, now: Instant) {
        while let Some(job) = self.commands.jobs.front_mut() {
            let stopped = job.began && self.stop_wanted;
            match job.finding.as_ref().map(Finding::take) {
                _ if stopped => {}
                Some(None) => return,
                Some(Some(Err(why))) => {
                    let why = match why {
                        NoTarget::NoRepository => CommandNote::NoRepository,
                        NoTarget::Git(error) => CommandNote::GitFailed(error),
                    };
                    if let Some(job) = self.commands.jobs.pop_front() {
                        self.not_run(job, why, thread, now);
                    }
                    continue;
                }
                Some(Some(Ok(target))) => {
                    job.target = target;
                    job.finding = None;
                }
                None => {}
            }
            let idle = job.began || !self.turn_active;
            let recorded = settings
                .resume
                .filter(|_| job.command.is_about_a_goal())
                .filter(|_| settings.fork.is_none() && !self.opening);
            let id = match (&self.thread_id, recorded) {
                // An open thread with a goal goes on with it at once (`thread/resume`): what
                // only looks at the goal or ends it goes to the recorded thread as it is.
                (None, Some(recorded)) => Some(recorded.to_string()),
                _ if stopped => None,
                _ => self.opened(idle, settings),
            };
            if !stopped && id.is_none() {
                return;
            }
            let Some(job) = self.commands.jobs.pop_front() else {
                return;
            };
            match job.command {
                _ if stopped => self.end_turn(thread, None, now),
                // Each starts turns, with the thread's rights.
                Command::Review(_) | Command::SetGoal(_) | Command::ResumeGoal => {
                    self.tell(settings, Some(job));
                }
                _ => self.start(job, id, thread, now),
            }
        }
    }

    /// Sends the request a command is.
    fn start(&mut self, job: Job, id: Option<String>, thread: &mut Thread, now: Instant) {
        if job.began && self.stop_wanted {
            // The person stopped it while Codex took the chat's settings.
            self.end_turn(thread, None, now);
            return;
        }
        let Some(id) = id else {
            return;
        };
        let mut params = json!({ "threadId": id });
        match &job.command {
            Command::Compact => {
                self.commands.compacts = true;
                thread.apply(
                    Incoming::Status {
                        status: Some("compacting".into()),
                        permission_mode: None,
                    },
                    now,
                );
                self.request(Request::Turn, "thread/compact/start", params);
            }
            Command::Review(_) => {
                params["target"] = job.target;
                self.request(Request::Turn, "review/start", params);
            }
            Command::SetGoal(goal) => {
                self.commands.setting = Some(goal.trim().to_string());
                self.commands.hold = Hold::No;
                self.commands.pausing = false;
                self.commands.resting = false;
                params["objective"] = json!(goal);
                params["status"] = json!("active");
                params["origin"] = json!("user");
                self.request(
                    Request::SetGoal { began: job.began },
                    "thread/goal/set",
                    params,
                );
            }
            Command::PauseGoal | Command::ResumeGoal => {
                let resumes = job.command == Command::ResumeGoal;
                self.commands.hold = Hold::No;
                self.commands.pausing = false;
                self.commands.resting = !resumes;
                let status = if resumes { "active" } else { "paused" };
                self.set_status(id, status, Request::GoalStatus { resumes });
            }
            Command::AskGoal | Command::EditGoal => {
                self.request(Request::Goal, "thread/goal/get", params)
            }
            Command::ClearGoal => {
                params["origin"] = json!("user");
                let known = thread.goal().is_some();
                self.request(Request::ClearGoal { known }, "thread/goal/clear", params);
            }
            // The session refuses it.
            Command::CompactWith => {}
        }
    }

    /// A command does not run: its message leaves the thread, and the notice says why.
    fn not_run(&mut self, job: Job, why: CommandNote, thread: &mut Thread, now: Instant) {
        if job.began {
            self.drop_turn(thread, now);
        }
        if let Some(entry) = job.entry {
            thread.remove_entry(entry);
        }
        thread.push_command_note(why);
    }

    /// The turn a command began, of which Codex knows nothing, is over.
    fn drop_turn(&mut self, thread: &mut Thread, now: Instant) {
        self.turn_active = false;
        self.stop_wanted = false;
        self.commands.awaits_goal = false;
        thread.abandon_turn(now);
    }

    // ----- the chat's settings -----

    /// Tells Codex what the thread's next turns run with, then runs `then`.
    fn tell(&mut self, settings: &Settings, then: Option<Job>) {
        let Some(thread) = self.thread_id.clone() else {
            return;
        };
        let mut params = json!({
            "threadId": thread,
            "approvalPolicy": approval(settings.mode),
            "sandboxPolicy": task_policy(settings.mode, self.task_root.as_deref()),
        });
        // The chat's own choice again after another: named, or it would keep the other.
        if let Some(model) = self.model(settings.model).or(self.default_model()) {
            params["model"] = json!(model);
        }
        if let Some(effort) = settings.effort.filter(|effort| !effort.is_empty()) {
            params["effort"] = json!(effort);
        }
        self.commands.asked = Some(Told::of(settings));
        self.request(
            Request::Settings(Told::of(settings), then),
            "thread/settings/update",
            params,
        );
    }

    /// The chat's mode, model or effort changed: the turns of a goal follow it at once.
    pub fn settings_changed(&mut self, thread: &Thread, settings: &Settings) {
        let set = thread
            .goal()
            .is_some_and(|goal| goal.state != GoalState::Reached);
        // What is on its way counts, not only what Codex took: a mode changed and changed back
        // before the answer must go back in Codex too.
        let last = self.commands.asked.as_ref().or(self.commands.told.as_ref());
        if set && last != Some(&Told::of(settings)) {
            self.tell(settings, None);
        }
    }

    pub(super) fn settings_answered(
        &mut self,
        told: Told,
        then: Option<Job>,
        result: Result<Value, Refusal>,
        thread: &mut Thread,
        settings: &Settings,
        now: Instant,
    ) {
        let wanted = Told::of(settings);
        if let Err(error) = &result {
            log::warn!("codex: the thread's settings were not changed: {error}");
        }
        let taken = result.is_ok();
        if self.commands.asked.as_ref() == Some(&told) {
            self.commands.asked = None;
        }
        if taken {
            self.commands.told = Some(told.clone());
        }
        // The person changed them again meanwhile.
        if told != wanted && then.is_some() {
            self.tell(settings, then);
            return;
        }
        let holds = self
            .commands
            .told
            .as_ref()
            .is_some_and(|told| told.rights == wanted.rights);
        match then {
            Some(job) if taken || holds => {
                let id = self.thread_id.clone();
                self.start(job, id, thread, now);
            }
            Some(job) => {
                let why = CommandNote::NotRunOldCodex(job.command.name().into());
                self.not_run(job, why, thread, now);
            }
            None if !taken && !holds => self.pause_goal(thread),
            // The person may have changed them again meanwhile.
            None if taken => self.settings_changed(thread, settings),
            None => {}
        }
    }

    /// The goal's turns would run with rights that are not the chat's: it is paused.
    fn pause_goal(&mut self, thread: &mut Thread) {
        if self.commands.pausing || !thread.goal().is_some_and(Goal::is_active) {
            return;
        }
        self.commands.pausing = true;
        self.commands.hold = Hold::No;
        self.set_open_status("paused", Request::Other);
        thread.push_command_note(CommandNote::GoalPausedOldCodex);
    }

    // ----- the goal -----

    fn set_status(&mut self, thread: String, status: &str, request: Request) {
        self.request(
            request,
            "thread/goal/set",
            json!({ "threadId": thread, "status": status, "origin": "user" }),
        );
    }

    /// The same of the open thread.
    fn set_open_status(&mut self, status: &str, request: Request) {
        if let Some(thread) = self.thread_id.clone() {
            self.set_status(thread, status, request);
        }
    }

    /// Asks a reopened thread for the goal it still has.
    pub(super) fn ask_goal(&mut self) {
        if let Some(thread) = self.thread_id.clone() {
            self.line(
                json!({
                    "id": GOAL_ID,
                    "method": "thread/goal/get",
                    "params": { "threadId": thread },
                })
                .to_string(),
            );
        }
    }

    /// The answer to [`Client::ask_goal`]: the goal is known again, with nothing said of it.
    pub(super) fn goal_known(&mut self, message: &Value, thread: &mut Thread, settings: &Settings) {
        let Some(goal) = message.pointer("/result/goal").and_then(Goal::of_codex) else {
            return;
        };
        if self.commands.setting.is_none() {
            thread.set_goal(Some(goal));
            self.settings_changed(thread, settings);
        }
    }

    /// `/goal`'s answer.
    pub(super) fn goal_answered(
        &mut self,
        result: Result<Value, Refusal>,
        thread: &mut Thread,
        now: Instant,
    ) {
        match result {
            Ok(result) => {
                match result.get("goal").filter(|goal| !goal.is_null()) {
                    Some(goal) => self.goal_updated(goal, thread, now),
                    None => thread.set_goal(None),
                }
                let note = match thread.goal() {
                    Some(goal) => CommandNote::GoalIs(goal.clone()),
                    None => CommandNote::NoGoal,
                };
                thread.push_command_note(note);
            }
            Err(error) => thread.push_notice(Level::Error, error.text),
        }
    }

    pub(super) fn goal_set_answered(
        &mut self,
        began: bool,
        result: Result<Value, Refusal>,
        thread: &mut Thread,
        settings: &Settings,
        now: Instant,
    ) {
        match result {
            Ok(result) => {
                if let Some(goal) = result.get("goal") {
                    self.goal_updated(goal, thread, now);
                }
                self.commands.setting = None;
                // The person changed the mode while Codex took the goal.
                self.settings_changed(thread, settings);
            }
            Err(error) => {
                self.commands.setting = None;
                if began && self.turn.is_none() && self.turn_active {
                    self.fail(thread, &error.text, false, now);
                } else {
                    thread.push_notice(Level::Error, error.text);
                }
            }
        }
    }

    /// The answer to `/goal pause` and `/goal resume`.
    pub(super) fn goal_status_answered(
        &mut self,
        resumes: bool,
        result: Result<Value, Refusal>,
        thread: &mut Thread,
        now: Instant,
    ) {
        let error = match result {
            Ok(result) => {
                match result.get("goal").filter(|goal| !goal.is_null()) {
                    Some(goal) => self.goal_updated(goal, thread, now),
                    None => {
                        self.commands.resting = false;
                        thread.push_command_note(CommandNote::NoGoal);
                        return;
                    }
                }
                self.commands.resting = false;
                if resumes && let Some(goal) = thread.goal().filter(|goal| goal.is_active()) {
                    thread.push_command_note(CommandNote::GoalResumed(goal.text.clone()));
                    // Codex starts its next turn by itself.
                    thread.goal_goes_on(now);
                }
                return;
            }
            Err(error) => error,
        };
        self.commands.resting = false;
        thread.push_notice(Level::Error, error.text);
    }

    pub(super) fn goal_clear_answered(
        &mut self,
        known: bool,
        result: Result<Value, Refusal>,
        thread: &mut Thread,
        now: Instant,
    ) {
        match result {
            Ok(_) if known => self.goal_cleared(thread, now),
            Ok(_) => {
                thread.push_command_note(CommandNote::NoGoal);
            }
            Err(error) => thread.push_notice(Level::Error, error.text),
        }
    }

    /// The goal is gone (`thread/goal/cleared`, or the answer to asking for that, whichever
    /// comes first).
    pub(super) fn goal_cleared(&mut self, thread: &mut Thread, now: Instant) {
        let Some(goal) = thread.goal().cloned() else {
            return;
        };
        thread.set_goal(None);
        self.commands.hold = Hold::No;
        self.commands.end_note = None;
        thread.push_command_note(CommandNote::GoalCleared(goal.text));
        self.goal_starts_no_turn(thread, now);
    }

    /// The goal as Codex says it stands now.
    pub(super) fn goal_updated(&mut self, goal: &Value, thread: &mut Thread, now: Instant) {
        let Some(mut goal) = Goal::of_codex(goal) else {
            return;
        };
        let mut quiet = false;
        if goal.state == GoalState::Paused {
            if self.commands.pausing {
                self.commands.pausing = false;
                quiet = true;
            } else if self.commands.hold != Hold::No {
                // Glint's own doing, for a message that goes before the goal's next turn.
                goal.state = GoalState::Active;
            }
        }
        let old = thread.goal().map(|old| (old.text.clone(), old.state));
        let known = old.as_ref().is_some_and(|(text, _)| *text == goal.text);
        let asked = self
            .commands
            .setting
            .as_deref()
            .is_some_and(|asked| asked == goal.text.trim());
        if goal.is_active() && (asked || !known) {
            self.commands.setting = None;
            thread.push_command_note(CommandNote::GoalSet(goal.text.clone()));
        }
        let turned = old.is_some_and(|(_, state)| state != goal.state) || !known;
        if turned && !quiet {
            let note = CommandNote::of_state(&goal);
            if self.turn.is_some() {
                self.commands.end_note = note;
            } else if let Some(note) = note {
                thread.push_command_note(note);
            }
        }
        let active = goal.is_active();
        thread.set_goal(Some(goal));
        if !active {
            self.commands.hold = Hold::No;
            self.goal_starts_no_turn(thread, now);
        }
    }

    /// The turn the chat waits for will not come.
    fn goal_starts_no_turn(&mut self, thread: &mut Thread, now: Instant) {
        if self.commands.awaits_goal && self.turn.is_none() {
            self.drop_turn(thread, now);
        }
    }

    /// The turn ended: what became of its goal is said, or the next one is waited for.
    pub(super) fn goal_after_turn(&mut self, thread: &mut Thread, now: Instant) {
        self.goal_ended(thread);
        if thread.goal().is_some_and(Goal::is_active) && thread.last_turn_went_well() {
            thread.goal_goes_on(now);
        }
    }

    /// Says how the goal ended, when it did in the turn that is over.
    pub(super) fn goal_ended(&mut self, thread: &mut Thread) {
        if let Some(note) = self.commands.end_note.take() {
            thread.push_command_note(note);
        }
    }

    /// The person's messages wait for the running turn (`waits`), or no longer do: Codex
    /// would start the goal's next turn the moment this one ends, so the goal is paused for
    /// them, and goes on once they went.
    pub fn hold_goal(&mut self, waits: bool, thread: &mut Thread, now: Instant) {
        let active = thread.goal().is_some_and(Goal::is_active);
        match self.commands.hold {
            // After Stop no turn follows by itself, unless the person resumed the goal.
            Hold::No
                if waits
                    && active
                    && (self.turn_active || thread.last_turn_went_well())
                    && !self.commands.pausing
                    && !self.commands.resting =>
            {
                self.commands.hold = Hold::Asked;
                self.set_open_status("paused", Request::HoldGoal);
            }
            Hold::Refused if !waits => self.commands.hold = Hold::No,
            Hold::Held if !waits => {
                let on_its_way = (self.turn_active && self.turn.is_none())
                    || self.opening
                    || !self.queued.is_empty();
                // After Stop the goal waits for the person's next message.
                let goes_on = self.turn.is_some() || thread.last_turn_went_well();
                if !on_its_way && goes_on {
                    self.commands.hold = Hold::No;
                    self.set_open_status("active", Request::Other);
                    thread.goal_goes_on(now);
                }
            }
            _ => {}
        }
    }

    /// Whether Codex has yet to say that the goal starts no turn before a waiting message.
    pub fn is_holding_goal(&self) -> bool {
        self.commands.hold == Hold::Asked
    }

    pub(super) fn hold_answered(&mut self, result: &Result<Value, Refusal>) {
        if self.commands.hold == Hold::Asked {
            self.commands.hold = match result {
                Ok(_) => Hold::Held,
                Err(error) => {
                    log::warn!("codex: the goal was not held for a message: {error}");
                    Hold::Refused
                }
            };
        }
    }

    /// The person stopped the chat between two turns of its goal: one Codex starts all the same
    /// is stopped as it does.
    pub fn stop_next(&mut self) {
        self.stop_wanted = true;
    }

    /// The person stopped the chat while it waited for the goal's first turn: it no longer
    /// waits.
    pub fn stop_awaiting(&mut self, thread: &mut Thread, now: Instant) {
        if self.commands.awaits_goal && self.turn.is_none() && self.commands.jobs.is_empty() {
            self.end_turn(thread, None, now);
            self.stop_wanted = true;
        }
    }

    // ----- compaction -----

    /// The conversation was compacted: Codex tells it as an item, and an older one as a
    /// notification, or both.
    pub(super) fn compacted(&mut self, as_item: bool, thread: &mut Thread, now: Instant) {
        let (items, notices) = &mut self.commands.compacted;
        let (this, other) = if as_item {
            (items, notices)
        } else {
            (notices, items)
        };
        *this += 1;
        if *this <= *other {
            return;
        }
        let trigger = self.commands.compacts.then(|| "manual".to_string());
        thread.apply(
            Incoming::Compacted(Compaction {
                trigger,
                pre_tokens: None,
            }),
            now,
        );
    }
}
