//! What Glint itself says of a started chat that waits for the person or could not start.
//! The record and the agents are told it in English; the person reads it in their language.

use std::fmt;

use glint_l10n::{Locale, tr, trn};

/// One of Glint's own sentences about a started chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum About {
    /// Its agent asks something, and the question has no words of its own.
    Question,
    /// The setup of its worktree failed, was stopped, or may not run.
    Setup,
    /// Its folder is not trusted.
    Trust,
    /// An MCP server of it asks for something, in its own words.
    Asks { server: String, message: String },
    /// Its agent, named so, lacks something.
    NotReady(String),
    /// Its agent, named so, is not on this machine.
    NotInstalled(String),
    /// A task of the main chat's waits.
    Task(TaskWaits),
}

/// What a task the main chat made waits for the person to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskWaits {
    /// Its plan is ready.
    ApprovePlan,
    /// Its agent, named so, stopped before the task was done.
    Stopped(String),
    /// It is in review.
    Review,
    /// The reviewer found nothing open.
    Merge,
    /// The reviewer sent it back this many times.
    Decide(u32),
    /// Its loop stopped by itself: why.
    Loop(String),
}

impl TaskWaits {
    fn words(&self, locale: Locale) -> String {
        match self {
            TaskWaits::ApprovePlan => tr!(locale, "to approve its plan").to_owned(),
            TaskWaits::Stopped(agent) => tr!(
                locale,
                "its agent, {agent}, stopped before the task was done",
                agent = agent
            ),
            TaskWaits::Review => tr!(locale, "to review it").to_owned(),
            TaskWaits::Merge => {
                tr!(locale, "to merge it: the reviewer found nothing open").to_owned()
            }
            TaskWaits::Decide(rounds) => trn!(
                locale,
                *rounds,
                "to decide: the reviewer sent it back {n} time",
                "to decide: the reviewer sent it back {n} times"
            ),
            TaskWaits::Loop(why) => {
                tr!(
                    locale,
                    "to look at its loop, which stopped: {why}",
                    why = why
                )
            }
        }
    }

    fn read(text: &str) -> Option<Self> {
        if let Some(fixed) = [TaskWaits::ApprovePlan, TaskWaits::Review, TaskWaits::Merge]
            .into_iter()
            .find(|waits| waits.to_string() == text)
        {
            return Some(fixed);
        }
        if let Some(agent) = text
            .strip_prefix("its agent, ")
            .and_then(|text| text.strip_suffix(", stopped before the task was done"))
        {
            return Some(TaskWaits::Stopped(agent.to_owned()));
        }
        if let Some(why) = text.strip_prefix("to look at its loop, which stopped: ") {
            return Some(TaskWaits::Loop(why.to_owned()));
        }
        let rounds = text
            .strip_prefix("to decide: the reviewer sent it back ")?
            .split(' ')
            .next()?;
        let waits = TaskWaits::Decide(rounds.parse().ok()?);
        (waits.to_string() == text).then_some(waits)
    }
}

/// As the record keeps it and the agent is told it.
impl fmt::Display for TaskWaits {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.words(Locale::En))
    }
}

impl About {
    /// The sentence in the language of `locale`.
    fn words(&self, locale: Locale) -> String {
        match self {
            About::Question => tr!(locale, "An answer to its question.").to_owned(),
            About::Setup => tr!(locale, "The setup of its worktree has not ended well.").to_owned(),
            About::Trust => tr!(
                locale,
                "Trust the folder: its agent starts only in a trusted one."
            )
            .to_owned(),
            About::Asks { server, message } => {
                format!(
                    "{}: {message}",
                    tr!(locale, "{server} asks", server = server)
                )
            }
            About::NotReady(agent) => {
                tr!(locale, "{agent} is not ready to start.", agent = agent)
            }
            About::NotInstalled(agent) => tr!(locale, "{agent} is not installed.", agent = agent),
            About::Task(waits) => waits.words(locale),
        }
    }

    /// The sentence `text` is, as the record keeps it; `None` for an agent's own words.
    fn read(text: &str) -> Option<Self> {
        if let Some(fixed) = [About::Question, About::Setup, About::Trust]
            .into_iter()
            .find(|about| about.to_string() == text)
        {
            return Some(fixed);
        }
        if let Some((server, message)) = text
            .strip_prefix(ASKS.0)
            .and_then(|text| text.split_once(ASKS.1))
        {
            return Some(About::Asks {
                server: server.to_owned(),
                message: message.to_owned(),
            });
        }
        if let Some(waits) = TaskWaits::read(text) {
            return Some(About::Task(waits));
        }
        // An agent's name is in front in English.
        [About::NotReady, About::NotInstalled]
            .into_iter()
            .find_map(|about| {
                let after = about(String::new()).to_string();
                let agent = text
                    .strip_suffix(&after)
                    .filter(|agent| !agent.is_empty())?;
                Some(about(agent.to_owned()))
            })
    }
}

/// What stands before and after the server's name in the record: words of its own, so that a
/// command that says "asks" is not taken for a question.
const ASKS: (&str, &str) = ("The MCP server \"", "\" asks: ");

/// As the record keeps it.
impl fmt::Display for About {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            About::Asks { server, message } => {
                write!(f, "{}{server}{}{message}", ASKS.0, ASKS.1)
            }
            _ => f.write_str(&self.words(Locale::En)),
        }
    }
}

/// `about` of a record or a message, as the person reads it.
pub(super) fn shown(about: &str, locale: Locale) -> String {
    let about = about.trim();
    About::read(about).map_or_else(|| about.to_owned(), |said| said.words(locale))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Glint's sentences are kept in English and read in the person's language; an agent's
    /// words stay as they are.
    #[test]
    fn glints_sentences_are_translated() {
        for about in [
            About::Question,
            About::Setup,
            About::Trust,
            About::NotReady("Goose".into()),
            About::NotInstalled("Claude Code".into()),
            About::Task(TaskWaits::ApprovePlan),
            About::Task(TaskWaits::Stopped("Codex".into())),
            About::Task(TaskWaits::Review),
            About::Task(TaskWaits::Merge),
            About::Task(TaskWaits::Decide(1)),
            About::Task(TaskWaits::Decide(3)),
            About::Task(TaskWaits::Loop("No progress in 3 rounds".into())),
        ] {
            let kept = about.to_string();
            assert_eq!(About::read(&kept).as_ref(), Some(&about), "{kept}");
            assert_eq!(shown(&kept, Locale::En), kept);
            let russian = shown(&kept, Locale::Ru);
            assert!(
                russian != kept && russian.chars().any(|c| ('а'..='я').contains(&c)),
                "{kept}: {russian}"
            );
        }
        let asks = About::Asks {
            server: "gh".into(),
            message: "Which repository?".into(),
        };
        let kept = asks.to_string();
        assert_eq!(kept, "The MCP server \"gh\" asks: Which repository?");
        assert_eq!(About::read(&kept), Some(asks));
        assert_eq!(shown(&kept, Locale::En), "gh asks: Which repository?");
        assert_eq!(shown(&kept, Locale::Ru), "gh спрашивает: Which repository?");
        let own = "Run this command? echo gh asks: git push";
        assert_eq!(shown(own, Locale::Ru), own);
        assert_eq!(shown("", Locale::Ru), "");
    }
}
