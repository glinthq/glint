//! `/compact`, `/review` and `/goal` in a Codex chat: what goes round the way of a message, and
//! what the chat says of them in the person's language. The commands themselves are
//! [`glint_agent::codex::Command`]'s.

use std::time::{Instant, SystemTime};

use glint_agent::Attachment;
use glint_agent::codex::Command;
use glint_agent::goal::{CommandNote, GoalState};
use glint_agent::tools::{self as agent_tools, PictureLimit};
use glint_l10n::{Locale, tr};
use gpui_kit::{Context, Window};

use super::{AgentView, goal, terminal_chat, usage};

impl AgentView {
    /// The command of Codex's `text` calls in this chat.
    pub(super) fn codex_command(&self, text: &str) -> Option<Command> {
        // A terminal chat's program takes what is typed itself.
        self.offers(terminal_chat::Feature::Queue)
            .then(|| self.session.codex_command(text))
            .flatten()
    }

    /// What the field keeps to itself, before it is emptied: a question asked beside the chat, and
    /// of Codex's commands `/compact` with words, which Codex does not take (a notice says so, and
    /// the words stay to be sent without the command), and `/goal edit`, which puts the goal back
    /// in the field. `false`: `text` goes on its way.
    pub(super) fn kept_in_field(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.kept_beside(text, window, cx) {
            return true;
        }
        match self.codex_command(text) {
            Some(Command::CompactWith) => {
                self.run_without_a_turn(text, cx);
                true
            }
            Some(Command::EditGoal) => {
                let goal = self.session.thread().goal();
                let Some(goal) = goal.map(|goal| format!("/goal {}", goal.text)) else {
                    return false;
                };
                self.put_draft(&goal, true, window, cx);
                self.focus_prompt(window, cx);
                true
            }
            _ => false,
        }
    }

    /// What is attached, for the message `text`: a command that takes no files leaves them in
    /// the field.
    pub(super) fn take_attachments_for(&mut self, text: &str) -> Vec<Attachment> {
        match self.codex_command(text) {
            Some(command) if !command.takes_attachments() => Vec::new(),
            None if self.session.clears_goal(text) => Vec::new(),
            _ => std::mem::take(&mut self.attachments),
        }
    }

    /// Runs `text` when it calls a command that starts no turn: it is no message, so it makes
    /// no worktree and waits for no snapshot. `false`: it goes as a message does.
    pub(super) fn run_without_a_turn(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        // Claude Code's goal is cleared the way the button does it.
        if self.session.clears_goal(text) {
            self.clear_goal(cx);
            return true;
        }
        let nothing_yet = self.session.session_id().is_none() && !self.messages_wait();
        let runs = self.codex_command(text).is_some_and(|command| {
            !command.starts_turn() || (command == Command::Compact && nothing_yet)
        });
        if runs {
            self.session.send(text, &[], Instant::now());
            self.sync(cx);
            self.each_list(cx, |scroller, cx| scroller.scroll_to_end(cx));
            cx.notify();
        }
        runs
    }

    /// Tells the session what `/review` alone compares with: what the chat's worktree was made
    /// from, as Find Issues does.
    pub(super) fn name_review_source(&mut self) {
        let there = self.session.there();
        let base = match self.chat_worktree().map(|worktree| &worktree.base) {
            Some(base) => Some(base.branch.clone().unwrap_or_else(|| base.commit.clone())),
            // The clone there may have no branch of that name: only `origin` has it for sure.
            None => there.map(|there| format!("origin/{}", there.base)),
        };
        let git = super::rewind::checkpoint_git(&self.worktree.options.git);
        self.session.set_review_source(base, git);
    }

    /// Between two turns of an active goal: the agent starts the next one by itself.
    pub(super) fn goal_goes_on(&self) -> bool {
        self.session.thread().awaits_goal_turn(Instant::now())
    }
}

