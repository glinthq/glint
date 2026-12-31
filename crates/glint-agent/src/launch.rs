//! What starts an agent's program, here or on another machine, and why there is none to start.

use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use crate::agent::Agent;

/// What [`Launch::untrusted_args`] is: the folder and the variables the CLI starts with, to
/// the arguments and files that keep the folder's configuration out.
pub type UntrustedArgs = fn(&Path, &[(String, String)]) -> crate::untrusted::UntrustedStart;

/// What [`Launch::folder_args`] is: changes the arguments for the folder.
pub type FolderArgs = Box<dyn FnOnce(&Path, &mut Vec<String>) + Send>;

/// Why there is no program to run, in words the chat shows.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProgramError {
    /// The agent's program is not where it was looked for.
    #[error("{}", not_found(*agent, configured))]
    NotFound {
        agent: Agent,
        /// The agent's path setting (empty: the usual places were looked in).
        configured: String,
    },
    /// An ACP agent in a folder the person has not trusted.
    #[error("{}", untrusted_refusal(name))]
    Untrusted { name: String },
    /// No `ssh` to reach the machine `name` with.
    #[error(
        "ssh was not found, so {name} cannot be reached. Install OpenSSH or set \"glint.sshPath\"."
    )]
    NoSsh { name: String },
}

impl ProgramError {
    /// `agent` was not found; `configured` is its path setting.
    pub(crate) fn not_found(agent: Agent, configured: &str) -> Self {
        Self::NotFound {
            agent,
            configured: configured.to_string(),
        }
    }
}

/// What to run, decided off the UI thread.
pub struct Launch {
    /// Finds the binary, or says why it can't (shown in the chat).
    pub program: Box<dyn FnOnce() -> Result<PathBuf, ProgramError> + Send>,
    /// The arguments after the program.
    pub args: Vec<String>,
    /// Variables the child is started with (an ACP agent's).
    pub env: Vec<(String, String)>,
    pub cwd: PathBuf,
    /// Variables the child must not inherit.
    pub without_env: &'static [&'static str],
    /// What the CLI is started with in a folder the person has not trusted
    /// ([`crate::program_path::use_trust`]), so that it runs none of the folder's own configuration
    /// ([`crate::untrusted::claude_start`] for Claude Code): arguments added after `args`, and
    /// files removed once the CLI has ended. Asked for the folder on the thread that starts the
    /// CLI: it may read and write files. It is given the variables the CLI is started with (a
    /// profile's `CLAUDE_CONFIG_DIR`). `None`: nothing.
    pub untrusted_args: Option<UntrustedArgs>,
    /// Changes the arguments for the folder on the thread that starts the CLI, which may
    /// read files there ([`crate::process`] for Claude Code). `None`: nothing.
    pub folder_args: Option<FolderArgs>,
}

impl Launch {
    /// The same once `first` is over, waited for on the thread that starts the program.
    pub(crate) fn after(self, first: Option<JoinHandle<()>>) -> Self {
        let Some(first) = first else {
            return self;
        };
        let program = self.program;
        Self {
            program: Box::new(move || {
                if first.join().is_err() {
                    log::warn!("a background thread panicked");
                }
                program()
            }),
            ..self
        }
    }
}

/// Why the agent called `name` did not start in a folder the person has not trusted
/// ([`crate::acp::starts_in`]).
pub fn untrusted_refusal(name: &str) -> String {
    format!(
        "{name} can run this folder's hooks and servers, so it starts only in a trusted folder."
    )
}

/// Why `agent` could not be started.
pub(crate) fn not_found(agent: Agent, configured: &str) -> String {
    let setting = agent.path_setting_name();
    match agent.install_url() {
        guide if configured.trim().is_empty() && !guide.is_empty() => format!(
            "{} was not found. Install it ({guide}) or set \"{setting}\" in settings.",
            agent.product(),
        ),
        _ if configured.trim().is_empty() => {
            format!(
                "{} was not found. Set \"{setting}\" in settings.",
                agent.product()
            )
        }
        _ => format!("\"{configured}\" ({setting}) was not found."),
    }
}
