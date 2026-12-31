//! A chat's goal: what the agent works towards turn after turn until it is reached, and what the
//! chat says of it and of its commands. Codex's server reports it whole. Claude Code says in its
//! stream that a goal is set, not reached yet or cleared ([`GoalLine`]), and how one ended only in
//! its record ([`GoalEvent`]).

use std::borrow::Cow;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How a goal stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GoalState {
    /// The agent works on it, turn after turn.
    Active,
    /// It is kept, and no turn of its own starts.
    Paused,
    /// The agent cannot go on without the person.
    Blocked,
    /// The plan's limit stopped it.
    UsageLimited,
    /// It used up its budget of tokens.
    BudgetLimited,
    /// It is done.
    Reached,
}

/// A chat's goal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Goal {
    /// The person's words.
    pub text: String,
    /// How it stands.
    pub state: GoalState,
    /// When it was set.
    pub since: SystemTime,
    /// How long the agent has worked on it.
    pub used: Duration,
    /// The tokens it took.
    pub tokens: u64,
    /// How many times the agent looked whether it is reached, where it says (Claude Code).
    pub turns: Option<u32>,
    /// Why it was not, the last time; or, once it is over, why it is.
    pub reason: Option<String>,
}

impl Goal {
    /// A goal the agent works on.
    pub fn set(text: impl Into<String>, since: SystemTime) -> Self {
        Self {
            text: text.into(),
            state: GoalState::Active,
            since,
            used: Duration::ZERO,
            tokens: 0,
            turns: None,
            reason: None,
        }
    }

    /// The goal Codex's server describes (`ThreadGoal`); `None` for what is no goal, or for a
    /// state this Glint does not know.
    pub(crate) fn of_codex(goal: &Value) -> Option<Self> {
        let number = |key: &str| goal.get(key).and_then(Value::as_u64);
        let state = match goal.get("status").and_then(Value::as_str)? {
            "active" => GoalState::Active,
            "paused" => GoalState::Paused,
            "blocked" => GoalState::Blocked,
            "usageLimited" => GoalState::UsageLimited,
            "budgetLimited" => GoalState::BudgetLimited,
            "complete" => GoalState::Reached,
            other => {
                log::warn!("codex: a goal in a state Glint does not know: {other}");
                return None;
            }
        };
        let used = Duration::from_secs(number("timeUsedSeconds").unwrap_or(0));
        Some(Self {
            text: goal.get("objective").and_then(Value::as_str)?.to_string(),
            state,
            since: number("createdAt")
                .and_then(|at| UNIX_EPOCH.checked_add(Duration::from_secs(at)))
                .unwrap_or_else(SystemTime::now),
            used,
            tokens: number("tokensUsed").unwrap_or(0),
            turns: None,
            reason: None,
        })
    }

    /// Whether the agent goes on with it by itself.
    pub fn is_active(&self) -> bool {
        self.state == GoalState::Active
    }
}

/// What Claude Code says of the goal while it runs: the answers of its `/goal`, and that a turn
/// ended without reaching it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GoalLine {
    /// `/goal <condition>` was taken.
    Set(String),
    /// `/goal`: it is set, looked at so many times, the last time with this verdict.
    Is {
        /// The person's words.
        goal: String,
        /// How many times.
        turns: Option<u32>,
        /// Why it was not reached the last time.
        reason: Option<String>,
    },
    /// `/goal` or `/goal clear`: there is none.
    None,
    /// `/goal clear`.
    Cleared(String),
    /// It is not reached yet, and the turn goes on: the condition in brackets, and why, as
    /// Claude Code writes them (`[condition]: reason`).
    NotYet(String),
}

impl GoalLine {
    /// The answer `text` of Claude Code's own `/goal`; `None` for one that says something else
    /// (a condition it does not take).
    pub(crate) fn answered(text: &str) -> Option<Self> {
        let text = text.trim();
        if let Some(goal) = text.strip_prefix("Goal set: ") {
            return Some(Self::Set(goal.to_string()));
        }
        if let Some(goal) = text.strip_prefix("Goal cleared: ") {
            return Some(Self::Cleared(goal.to_string()));
        }
        if text.starts_with("No goal set") {
            return Some(Self::None);
        }
        let text = text.strip_prefix("Goal active: ")?;
        // The goal's own words may have brackets too: the count is the first that reads as one.
        for (at, _) in text.match_indices(" (") {
            let Some((count, rest)) = text[at + 2..].split_once(')') else {
                break;
            };
            let turns = count
                .strip_suffix(" turns")
                .or(count.strip_suffix(" turn"))
                .and_then(|count| count.parse().ok());
            let reason = rest.strip_prefix("\nLast check: ");
            let counts = turns.is_some() || count == "not yet evaluated";
            if counts && (rest.is_empty() || reason.is_some()) {
                return Some(Self::Is {
                    goal: text[..at].to_string(),
                    turns,
                    reason: reason.map(str::to_string),
                });
            }
        }
        Some(Self::Is {
            goal: text.to_string(),
            turns: None,
            reason: None,
        })
    }

