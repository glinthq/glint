//! Questions about a chat, answered beside it: `/btw` in either agent. The chat's conversation, its
//! turn and its record know nothing of them.
//!
//! This is the list the chat's panel shows. How a question reaches its agent is
//! [`crate::Session::ask_beside`]'s: Claude Code has a request for it, and Codex answers in a
//! fork of the chat's thread that is written nowhere.

use crate::protocol::{Refusal, SideAnswer};

/// How many of the earlier questions go in front of the next one.
const EARLIER: usize = 10;

/// How many characters they take together at most.
const EARLIER_CHARS: usize = 20_000;

/// A question asked beside the chat, and its answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SideQuestion {
    /// Its number, unique in the chat.
    pub id: u64,
    /// The person's words.
    pub question: String,
    /// The answer as far as it is written (Markdown).
    pub answer: String,
    /// Where it stands.
    pub state: SideState,
}

/// Where a side question stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SideState {
    /// The agent has yet to answer, or still writes.
    Waiting {
        /// The model's API failed, and Claude Code asks it again.
        retrying: bool,
    },
    /// The answer is whole.
    Answered,
    /// There is none.
    Failed(SideFailure),
}

/// Why a side question has no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SideFailure {
    /// This Claude Code does not know the request.
    Unsupported,
    /// The agent is not signed in.
    SignedOut,
    /// The connection to the machine of this name was lost.
    Lost(String),
    /// The agent said nothing.
    Empty,
    /// The agent ended before it answered.
    Ended,
    /// What the agent, or its end, says.
    Said(String),
}

/// Why nothing can be asked beside a chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoSide {
    /// Its agent has no side questions.
    Agent(crate::Agent),
    /// The chat has said nothing yet.
    NothingSaid,
}

/// The questions asked beside a chat, oldest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Side {
    items: Vec<SideQuestion>,
    last: u64,
    revision: u64,
}

impl Side {
    /// The questions, oldest first.
    pub fn items(&self) -> &[SideQuestion] {
        &self.items
    }

    /// Grows with every change.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The question that waits for its answer: one at a time.
    pub fn waiting(&self) -> Option<&SideQuestion> {
        self.items
            .last()
            .filter(|item| matches!(item.state, SideState::Waiting { .. }))
    }

    /// The question `id` as the agent gets it: the newest answered ones before it, for an
    /// agent that does not remember them.
    pub(crate) fn with_earlier(&self, id: u64) -> String {
        let question = self
            .items
            .iter()
            .find(|item| item.id == id)
            .map(|item| item.question.as_str())
            .unwrap_or_default();
        const HEAD: &str = "Questions asked beside this conversation before, with their answers:";
        let mut left = EARLIER_CHARS - HEAD.chars().count();
        let mut earlier: Vec<String> = Vec::new();
        let answered = self
            .items
            .iter()
            .rev()
            .filter(|item| item.id != id && item.state == SideState::Answered);
        for item in answered.take(EARLIER) {
            let mut text = format!(
                "\n\n[Question]\n{}\n[Answer]\n{}",
                item.question, item.answer
            );
            let mut chars = text.chars().count();
            if chars > left {
                if !earlier.is_empty() {
                    break;
                }
                // The newest one alone is too long: its beginning goes.
                text = text.chars().take(left - 1).chain(['…']).collect();
                chars = left;
            }
            left -= chars;
            earlier.push(text);
        }
        if earlier.is_empty() {
            return question.to_string();
        }
        earlier.reverse();
        format!(
            "{HEAD}{}\n\n[The question now]\n{question}",
            earlier.concat()
        )
    }

    pub(crate) fn ask(&mut self, question: &str) -> u64 {
        self.last += 1;
        self.revision += 1;
        self.items.push(SideQuestion {
            id: self.last,
            question: question.to_string(),
            answer: String::new(),
            state: SideState::Waiting { retrying: false },
        });
        self.last
    }

    /// The failed question `id` waits again, as the newest one. Returns why it had failed.
    pub(crate) fn again(&mut self, id: u64) -> Option<SideFailure> {
        if self.waiting().is_some() {
            return None;
        }
        let at = self
            .items
            .iter()
            .position(|item| item.id == id && matches!(item.state, SideState::Failed(_)))?;
        let mut item = self.items.remove(at);
        let state = std::mem::replace(&mut item.state, SideState::Waiting { retrying: false });
        item.answer.clear();
        self.items.push(item);
        self.revision += 1;
        match state {
            SideState::Failed(why) => Some(why),
            _ => None,
        }
    }

    /// Takes the waiting question back, and returns its words.
    pub(crate) fn take_back(&mut self) -> Option<String> {
        self.waiting()?;
        self.revision += 1;
        self.items.pop().map(|item| item.question)
    }

    /// Forgets every question. Their numbers are not used again.
    pub(crate) fn clear(&mut self) {
        self.items.clear();
        self.revision += 1;
    }

    /// The waiting question, if it is still the one of this number.
    fn asked(&mut self, id: u64) -> Option<&mut SideQuestion> {
        self.waiting().filter(|item| item.id == id)?;
        self.revision += 1;
        self.items.last_mut()
    }

    pub(crate) fn retrying(&mut self, id: u64, retrying: bool) {
        if let Some(item) = self.asked(id) {
            item.state = SideState::Waiting { retrying };
        }
    }

    /// The answer as far as it is written.
    pub(crate) fn writes(&mut self, id: u64, answer: &str) {
        if let Some(item) = self.asked(id) {
            item.answer = answer.to_string();
            item.state = SideState::Waiting { retrying: false };
        }
    }

