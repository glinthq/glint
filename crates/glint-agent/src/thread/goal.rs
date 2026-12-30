//! What Claude Code says and records of a chat's goal, applied to the conversation: the goal as it
//! stands, and the notices of what became of it.

use std::time::SystemTime;

use super::{EntryId, EntryKind, Level, Thread};
use crate::agent::Agent;
use crate::goal::{CommandNote, Goal, GoalEvent, GoalLine, GoalRecord, GoalState, verdict};
use crate::protocol::{Incoming, UserBlock};

impl Thread {
    /// What is known of the goal, or done about it, changed.
    pub(crate) fn goal_moved(&mut self) {
        self.touch();
    }

    /// The name Claude Code gives the session, where no turn of the person's told it yet.
    pub(crate) fn session_named(&mut self, id: &str) {
        if !id.is_empty() && self.session_id() != Some(id) {
            self.session_id = Some(id.to_string());
            self.touch();
        }
    }

    /// The goal as it stood when the chat ended with the entries `kept`: Claude Code's goes with
    /// the conversation into a fork, by what was said of it up to there. Codex names its
    /// thread's goal itself.
    pub(super) fn goal_at(&self, kept: impl Fn(EntryId) -> bool) -> Option<Goal> {
        if self.agent != Agent::Claude {
            return None;
        }
        if self.command_notes.iter().all(|(entry, _)| kept(*entry)) {
            return self.goal.clone();
        }
        let mut goal: Option<Goal> = None;
        let notes = self.command_notes.iter().filter(|(entry, _)| kept(*entry));
        for (_, note) in notes {
            match note {
                CommandNote::GoalSet(text) => {
                    // When it was set is known of the one that is still there.
                    let now = self.goal.as_ref().filter(|goal| goal.text == *text);
                    let since = now.map_or_else(SystemTime::now, |goal| goal.since);
                    goal = Some(Goal::set(text.clone(), since));
                }
                CommandNote::GoalIs(is) => goal = Some(is.clone()),
                CommandNote::GoalNotYet(reason) => {
                    if let Some(goal) = &mut goal {
                        goal.turns = Some(goal.turns.unwrap_or(0) + 1);
                        goal.reason = Some(reason.clone()).filter(|reason| !reason.is_empty());
                    }
                }
                CommandNote::NoGoal
                | CommandNote::GoalCleared(_)
                | CommandNote::GoalReached(_)
                | CommandNote::GoalNotReached { .. }
                | CommandNote::GoalEnded(_) => goal = None,
                _ => {}
            }
        }
        goal
    }

    /// The goal in the record's words, which are whole.
    pub(crate) fn goal_named(&mut self, text: &str) {
        let goal = self.goal().filter(|goal| goal.text != text).cloned();
        if let Some(goal) = goal.filter(|_| !text.is_empty()) {
            self.set_goal(Some(Goal {
                text: text.to_string(),
                ..goal
            }));
        }
    }

    /// A verdict "not yet" of a Claude Code that does not mark it (2.1.337 does not, 2.1.358
    /// does): what a Stop hook says, with the chat's goal in the hook's place. A hook of the
    /// person's own has its command there.
    pub(crate) fn or_verdict(&self, message: Incoming) -> Incoming {
        let said = match &message {
            Incoming::User(user) if user.is_synthetic && user.parent_tool_use_id.is_none() => {
                user.blocks.first()
            }
            _ => None,
        };
        if let (Some(UserBlock::Text(text)), Some(goal)) = (said, self.goal())
            && let Some(verdict) = text.trim().strip_prefix("Stop hook feedback:")
            && let Some(rest) = verdict.trim_start().strip_prefix('[')
            && let Some(rest) = rest.strip_prefix(goal.text.as_str())
            && rest.starts_with("]:")
        {
            return Incoming::Goal(GoalLine::not_yet(text));
        }
        message
    }

    /// Claude Code says something of its goal.
    pub(crate) fn goal_told(&mut self, line: GoalLine) {
        match line {
            GoalLine::Set(goal) => {
                self.set_goal(Some(Goal::set(goal.clone(), SystemTime::now())));
                self.push_command_note(CommandNote::GoalSet(goal));
            }
            GoalLine::Is { .. } => {
                self.goal_answered(line);
                if let Some(goal) = self.goal().cloned() {
                    self.push_command_note(CommandNote::GoalIs(goal));
                }
            }
            GoalLine::None => {
                self.set_goal(None);
                self.push_command_note(CommandNote::NoGoal);
            }
            GoalLine::Cleared(goal) => {
                self.set_goal(None);
                self.push_command_note(CommandNote::GoalCleared(goal));
            }
            GoalLine::NotYet(text) => {
                let known = self.goal().map(|goal| goal.text.clone());
                let (goal, reason) = verdict(&text, known.as_deref());
                let goal = goal.or(known).unwrap_or_default();
                self.goal_not_yet(goal, reason, SystemTime::now());
            }
        }
    }

