//! What goes wrong, in the words Glint says it with.

use std::fmt;

/// Why an extension's component cannot run in this Glint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// It was built for an API newer than every version this Glint gives.
    NeedsNewerGlint {
        /// The version it was built for, as written (`0.2`, or `0.2.0` from its WIT).
        api: String,
    },
    /// It was built for an API version that no Glint gives (older than the first one,
    /// or not a version at all).
    UnknownApi {
        /// What its manifest or its component names.
        api: String,
    },
    /// It imports something Glint does not give: a network, for example.
    Imports {
        /// The package when Glint gives nothing from it (`wasi:sockets`), else the
        /// interface (`wasi:cli/run`).
        name: String,
    },
    /// Its file cannot be read.
    Read {
        /// The message of the system's error.
        message: String,
    },
    /// It is not a component this API can run: not WebAssembly, a core module, or one
    /// whose exports do not match the API's world.
    Invalid {
        /// What wasmtime said.
        message: String,
    },
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::NeedsNewerGlint { .. } => f.write_str("Needs a newer Glint"),
            LoadError::UnknownApi { api } => {
                write!(
                    f,
                    "it was built for extension API {api}, which no Glint gives"
                )
            }
            LoadError::Imports { name } => {
                write!(f, "imports {name}, which Glint does not give")
            }
            LoadError::Read { message } => write!(f, "its code cannot be read: {message}"),
            LoadError::Invalid { message } => {
                write!(f, "its code is not a component Glint can run: {message}")
            }
        }
    }
}

impl std::error::Error for LoadError {}

/// Why an extension's code was stopped. Its instance is dropped, and the next call
/// starts it again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    /// It ran past its time: 2 s for a hook, 30 s for a command, of its own running.
    Time,
    /// It asked for more memory than its limit.
    Memory {
        /// The limit, in bytes.
        limit: u64,
    },
    /// It trapped: a panic, `unreachable`, an out-of-bounds access, or an exit.
    Trap {
        /// What wasmtime said, for the log.
        message: String,
    },
}

/// An unusable guest response. Keep the parser's original location and
/// error category alongside the sentence shown to the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unusable {
    message: String,
    source: Option<glint_platform::error::Shared<serde_json::Error>>,
}

impl From<String> for Unusable {
    fn from(message: String) -> Self {
        Self {
            message,
            source: None,
        }
    }
}

impl From<&str> for Unusable {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

impl std::ops::Deref for Unusable {
    type Target = str;
    fn deref(&self) -> &str {
        &self.message
    }
}

/// Why a call into an extension gave no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallError {
    /// Its component cannot run in this Glint.
    Load(LoadError),
    /// Its code was stopped during the call.
    Stopped {
        /// Why.
        stop: Stop,
        /// This was its third stop within ten minutes: it stays off until Glint
        /// restarts.
        off: bool,
    },
    /// It stopped three times within ten minutes earlier, and stays off until Glint
    /// restarts.
    Off,
    /// No session in this instance. Reopen it with the current text of the document.
    SessionLost,
    /// It answered with an error of its own: its words.
    Failed(String),
    /// It answered with something Glint cannot use: a hook's options that are not JSON,
    /// a program that was not found. A whole sentence that names the hook.
    Unusable(Unusable),
    /// Glint refused the call, or what the extension asked for in its answer.
    Refused(String),
}

impl CallError {
    pub(crate) fn unusable(message: String) -> Self {
        Self::Unusable(message.into())
    }

    pub(crate) fn invalid_json(message: String, error: serde_json::Error) -> Self {
        Self::Unusable(Unusable {
            message,
            source: Some(error.into()),
        })
    }

    /// What Glint says about it in a notification, for the extension named `name`
    /// (`Lua Tools`): "The Lua Tools extension stopped: it ran past its time."
    pub fn sentence(&self, name: &str) -> String {
        match self {
            CallError::Load(LoadError::NeedsNewerGlint { .. }) => {
                format!("The {name} extension needs a newer Glint.")
            }
            CallError::Load(error) => format!("The {name} extension cannot run: {error}."),
            CallError::Stopped { stop, off } => {
                let why = match stop {
                    Stop::Time => "it ran past its time".to_string(),
                    Stop::Memory { limit } => {
                        format!("it used more than {} MB of memory", limit / (1024 * 1024))
                    }
                    Stop::Trap { .. } => "it crashed".to_string(),
                };
                if *off {
                    format!(
                        "The {name} extension stopped: {why}. It stopped three times in ten \
                         minutes and stays off until Glint restarts."
                    )
                } else {
                    format!("The {name} extension stopped: {why}.")
                }
            }
            CallError::SessionLost => format!("The {name} extension needs to reopen the view."),
            CallError::Off => format!(
                "The {name} extension is off until Glint restarts: it stopped three times in \
                 ten minutes."
            ),
            CallError::Failed(message) => format!("The {name} extension failed: {message}"),
            CallError::Refused(message) => message.clone(),
            CallError::Unusable(reason) => reason.message.clone(),
        }
    }
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CallError::Load(error) => error.fmt(f),
            CallError::Stopped { stop, .. } => match stop {
                Stop::Time => f.write_str("stopped: it ran past its time"),
                Stop::Memory { limit } => write!(f, "stopped: it used more than {limit} bytes"),
                Stop::Trap { message } => write!(f, "stopped: {message}"),
            },
            CallError::SessionLost => f.write_str("the view needs to be opened again"),
            CallError::Off => f.write_str("off until Glint restarts"),
            CallError::Failed(message) | CallError::Refused(message) => f.write_str(message),
            CallError::Unusable(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for CallError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Load(error) => Some(error),
            Self::Unusable(reason) => reason.source.as_deref().map(|e| e as _),
            _ => None,
        }
    }
}

impl From<LoadError> for CallError {
    fn from(error: LoadError) -> Self {
        CallError::Load(error)
    }
}
