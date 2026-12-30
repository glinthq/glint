//! What can go wrong when Glint asks GitHub, in the kinds the UI treats differently.

use std::fmt;

use crate::remote::Repo;
use crate::time::Timestamp;

/// A request to GitHub that did not give an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// 401: GitHub does not accept the token any more. The app signs out.
    SignedOut,
    /// 404: the repository (or the thing asked for) is not there for this sign-in. GitHub
    /// answers 404 rather than 403 for a private repository the token cannot see.
    NoAccess,
    /// 403 or 429 with `x-ratelimit-remaining: 0`: the hourly limit is used up until `until`
    /// (`x-ratelimit-reset`).
    Limited {
        /// When GitHub resets the limit.
        until: Timestamp,
    },
    /// 404 or 410 for a job's log: GitHub keeps logs for a limited time.
    NoLog,
    /// 301: the repository was renamed or transferred, and the remote still has its old
    /// name (git follows GitHub's redirect; the API answers with a 301).
    Moved,
    /// The answer is larger than Glint reads (a log over 64 MB).
    TooLarge,
    /// A write (re-run, cancel, dispatch) refused with 403 and GitHub's words for a token
    /// without the permission ("Resource not accessible by personal access token"): the
    /// sign-in can only read Actions.
    CannotWrite,
    /// A write about something GitHub does not have (404): a run that is gone, a workflow
    /// whose file is not on GitHub.
    NotFound,
    /// 409 to a cancel: the run has already finished.
    Finished,
    /// Another answer that is not a success, with GitHub's own message.
    Refused {
        /// The HTTP status.
        status: u16,
        /// GitHub's `message`, or the status's reason when it gave none.
        message: String,
    },
    /// GitHub could not be reached, or its answer could not be read.
    Network(String),
}

impl Error {
    /// The error in words for the Actions tool, about `repo`: GitHub's message in its own
    /// words, "This sign-in cannot see `owner/repo`" for a 404, and until when the limit
    /// holds, in the local time of day.
    pub fn describe(&self, repo: &Repo) -> String {
        match self {
            Error::NoAccess => format!("This sign-in cannot see {repo}"),
            Error::Moved => format!(
                "{repo} has moved on GitHub: point the remote at its new address (git remote set-url)"
            ),
            other => other.to_string(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::SignedOut => f.write_str("GitHub refused the saved sign-in. Sign in again."),
            Error::NoAccess => f.write_str("This sign-in cannot see this repository"),
            Error::NoLog => f.write_str(
                "GitHub has no log for this job any more (logs are kept for a limited time)",
            ),
            Error::Moved => f.write_str(
                "The repository has moved on GitHub: point the remote at its new address (git remote set-url)",
            ),
            Error::TooLarge => {
                f.write_str("The log is larger than Glint reads (64 MB): open it on GitHub")
            }
            Error::CannotWrite => f.write_str("This token can only read Actions"),
            Error::NotFound => f.write_str("GitHub has no such run any more"),
            Error::Finished => f.write_str("The run has already finished"),
            Error::Limited { until } => {
                write!(f, "GitHub's limit is reached until {}", clock(*until))
            }
            Error::Refused { message, .. } => f.write_str(message),
            Error::Network(message) => write!(f, "Could not reach GitHub: {message}"),
        }
    }
}

impl std::error::Error for Error {}

/// A moment as the local time of day: `14:05`.
pub fn clock(at: Timestamp) -> String {
    use chrono::TimeZone as _;
    match chrono::Local.timestamp_opt(at.0, 0).single() {
        Some(local) => local.format("%H:%M").to_string(),
        None => chrono::DateTime::from_timestamp(at.0, 0)
            .map(|utc| utc.format("%H:%M UTC").to_string())
            .unwrap_or_default(),
    }
}