    /// The answer to a `/goal` that Glint asked by itself: the goal is as it says, and nothing
    /// is said of it.
    pub(crate) fn goal_answered(&mut self, line: GoalLine) {
        if let GoalLine::Is {
            goal,
            turns,
            reason,
        } = line
        {
            let known = self.goal().filter(|known| known.text == goal).cloned();
            let mut now = known.unwrap_or_else(|| Goal::set(goal, SystemTime::now()));
            now.turns = turns.or(now.turns);
            now.reason = reason.or(now.reason);
            self.set_goal(Some(now));
        }
    }

    /// The agent looked, and the goal is not reached. One the chat did not know of (it came
    /// with a fork, or the agent set it) is known now.
    fn goal_not_yet(&mut self, goal: String, reason: String, at: SystemTime) {
        let known = self.goal().filter(|known| known.text == goal).cloned();
        let mut now = known.unwrap_or_else(|| Goal::set(goal, at));
        now.turns = Some(now.turns.unwrap_or(0) + 1);
        now.reason = Some(reason.clone()).filter(|reason| !reason.is_empty());
        self.set_goal(Some(now));
        self.push_command_note(CommandNote::GoalNotYet(reason));
    }

    /// What Claude Code's record says of the goal, read as the conversation goes: as the chat
    /// said it when it happened.
    pub(crate) fn goal_recorded(&mut self, record: GoalRecord, at: SystemTime) {
        match record.event {
            GoalEvent::Set => {
                self.set_goal(Some(Goal::set(record.goal.clone(), at)));
                self.push_command_note(CommandNote::GoalSet(record.goal));
            }
            GoalEvent::NotYet(reason) => self.goal_not_yet(record.goal, reason, at),
            _ => self.goal_over(record),
        }
    }

    /// The goal is over, as `record` says: it goes, with a notice of how. Nothing happens for a
    /// record of a goal that is still set.
    pub(crate) fn goal_over(&mut self, record: GoalRecord) {
        let known = self.goal().cloned();
        let text = match (&known, record.goal.is_empty()) {
            (Some(known), true) => known.text.clone(),
            _ => record.goal,
        };
        let note = match record.event {
            GoalEvent::Set | GoalEvent::NotYet(_) => return,
            GoalEvent::Reached {
                reason,
                turns,
                used,
                tokens,
            } => {
                let known = known.filter(|known| known.text == text);
                let mut goal = known.unwrap_or_else(|| Goal::set(text, SystemTime::now()));
                goal.state = GoalState::Reached;
                goal.reason = reason;
                goal.turns = turns;
                goal.used = used;
                goal.tokens = tokens;
                CommandNote::GoalReached(goal)
            }
            GoalEvent::Impossible(why) => CommandNote::GoalNotReached { goal: text, why },
            GoalEvent::Cleared => match record.after_error {
                Some(error) => CommandNote::GoalNotReached {
                    goal: text,
                    why: Some(error).filter(|error| !error.is_empty()),
                },
                None => CommandNote::GoalCleared(text),
            },
            GoalEvent::Ended => CommandNote::GoalEnded(text),
        };
        self.set_goal(None);
        self.push_command_note(note);
    }

    /// What the last turn failed with, in its words, as the chat shows it; `None`: it did not
    /// fail.
    pub(crate) fn last_failure(&self) -> Option<String> {
        let mut failed = false;
        for entry in self.entries().iter().rev() {
            match &entry.kind {
                EntryKind::TurnEnd(end) if !failed => {
                    let error = end.error.as_ref()?;
                    if !error.is_empty() {
                        return Some(error.clone());
                    }
                    // Said above it already.
                    failed = true;
                }
                EntryKind::Notice {
                    level: Level::Error,
                    text,
                } if failed => return Some(text.clone()),
                EntryKind::User { .. } | EntryKind::TurnEnd(_) => break,
                _ => {}
            }
        }
        failed.then(String::new)
    }
}
