//! What can go wrong when Glint asks a YouTrack server, in the kinds the UI treats
//! differently. No kind holds the token.

use std::fmt;
use std::io;
use std::sync::Arc;

/// A request to YouTrack that did not give an answer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// 401: the server does not accept the token.
    #[error("YouTrack did not accept the token.")]
    TokenRefused,
    /// 403: the token's account may not read this.
    #[error("The token's account may not read issues.")]
    NotAllowed,
    /// 404, or an answer that is not the API's: there is no YouTrack at the address.
    #[error("No YouTrack at {address}.")]
    NoYouTrack {
        /// The address asked.
        address: String,
    },
    /// The address answers with a redirect to another place, where the token is not sent.
    #[error("{address} leads to {to}. Connect with that address.")]
    Moved {
        /// The address asked.
        address: String,
        /// The origin it leads to.
        to: String,
    },
    /// 404 for one issue: it was deleted, or the token's account does not see it.
    #[error("{id} was deleted, or the token's account does not see it.")]
    NoIssue {
        /// The issue as it was asked for: its id, or its database id.
        id: String,
    },
    /// 400 to a query, in YouTrack's own words.
    #[error("{0}")]
    Query(String),
    /// The server could not be reached, or its certificate is not trusted.
    #[error("Could not reach {address}: {reason}")]
    Unreachable {
        /// The address asked.
        address: String,
        /// Why, as the system says it. Text, not the error itself: the token is taken out of
        /// it.
        reason: String,
    },
    /// 429 or 5xx.
    #[error("YouTrack is busy or down ({status}).")]
    Busy {
        /// The HTTP status.
        status: u16,
    },
    /// A file larger than Glint copies.
    #[error("The file is larger than Glint copies.")]
    TooLarge,
    /// The file could not be written on this computer. Whoever gave the place to write to
    /// knows its path.
    #[error("Could not write the file: {0}")]
    Write(#[source] WriteError),
    /// Another answer that is not a success.
    #[error("YouTrack answered {status}: {message}")]
    Refused {
        /// The HTTP status.
        status: u16,
        /// YouTrack's words, or the status's reason.
        message: String,
    },
}

/// The system's error of a write, which can be cloned and compared as the other kinds are.
#[derive(Debug, Clone)]
pub struct WriteError(Arc<io::Error>);

impl From<io::Error> for WriteError {
    fn from(error: io::Error) -> Self {
        Self(Arc::new(error))
    }
}

impl PartialEq for WriteError {
    fn eq(&self, other: &Self) -> bool {
        self.0.kind() == other.0.kind() && self.0.to_string() == other.0.to_string()
    }
}

impl Eq for WriteError {}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for WriteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&*self.0)
    }
}
