//! Error type shared by the project layer (tree, file operations, index, search, watcher).
//!
//! Git has its own [`GitError`] because its failures carry command
//! output; it converts into [`Error::Git`].

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::git::GitError;

/// Result alias used throughout `glint-project`.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Everything that can go wrong in the project layer.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// An I/O operation on `path` failed.
    Io {
        /// The path the operation was working on.
        path: PathBuf,
        /// The underlying error.
        source: io::Error,
    },
    /// The destination of a create/rename/copy already exists.
    AlreadyExists(PathBuf),
    /// The path does not exist.
    NotFound(PathBuf),
    /// A tree [`NodeId`](crate::NodeId) refers to an entry that no longer exists.
    StaleNode,
    /// A user-supplied file name is not acceptable (empty, contains `/`, `.` or `..`, ...).
    InvalidName {
        /// The rejected name.
        name: String,
        /// Human readable reason.
        reason: &'static str,
    },
    /// The path is not inside the project root (or is the root where that is not allowed).
    OutsideRoot(PathBuf),
    /// A glob or regular expression could not be compiled.
    InvalidPattern {
        /// The offending pattern.
        pattern: String,
        /// The compiler's message.
        message: String,
    },
    /// A search was started with an empty pattern.
    EmptyPattern,
    /// The operation is not supported on this platform.
    Unsupported(&'static str),
    /// The file watcher could not be started or failed.
    Watch(String),
    /// The system has no watches left for the folder (and what is below it), so it is
    /// not watched. This is Linux: each folder of a project takes one inotify watch, and
    /// all programs of a user share `fs.inotify.max_user_watches` of them. The message
    /// says how to raise the limit.
    WatchLimit(PathBuf),
    /// A git command failed.
    Git(GitError),
}

impl Error {
    /// Wraps an [`io::Error`] for `path`, mapping the common kinds onto dedicated variants.
    pub fn io(path: impl AsRef<Path>, source: io::Error) -> Self {
        let path = path.as_ref().to_path_buf();
        match source.kind() {
            io::ErrorKind::NotFound => Error::NotFound(path),
            io::ErrorKind::AlreadyExists => Error::AlreadyExists(path),
            _ => Error::Io { path, source },
        }
    }

    /// Returns true when the error means "the path does not exist".
    pub fn is_not_found(&self) -> bool {
        matches!(self, Error::NotFound(_))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Error::AlreadyExists(path) => write!(f, "{} already exists", path.display()),
            Error::NotFound(path) => write!(f, "{} does not exist", path.display()),
            Error::StaleNode => f.write_str("the tree entry no longer exists"),
            Error::InvalidName { name, reason } => write!(f, "invalid name {name:?}: {reason}"),
            Error::OutsideRoot(path) => {
                write!(f, "{} is outside the project root", path.display())
            }
            Error::InvalidPattern { pattern, message } => {
                write!(f, "invalid pattern {pattern:?}: {message}")
            }
            Error::EmptyPattern => f.write_str("the search pattern is empty"),
            Error::Unsupported(what) => write!(f, "not supported on this platform: {what}"),
            Error::Watch(message) => write!(f, "file watcher error: {message}"),
            Error::WatchLimit(path) => write!(
                f,
                "cannot watch {} for changes: {}",
                path.display(),
                crate::watcher::WATCH_LIMIT_ADVICE
            ),
            Error::Git(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            Error::Git(err) => Some(err),
            _ => None,
        }
    }
}

impl From<GitError> for Error {
    fn from(err: GitError) -> Self {
        Error::Git(err)
    }
}