    /// The answer is whole.
    pub(crate) fn answered(&mut self, id: u64) {
        if let Some(item) = self.asked(id) {
            item.state = if item.answer.trim().is_empty() {
                SideState::Failed(SideFailure::Empty)
            } else {
                SideState::Answered
            };
        }
    }

    /// There will be no answer.
    pub(crate) fn failed(&mut self, id: u64, why: SideFailure) {
        if let Some(item) = self.asked(id) {
            item.state = SideState::Failed(why);
        }
    }

    /// Claude Code answered.
    pub(crate) fn claude_answered(&mut self, id: u64, result: Result<SideAnswer, Refusal>) {
        match result {
            Ok(answer) if answer.synthetic => self.failed(id, own_words(&answer.text)),
            Ok(answer) => {
                self.writes(id, &answer.text);
                self.answered(id);
            }
            Err(refusal) if refusal.is_unsupported() => self.failed(id, SideFailure::Unsupported),
            Err(refusal) => self.failed(id, SideFailure::Said(refusal.text)),
        }
    }
}

/// What Claude Code wrote itself in an answer's place: "(API error: Not logged in · Please run
/// /login)".
fn own_words(text: &str) -> SideFailure {
    let text = text.trim();
    let bare = text
        .strip_prefix("(API error: ")
        .and_then(|text| text.strip_suffix(')'))
        .unwrap_or(text);
    if bare.contains("/login") {
        SideFailure::SignedOut
    } else if bare.is_empty() {
        SideFailure::Empty
    } else {
        SideFailure::Said(bare.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answered(side: &mut Side, question: &str, answer: &str) -> u64 {
        let id = side.ask(question);
        side.writes(id, answer);
        side.answered(id);
        id
    }

    /// The earlier questions go in front of the next one, the newest 10, oldest first, and never
    /// more than 20,000 characters of them.
    #[test]
    fn the_newest_earlier_questions_fit() {
        let mut side = Side::default();
        let first = side.ask("What is this?");
        assert_eq!(side.with_earlier(first), "What is this?");
        side.failed(first, SideFailure::Empty);

        for number in 1..=12 {
            answered(&mut side, &format!("q{number}"), &format!("a{number}"));
        }
        let next = side.ask("And now?");
        let text = side.with_earlier(next);
        assert!(text.ends_with("[The question now]\nAnd now?"), "{text}");
        let at = |part: &str| text.find(part);
        assert_eq!((at("q1\n"), at("q2\n")), (None, None), "the newest ten");
        assert!(at("q3\n") < at("q12\n") && at("q3\n").is_some(), "{text}");
        // One that failed taught the agent nothing.
        assert_eq!(at("What is this?"), None);
        assert_eq!(side.take_back(), Some("And now?".into()));

        // Whole ones only, and as many as fit, counted in characters.
        answered(&mut side, "long", &"я".repeat(15_000));
        answered(&mut side, "last", &"б".repeat(4_000));
        let next = side.ask("?");
        let text = side.with_earlier(next);
        assert!(text.contains("long") && text.contains("last"));
        side.take_back();
        answered(&mut side, "longer", &"в".repeat(6_000));
        let next = side.ask("?");
        let text = side.with_earlier(next);
        assert!(text.contains("longer") && text.contains("last") && !text.contains("long\n"));
        side.take_back();

        // The newest one alone is too long: its beginning goes.
        answered(&mut side, "huge", &"г".repeat(50_000));
        let next = side.ask("?");
        let text = side.with_earlier(next);
        let earlier = text.strip_suffix("\n\n[The question now]\n?").unwrap();
        assert_eq!(earlier.chars().count(), EARLIER_CHARS);
        assert!(earlier.contains("huge") && earlier.ends_with("г…"));
    }

    /// Only one waits at a time; a failed one goes again as the newest, a stale answer goes
    /// nowhere.
    #[test]
    fn one_question_at_a_time() {
        let mut side = Side::default();
        let first = side.ask("one");
        side.writes(first, "half an ans");
        side.failed(first, SideFailure::Ended);
        let second = answered(&mut side, "two", "2");
        assert_eq!(side.again(second), None, "it has its answer");
        assert_eq!(side.again(first), Some(SideFailure::Ended));
        assert_eq!(side.again(first), None, "it waits already");
        let order: Vec<&str> = side.items().iter().map(|i| i.question.as_str()).collect();
        assert_eq!(order, ["two", "one"]);
        assert_eq!(side.waiting().map(|item| item.answer.as_str()), Some(""));
        side.answered(second);
        assert!(side.waiting().is_some(), "another's answer");
        side.answered(first);
        assert_eq!(
            side.items()[1].state,
            SideState::Failed(SideFailure::Empty),
            "no words are no answer"
        );
        side.clear();
        assert!(side.ask("three") > second, "a number is not used twice");
    }

    #[test]
    fn what_claude_code_says_itself() {
        let own = |text: &str| {
            let mut side = Side::default();
            let id = side.ask("?");
            let text = text.to_string();
            side.claude_answered(
                id,
                Ok(SideAnswer {
                    text,
                    synthetic: true,
                }),
            );
            side.items()[0].state.clone()
        };
        assert_eq!(
            own("(API error: Not logged in · Please run /login)"),
            SideState::Failed(SideFailure::SignedOut)
        );
        assert_eq!(
            own("(API error: Overloaded)"),
            SideState::Failed(SideFailure::Said("Overloaded".into()))
        );
        assert_eq!(own(""), SideState::Failed(SideFailure::Empty));
    }
}
