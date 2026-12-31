//! `/compact`, `/review` and `/goal` in a Codex chat. Codex's server knows no slash commands: each
//! is a request of the protocol, made here from the person's words.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use serde_json::{Value, json};

use crate::checkpoint::{self, Git};
use crate::models::SlashCommand;
use crate::process::Signal;
use crate::skills;

/// What a message that calls one of the commands asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// `/compact`.
    Compact,
    /// `/compact` with words, which Codex does not take.
    CompactWith,
    /// `/review`, with what follows it.
    Review(String),
    /// `/goal` with the goal.
    SetGoal(String),
    /// `/goal` alone.
    AskGoal,
    /// `/goal clear` and its other names.
    ClearGoal,
    /// `/goal pause`.
    PauseGoal,
    /// `/goal resume`.
    ResumeGoal,
    /// `/goal edit`: the goal goes back into the field, which is the interface's to do. Without
    /// one it says how the goal stands.
    EditGoal,
}

impl Command {
    /// The command `text` calls, if it calls one.
    pub fn of(text: &str) -> Option<Self> {
        let (name, words) = skills::called(text.trim())?;
        Some(match (name, words) {
            ("compact", "") => Self::Compact,
            ("compact", _) => Self::CompactWith,
            ("review", words) => Self::Review(words.to_string()),
            ("goal", "") => Self::AskGoal,
            // Claude Code's names for it.
            ("goal", words) if clears(words) => Self::ClearGoal,
            // The rest of Codex's own `/goal`: no goal is called that.
            ("goal", words) if words.eq_ignore_ascii_case("pause") => Self::PauseGoal,
            ("goal", words) if words.eq_ignore_ascii_case("resume") => Self::ResumeGoal,
            ("goal", words) if words.eq_ignore_ascii_case("edit") => Self::EditGoal,
            ("goal", words) => Self::SetGoal(words.to_string()),
            _ => return None,
        })
    }

    /// Whether it waits for the running turn to end: Codex would interrupt that turn.
    pub fn waits(&self) -> bool {
        matches!(self, Self::Compact | Self::Review(_))
    }

    /// Whether it starts a turn, and is in the thread as the person's message.
    pub fn starts_turn(&self) -> bool {
        matches!(self, Self::Compact | Self::Review(_) | Self::SetGoal(_))
    }

    /// Whether it looks at the goal or stops it: it starts no turn, and needs none.
    pub(crate) fn is_about_a_goal(&self) -> bool {
        matches!(
            self,
            Self::AskGoal | Self::EditGoal | Self::ClearGoal | Self::PauseGoal
        )
    }

    /// Whether it takes files with its words. What is attached stays in the field for another.
    pub fn takes_attachments(&self) -> bool {
        matches!(self, Self::Review(_) | Self::SetGoal(_))
    }

    /// Its name, as the person types it.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::Compact | Self::CompactWith => "/compact",
            Self::Review(_) => "/review",
            Self::SetGoal(_)
            | Self::AskGoal
            | Self::ClearGoal
            | Self::PauseGoal
            | Self::ResumeGoal
            | Self::EditGoal => "/goal",
        }
    }
}

fn clears(words: &str) -> bool {
    ["clear", "stop", "off", "reset", "none", "cancel"]
        .iter()
        .any(|word| words.eq_ignore_ascii_case(word))
}

/// The commands as the `/` list has them.
pub(crate) fn listed() -> Vec<SlashCommand> {
    [
        ("compact", "Summarize the conversation to free context", ""),
        (
            "review",
            "Review the uncommitted changes, or against a branch",
            "[branch or instructions]",
        ),
        (
            "goal",
            "Set a goal Codex works towards until it is reached",
            "[goal | clear | edit | pause | resume]",
        ),
    ]
    .map(|(name, description, argument_hint)| SlashCommand {
        name: name.into(),
        description: description.into(),
        argument_hint: argument_hint.into(),
    })
    .to_vec()
}

/// What `/review` needs to know to choose its target.
#[derive(Clone, Debug, Default)]
pub(crate) struct ReviewAsk {
    pub words: String,
    /// The words name files, which a branch does not.
    pub attached: bool,
    /// What the chat's worktree was made from: a branch, else a commit.
    pub base: Option<String>,
    pub cwd: PathBuf,
    pub git: Git,
    /// The chat works on another machine: its repository cannot be asked here.
    pub remote: bool,
}

/// Why `/review` does not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NoTarget {
    NoRepository,
    /// Git would not say: it could not start, or refuses the folder.
    Git(String),
}