/// What a command or a goal is said with.
pub(super) fn note_text(note: &CommandNote, locale: Locale) -> String {
    match note {
        CommandNote::GoalSet(goal) => tr!(locale, "Goal set: {goal}", goal = goal),
        CommandNote::GoalIs(goal) => {
            let state = match goal.state {
                GoalState::Active => tr!(locale, "Goal"),
                GoalState::Paused => tr!(locale, "Goal, paused"),
                GoalState::Blocked => tr!(locale, "Goal, waiting for you"),
                GoalState::UsageLimited => tr!(locale, "Goal, stopped by the plan's limit"),
                GoalState::BudgetLimited => tr!(locale, "Goal, out of its token budget"),
                GoalState::Reached => tr!(locale, "Goal, reached"),
            };
            // Claude Code counts turns, not tokens.
            if goal.tokens == 0 {
                let turns = goal.turns.map(|turns| goal::turns_text(turns, locale));
                let line = format!("{state}: {}", goal.text);
                return with_details(line, turns.into_iter().collect(), goal.reason.as_deref());
            }
            tr!(
                locale,
                "{state}: {goal} ({time}, {tokens} tokens)",
                state = state,
                goal = goal.text,
                time = agent_tools::format_duration(goal.used),
                tokens = glint_agent::thread::short_tokens(goal.tokens)
            )
        }
        CommandNote::NoGoal => tr!(locale, "No goal set").to_string(),
        CommandNote::GoalCleared(goal) => tr!(locale, "Goal cleared: {goal}", goal = goal),
        CommandNote::GoalReached(goal) => {
            let turns = goal.turns.map(|turns| goal::turns_text(turns, locale));
            let time = (!goal.used.is_zero()).then(|| agent_tools::format_duration(goal.used));
            with_details(
                tr!(locale, "Goal reached: {goal}", goal = goal.text),
                turns.into_iter().chain(time).collect(),
                goal.reason.as_deref(),
            )
        }
        CommandNote::GoalNotYet(reason) if reason.is_empty() => {
            tr!(locale, "Not there yet").to_string()
        }
        CommandNote::GoalNotYet(reason) => {
            tr!(locale, "Not there yet: {reason}", reason = reason)
        }
        CommandNote::GoalNotReached { goal, why } => with_details(
            tr!(
                locale,
                "Goal ended without being reached: {goal}",
                goal = goal
            ),
            Vec::new(),
            why.as_deref(),
        ),
        CommandNote::GoalEnded(goal) => tr!(locale, "Goal ended: {goal}", goal = goal),
        CommandNote::GoalBlocked(goal) => {
            tr!(locale, "The goal waits for you: {goal}", goal = goal)
        }
        CommandNote::GoalUsageLimited(goal) => {
            tr!(
                locale,
                "The plan's limit stopped the goal: {goal}",
                goal = goal
            )
        }
        CommandNote::GoalBudgetLimited(goal) => {
            tr!(
                locale,
                "The goal used up its token budget: {goal}",
                goal = goal
            )
        }
        CommandNote::GoalPaused(goal) => tr!(locale, "Goal paused: {goal}", goal = goal),
        CommandNote::GoalResumed(goal) => tr!(locale, "Goal resumed: {goal}", goal = goal),
        CommandNote::GoalPausedOldCodex => tr!(
            locale,
            "Goal paused: this Codex cannot take the chat's new mode while a goal is set. Update Codex."
        )
        .to_string(),
        CommandNote::NotRunOldCodex(command) => tr!(
            locale,
            "{command} did not run: this Codex would run it with the last message's rights, not the chat's mode. Update Codex.",
            command = command
        ),
        CommandNote::NothingToCompact => tr!(locale, "Nothing to compact yet").to_string(),
        CommandNote::CompactAlone => tr!(locale, "/compact takes no text in Codex").to_string(),
        CommandNote::NoRepository => tr!(locale, "There is no repository to review").to_string(),
        CommandNote::GitFailed(error) => tr!(
            locale,
            "Git cannot read the repository to review: {error}",
            error = error
        ),
    }
}

/// `line` with `details` in brackets, and `why` on a line of its own.
fn with_details(line: String, details: Vec<String>, why: Option<&str>) -> String {
    let mut text = line;
    if !details.is_empty() {
        text = format!("{text} ({})", details.join(", "));
    }
    match why {
        Some(why) => format!("{text}\n{why}"),
        None => text,
    }
}

/// Why a picture was not made, over the plan's limit.
pub(super) fn picture_limit_text(limit: PictureLimit, locale: Locale) -> String {
    match limit.resets() {
        Some(at) => tr!(
            locale,
            "The plan's limit for pictures is used up. It resets at {time}.",
            time = usage::when(at, SystemTime::now(), locale)
        ),
        None => tr!(locale, "The plan's limit for pictures is used up.").to_string(),
    }
}