    /// The verdict `text` a Stop hook's feedback carries.
    pub(crate) fn not_yet(text: &str) -> Self {
        let verdict = text.trim().strip_prefix("Stop hook feedback:");
        Self::NotYet(verdict.unwrap_or(text).trim().to_string())
    }
}

/// The condition and the reason of a verdict `[condition]: reason`. The condition may have
/// brackets of its own, so `known`, the goal that is set, is looked for first.
pub(crate) fn verdict(text: &str, known: Option<&str>) -> (Option<String>, String) {
    let whole = |text: &str| text.trim().to_string();
    if let Some(known) = known
        && let Some(reason) = text
            .strip_prefix('[')
            .and_then(|text| text.strip_prefix(known))
            .and_then(|text| text.strip_prefix("]:"))
    {
        return (Some(known.to_string()), whole(reason));
    }
    match text
        .strip_prefix('[')
        .and_then(|text| text.split_once("]:"))
    {
        Some((goal, reason)) => (Some(goal.to_string()), whole(reason)),
        None => (None, whole(text)),
    }
}

/// What a line of Claude Code's record says became of the goal (its `goal_status`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum GoalEvent {
    /// The person set it.
    Set,
    /// The agent looked, and it is not reached.
    NotYet(String),
    /// It is.
    Reached {
        reason: Option<String>,
        turns: Option<u32>,
        used: Duration,
        tokens: u64,
    },
    /// It cannot be, the agent says.
    Impossible(Option<String>),
    /// `/goal clear`; or an error only the person can put right, for which Claude Code writes
    /// the same.
    Cleared,
    /// It is over, and how is not said.
    Ended,
}

/// A line of Claude Code's record about the goal.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GoalRecord {
    /// The person's words; empty when the line has none.
    pub goal: String,
    pub event: GoalEvent,
    /// The API's error just before it, in its words.
    pub after_error: Option<String>,
}

impl GoalRecord {
    /// What `attachment` says; `None` for one about something else.
    pub(crate) fn of(attachment: &Value, after_error: Option<String>) -> Option<Self> {
        let text = |key: &str| attachment.get(key).and_then(Value::as_str);
        let number = |key: &str| attachment.get(key).and_then(Value::as_u64);
        let says = |key: &str| attachment.get(key).and_then(Value::as_bool) == Some(true);
        if text("type") != Some("goal_status") {
            return None;
        }
        let words = || text("reason").filter(|reason| !reason.trim().is_empty());
        let reason = || words().map(|reason| reason.trim().to_string());
        let event = match attachment.get("met").and_then(Value::as_bool) {
            Some(false) if says("failed") => GoalEvent::Impossible(reason()),
            Some(false) if says("sentinel") => GoalEvent::Set,
            Some(false) => GoalEvent::NotYet(reason().unwrap_or_default()),
            Some(true) if says("sentinel") => GoalEvent::Cleared,
            Some(true) if text("reason").is_some() => GoalEvent::Reached {
                reason: reason(),
                turns: number("iterations").map(glint_platform::num::saturate),
                used: Duration::from_millis(number("durationMs").unwrap_or(0)),
                tokens: number("tokens").unwrap_or(0),
            },
            Some(true) | None => GoalEvent::Ended,
        };
        Some(Self {
            goal: text("condition").unwrap_or_default().to_string(),
            event,
            after_error,
        })
    }

    /// Whether the goal is still set after it.
    pub(crate) fn is_set(&self) -> bool {
        matches!(self.event, GoalEvent::Set | GoalEvent::NotYet(_))
    }
}

fn turns_text(turns: u32) -> String {
    match turns {
        1 => "1 turn".into(),
        turns => format!("{turns} turns"),
    }
}