impl ReviewAsk {
    /// The `target` of `review/start`. Runs git: not for the thread that draws.
    fn target(&self) -> Result<Value, NoTarget> {
        let ask = |args: &[&str]| {
            let mut ask = checkpoint::base_command(&self.cwd, &self.git, None);
            // Its words in English: one of them is looked for below.
            ask.args(args).env("LC_ALL", "C");
            checkpoint::run(ask)
        };
        let git = |args: &[&str]| ask(args).ok();
        if !self.remote {
            match ask(&["rev-parse", "--is-inside-work-tree"]) {
                Ok(answer) if answer.stdout.starts_with(b"true") => {}
                Ok(_) => return Err(NoTarget::NoRepository),
                Err(error) => {
                    let error = error.to_string();
                    log::warn!("codex: no review of {}: {error}", self.cwd.display());
                    return Err(if error.contains("not a git repository") {
                        NoTarget::NoRepository
                    } else {
                        NoTarget::Git(error)
                    });
                }
            }
        }
        let words = self.words.trim();
        if words.is_empty() {
            let Some(base) = &self.base else {
                return Ok(json!({ "type": "uncommittedChanges" }));
            };
            // Codex compares with `git diff <base>`, which has no file git does not track. Whether
            // there are such files on another machine is not known here.
            let untracked = self.remote
                || git(&["ls-files", "--others", "--exclude-standard"])
                    .is_some_and(|answer| !answer.stdout.is_empty());
            if untracked {
                return Ok(custom(&format!(
                    "Review the code changes against the base '{base}': everything `git diff \
                     $(git merge-base HEAD '{base}')` shows, and the new files git does not \
                     track yet (`git ls-files --others --exclude-standard`). Provide \
                     prioritized, actionable findings."
                )));
            }
            return Ok(json!({ "type": "baseBranch", "branch": base }));
        }
        let one_word = !self.attached && !words.contains(char::is_whitespace);
        let is_branch = |name: &str| {
            ["refs/heads/", "refs/remotes/"].iter().any(|kind| {
                git(&["show-ref", "--verify", "--quiet", &format!("{kind}{name}")]).is_some()
            })
        };
        if one_word && !self.remote && is_branch(words) {
            return Ok(json!({ "type": "baseBranch", "branch": words }));
        }
        Ok(custom(words))
    }
}

fn custom(instructions: &str) -> Value {
    json!({ "type": "custom", "instructions": instructions })
}

/// A review's target being found out, on a thread of its own.
pub(crate) struct Finding(Receiver<Result<Value, NoTarget>>);

impl Finding {
    /// Starts; `signal` is notified when the answer is there.
    pub fn start(ask: ReviewAsk, signal: Arc<Signal>) -> Self {
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            // The chat may have been closed meanwhile.
            sender.send(ask.target()).ok();
            signal.notify();
        });
        Self(receiver)
    }

    /// The answer, once it is there.
    pub fn take(&self) -> Option<Result<Value, NoTarget>> {
        match self.0.try_recv() {
            Ok(answer) => Some(answer),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(NoTarget::NoRepository)),
        }
    }
}

/// The words of a command with what is attached to it named after them.
pub(crate) fn with_mentions(
    words: &str,
    attachments: &[crate::Attachment],
    cwd: &Path,
    here: bool,
) -> String {
    let named = attachments.iter().map(|a| a.mention_for(cwd, here));
    let mentions: Vec<String> = named.collect();
    match (words.trim(), mentions.is_empty()) {
        (words, true) => words.to_string(),
        ("", false) => mentions.join(" "),
        (words, false) => format!("{words}\n\n{}", mentions.join(" ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder outside a repository is not a git that does not answer.
    #[test]
    fn why_there_is_nothing_to_review() {
        let folder = glint_platform::temp::run_dir("glint-codex-no-target");
        std::fs::create_dir_all(&folder).unwrap();
        let ask = |program: &str| ReviewAsk {
            cwd: folder.clone(),
            git: Git {
                program: program.into(),
                ..Git::default()
            },
            ..ReviewAsk::default()
        };
        assert_eq!(ask("git").target(), Err(NoTarget::NoRepository));
        let error = ask("/nonexistent/git").target().unwrap_err();
        assert!(
            matches!(&error, NoTarget::Git(why) if why.contains("could not start")),
            "{error:?}"
        );
        std::fs::remove_dir_all(&folder).ok();
    }

    #[test]
    fn words_that_call_a_command() {
        let review = |words: &str| Some(Command::Review(words.into()));
        for (text, command) in [
            ("/compact", Some(Command::Compact)),
            ("/compact the start", Some(Command::CompactWith)),
            ("/review", review("")),
            ("/review main", review("main")),
            ("/review look at\nthe locks", review("look at\nthe locks")),
            ("/goal", Some(Command::AskGoal)),
            ("/goal Stop", Some(Command::ClearGoal)),
            ("/goal cancel", Some(Command::ClearGoal)),
            (
                "/goal stop the leak",
                Some(Command::SetGoal("stop the leak".into())),
            ),
            ("/goal pause", Some(Command::PauseGoal)),
            ("/goal Resume", Some(Command::ResumeGoal)),
            ("/goal edit", Some(Command::EditGoal)),
            (
                "/goal edit the readme",
                Some(Command::SetGoal("edit the readme".into())),
            ),
            ("/goals", None),
            ("review", None),
            ("see /review", None),
        ] {
            assert_eq!(Command::of(text), command, "{text}");
        }
    }
}
