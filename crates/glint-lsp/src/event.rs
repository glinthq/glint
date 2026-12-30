//! What the servers report, as the app shows it.

use std::ops::Range;
use std::path::PathBuf;

use glint_text::Point;

/// A server session (a restart is a new one).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ServerId(pub u32);

/// Where a server is in its life.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerState {
    /// Started, `initialize` not answered yet.
    Starting,
    /// Ready.
    Running,
    /// Stopped because it was asked to.
    Stopped,
    /// It could not start (never answered `initialize`): why, in its words.
    Failed(String),
    /// It ended on its own after it had started.
    Crashed(String),
    /// It cannot start until something is done: its extension's download failed, or it needs
    /// Node.js.
    Unavailable(Unavailable),
}

/// Why a server from an extension cannot start, and what helps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unavailable {
    /// What to tell the person: "Could not download TypeScript 7.0.2 from
    /// registry.npmjs.org: answered 503."
    pub message: String,
    /// The extension whose download it is.
    pub extension: String,
    /// What helps.
    pub remedy: Remedy,
}

/// What helps a server that cannot start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remedy {
    /// Downloading again (Try Again).
    TryAgain,
    /// Installing Node.js (Install Guide).
    InstallNode,
    /// Nothing Glint can offer.
    None,
}

/// How bad a [`Diagnostic`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Severity {
    /// An error.
    Error,
    /// A warning.
    Warning,
    /// Information.
    Info,
    /// A hint.
    Hint,
}

/// A problem a server reports in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// Where: rows and **byte** columns of the text the server has (for a
    /// file that is not open and could not be read, the server's own
    /// columns).
    pub range: Range<Point>,
    /// How bad.
    pub severity: Severity,
    /// What it says.
    pub message: String,
    /// Who says it inside the server (`rustc`, `clippy`, `ts`, `Pyright`).
    pub source: Option<String>,
    /// Its code (`E0308`, `2304`, `reportMissingImports`).
    pub code: Option<String>,
    /// The code is unused (drawn faded).
    pub unnecessary: bool,
    /// The code is deprecated (drawn struck through).
    pub deprecated: bool,
    /// The diagnostic as the server sent it: a code action request sends it
    /// back.
    pub raw: serde_json::Value,
}

/// A message's weight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// An error.
    Error,
    /// A warning.
    Warning,
    /// Information.
    Info,
    /// A log line.
    Log,
}

impl Level {
    /// The protocol's `MessageType` (1 error … 4 log, 5 debug).
    pub fn from_lsp(kind: u64) -> Self {
        match kind {
            1 => Level::Error,
            2 => Level::Warning,
            3 => Level::Info,
            _ => Level::Log,
        }
    }
}

/// Work a server reports (indexing, loading the workspace).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    /// The server's token for this piece of work.
    pub token: String,
    /// Its title (on `begin`).
    pub title: Option<String>,
    /// What it is doing now.
    pub message: Option<String>,
    /// How far, 0–100.
    pub percentage: Option<u32>,
    /// It ended.
    pub done: bool,
}

/// Something a server did, for the app.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A server's state changed.
    State {
        /// The server.
        server: ServerId,
        /// Its new state.
        state: ServerState,
    },
    /// The diagnostics of one file from one server; they replace that
    /// server's earlier ones for the file (an empty list clears them).
    Diagnostics {
        /// The server.
        server: ServerId,
        /// The file.
        path: PathBuf,
        /// What it says.
        diagnostics: Vec<Diagnostic>,
    },
    /// Work in progress.
    Progress {
        /// The server.
        server: ServerId,
        /// The work.
        progress: Progress,
    },
    /// Something the server wants the person to read.
    Message {
        /// The server.
        server: ServerId,
        /// How important.
        level: Level,
        /// The text.
        text: String,
    },
    /// The server asks for edits to be made (`workspace/applyEdit`, while a
    /// command it was asked to run runs); answer with
    /// [`crate::Server::answer_apply_edit`].
    ApplyEdit {
        /// The server.
        server: ServerId,
        /// Which request this is.
        id: u64,
        /// What the edit is, if the server says (`Extract into function`).
        label: Option<String>,
        /// The workspace edit (see [`crate::features::workspace_edit`]).
        edit: serde_json::Value,
    },
}
