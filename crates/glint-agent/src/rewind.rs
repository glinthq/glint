//! Going back in a chat and forking it: where an agent's new session starts — the point in the
//! agent's own record just before a message of the person's, or after a turn — and why a message
//! has none.
//!
//! Each agent names its points its own way. Claude Code starts a session from any entry
//! of its transcript (`--resume <id> --fork-session --resume-session-at <uuid>`): the
//! entry before a message is the message's `parentUuid`, read from the transcript when
//! the chat goes back ([`Plan::find`]). Codex forks a thread through a turn
//! (`thread/fork` with `lastTurnId`), and an ACP agent at a fork cursor it named
//! (`session/fork` with `cursorId`): the chat keeps those as they come
//! ([`crate::thread::Thread::mark_for`]). The old session is never changed: the chat goes
//! on in a new one, and the old one stays in Past Chats.

use std::path::PathBuf;

use crate::protocol::Refusal;
use crate::thread::EntryId;

/// Where a chat's new session starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForkPoint {
    /// A session with nothing in it: the chat keeps nothing the agent has.
    Fresh,
    /// The session `session` up to `at` — Claude Code: an entry of its transcript; Codex:
    /// the last turn kept; an ACP agent: a fork cursor — or all of it (`None`).
    From { session: String, at: Option<String> },
}

/// Why a chat cannot go back to a message, or be forked there, now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhyNot {
    /// A turn runs: the agent is stopped first.
    Running,
    /// No turn runs, but a workflow of the chat does: going back would end it, and its agents may
    /// be writing the files that would go back.
    WorkflowRuns,
    /// Forking: the turn of that message still runs.
    TurnRunning,
    /// The message was sent while a turn ran: it joined that turn or waited for it, and
    /// the agent's record has no point just before it.
    SentDuringTurn,
    /// The conversation was compacted after it: the agent no longer has it.
    Compacted,
    /// The agent named no point to start a session there: an ACP agent without fork
    /// cursors, a chat read back without them, a message Glint did not name.
    NoPoint,
    /// An ACP agent that cannot open a chat again (it offers neither `session/load` nor
    /// `session/resume`): the new session is forked by a new process of it, which would not
    /// find this chat's session.
    NotReopened,
    /// Not a message of the person's (Edit, Rewind), or not in the chat.
    NotAMessage,
    /// The chat works on another machine, whose files Glint keeps no snapshots of.
    OtherMachine,
}

/// What a chat keeps when it goes back or is forked, and how to find where the new
/// session starts ([`crate::Session::plan_back`], [`crate::Session::plan_fork`]). Finding
/// it may read a transcript: [`Plan::find`] runs off the UI thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The first entry the chat leaves (`None`: it keeps all of it).
    pub keep_before: Option<EntryId>,
    pub(crate) how: How,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum How {
    /// The agent named it already.
    Known(ForkPoint),
    /// Claude Code: the entry before the message `uuid`, in the first transcript of
    /// `sessions` (in the chat's folder `cwd`) that has the message: the chat's session
    /// first, then those it came from, the latest first.
    Parent {
        uuid: String,
        sessions: Vec<String>,
        cwd: PathBuf,
    },
}

/// A [`Plan`] with its point found: [`crate::Session::go_back`] and
/// [`crate::Session::forked`] take it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The first entry the chat leaves (`None`: it keeps all of it).
    pub keep_before: Option<EntryId>,
    pub point: ForkPoint,
}

/// Why a new session has nowhere to start.
#[derive(Debug, thiserror::Error)]
pub enum FindError {
    #[error("Could not read Claude Code's record: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    /// None of the chat's transcripts has the message.
    #[error("Claude Code's record of this chat does not have this message.")]
    NoMessage,
}

impl Plan {
    /// Finds where the new session starts: for Claude Code it reads the transcripts of the
    /// chat's sessions, so it runs off the UI thread. The error says why there is none.
    pub fn find(self) -> Result<Found, FindError> {
        let cwd = match &self.how {
            How::Parent { cwd, .. } => cwd.clone(),
            How::Known(_) => PathBuf::new(),
        };
        self.find_with(|session| {
            crate::history::project_dir(&cwd).map(|dir| dir.join(format!("{session}.jsonl")))
        })
    }

    /// [`find`](Self::find), with the transcript of a session where `transcript` says.
    pub fn find_with(
        self,
        transcript: impl Fn(&str) -> Option<PathBuf>,
    ) -> Result<Found, FindError> {
        let point = match self.how {
            How::Known(point) => point,
            How::Parent { uuid, sessions, .. } => {
                let mut found = None;
                for session in &sessions {
                    let Some(path) = transcript(session) else {
                        continue;
                    };
                    match crate::history::parent_of(&path, &uuid) {
                        Ok(Some(parent)) => {
                            found = Some(match parent {
                                Some(parent) => ForkPoint::From {
                                    session: session.clone(),
                                    at: Some(parent),
                                },
                                // The session's first message: nothing before it.
                                None => ForkPoint::Fresh,
                            });
                            break;
                        }
                        Ok(None) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(source) => return Err(FindError::Read { path, source }),
                    }
                }
                found.ok_or(FindError::NoMessage)?
            }
        };
        Ok(Found {
            keep_before: self.keep_before,
            point,
        })
    }
}

/// What Claude Code said putting its files back to a message would change, or changed (its answer
/// to `rewind_files`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rewound {
    /// It can put them back (a dry run), or did.
    pub can_rewind: bool,
    /// Why it cannot: "No file checkpoint found for this message".
    pub error: Option<String>,
    /// The files, as Claude Code names them.
    pub files: Vec<String>,
    pub insertions: u64,
    pub deletions: u64,
}

impl Rewound {
    /// Reads Claude Code's answer (`canRewind`, `error`, `filesChanged`, `insertions`,
    /// `deletions`).
    pub(crate) fn from_answer(answer: &serde_json::Value) -> Self {
        let count = |key: &str| answer.get(key).and_then(serde_json::Value::as_u64);
        Self {
            can_rewind: answer.get("canRewind").and_then(serde_json::Value::as_bool) == Some(true),
            error: answer
                .get("error")
                .and_then(serde_json::Value::as_str)
                .filter(|error| !error.trim().is_empty())
                .map(str::to_string),
            files: answer
                .get("filesChanged")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_string)
                .collect(),
            insertions: count("insertions").unwrap_or(0),
            deletions: count("deletions").unwrap_or(0),
        }
    }
}

/// Why there is no answer about the files.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FilesError {
    #[error(transparent)]
    Refused(#[from] Refusal),
    /// Claude Code was gone before it answered: how.
    #[error("{0}")]
    Gone(String),
}

/// Claude Code's answer to a `rewind_files` request ([`crate::Session::rewind_files`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilesAnswer {
    /// It was a dry run: nothing was changed.
    pub dry_run: bool,
    /// What it said, or the request's failure.
    pub result: Result<Rewound, FilesError>,
}