/// What the chat says of its goal, or of a command of Codex's: kept beside the notice, so that the interface
/// words it in the person's language.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CommandNote {
    /// The goal was set.
    GoalSet(String),
    /// What `/goal` answers: the goal as it stands.
    GoalIs(Goal),
    /// There is no goal to say or to clear.
    NoGoal,
    /// The person cleared it.
    GoalCleared(String),
    /// The agent says it is done.
    GoalReached(Goal),
    /// The agent looked, and it is not reached yet, for this reason.
    GoalNotYet(String),
    /// It ended without being reached: it cannot be, or an error cleared it.
    GoalNotReached {
        /// The person's words.
        goal: String,
        /// Why, where the agent said.
        why: Option<String>,
    },
    /// It is over, and how is not known.
    GoalEnded(String),
    /// The agent waits for the person.
    GoalBlocked(String),
    /// The plan's limit stopped it.
    GoalUsageLimited(String),
    /// Its budget is used up.
    GoalBudgetLimited(String),
    /// It was paused.
    GoalPaused(String),
    /// The person set it going again.
    GoalResumed(String),
    /// Paused by Glint: this Codex does not take the chat's new mode while a goal is set.
    GoalPausedOldCodex,
    /// A command did not run: this Codex would have run it with the last message's rights.
    NotRunOldCodex(Cow<'static, str>),
    /// `/compact` before the first message.
    NothingToCompact,
    /// `/compact` with words after it.
    CompactAlone,
    /// `/review` outside a repository.
    NoRepository,
    /// `/review` where git would not answer, with its words.
    GitFailed(String),
}

impl CommandNote {
    /// The note in English, as the thread keeps it.
    pub fn text(&self) -> String {
        match self {
            Self::GoalSet(goal) => format!("Goal set: {goal}"),
            Self::GoalIs(goal) => {
                let state = match goal.state {
                    GoalState::Active => "Goal",
                    GoalState::Paused => "Goal, paused",
                    GoalState::Blocked => "Goal, waiting for you",
                    GoalState::UsageLimited => "Goal, stopped by the plan's limit",
                    GoalState::BudgetLimited => "Goal, out of its token budget",
                    GoalState::Reached => "Goal, reached",
                };
                if goal.tokens == 0 {
                    return match goal.turns {
                        Some(turns) => format!("{state}: {} ({})", goal.text, turns_text(turns)),
                        None => format!("{state}: {}", goal.text),
                    };
                }
                format!(
                    "{state}: {} ({}, {} tokens)",
                    goal.text,
                    crate::amounts::format_duration(goal.used),
                    crate::amounts::short_tokens(goal.tokens)
                )
            }
            Self::NoGoal => "No goal set".into(),
            Self::GoalCleared(goal) => format!("Goal cleared: {goal}"),
            Self::GoalReached(goal) => {
                let turns = goal.turns.map(|turns| format!(" ({})", turns_text(turns)));
                let reason = goal.reason.as_ref().map(|reason| format!("\n{reason}"));
                format!(
                    "Goal reached: {}{}{}",
                    goal.text,
                    turns.unwrap_or_default(),
                    reason.unwrap_or_default()
                )
            }
            Self::GoalNotYet(reason) if reason.is_empty() => "Not there yet".into(),
            Self::GoalNotYet(reason) => format!("Not there yet: {reason}"),
            Self::GoalNotReached { goal, why } => {
                let why = why.as_ref().map(|why| format!("\n{why}"));
                format!(
                    "Goal ended without being reached: {goal}{}",
                    why.unwrap_or_default()
                )
            }
            Self::GoalEnded(goal) => format!("Goal ended: {goal}"),
            Self::GoalBlocked(goal) => format!("The goal waits for you: {goal}"),
            Self::GoalUsageLimited(goal) => format!("The plan's limit stopped the goal: {goal}"),
            Self::GoalBudgetLimited(goal) => format!("The goal used up its token budget: {goal}"),
            Self::GoalPaused(goal) => format!("Goal paused: {goal}"),
            Self::GoalResumed(goal) => format!("Goal resumed: {goal}"),
            Self::GoalPausedOldCodex => {
                "Goal paused: this Codex cannot take the chat's new mode while a goal is set. \
                 Update Codex."
                    .into()
            }
            Self::NotRunOldCodex(command) => format!(
                "{command} did not run: this Codex would run it with the last message's rights, \
                 not the chat's mode. Update Codex."
            ),
            Self::NothingToCompact => "Nothing to compact yet".into(),
            Self::CompactAlone => "/compact takes no text in Codex".into(),
            Self::NoRepository => "There is no repository to review".into(),
            Self::GitFailed(error) => format!("Git cannot read the repository to review: {error}"),
        }
    }

    /// What a goal that came to `goal.state` by itself is said with; `None` while it goes on.
    pub(crate) fn of_state(goal: &Goal) -> Option<Self> {
        let text = goal.text.clone();
        match goal.state {
            GoalState::Active => None,
            GoalState::Paused => Some(Self::GoalPaused(text)),
            GoalState::Blocked => Some(Self::GoalBlocked(text)),
            GoalState::UsageLimited => Some(Self::GoalUsageLimited(text)),
            GoalState::BudgetLimited => Some(Self::GoalBudgetLimited(text)),
            GoalState::Reached => Some(Self::GoalReached(goal.clone())),
        }
    }
}
