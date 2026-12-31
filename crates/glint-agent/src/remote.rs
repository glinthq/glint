//! An agent's CLI on another machine, reached over SSH or a link.
//!
//! Claude Code's stream-json and the Codex app-server's JSON-RPC are lines on stdin and stdout, so
//! they go over `ssh -T` as they are: the chat on this machine reads and writes the same lines, and
//! its permission prompts, steering and Stop work unchanged. Only the start differs: the CLI is
//! started there, in the task's worktree there, through [`glint_platform::remote::Command`], with
//! the profile's folder of that machine (`{folder}/.glint-profiles/{profile id}`).
//!
//! A remote chat gets none of this machine's MCP servers: they name programs here.

use std::path::{Path, PathBuf};

use glint_platform::remote::{Command, LINK_ENDS, LINK_NOTES, Machine};

use crate::Profile;
use crate::agent::Agent;
use crate::launch::{Launch, ProgramError};

/// Where a chat's agent runs when it runs on another machine.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Remote {
    /// How `ssh` reaches it.
    pub machine: Machine,
    /// Its id in `glint.machines`.
    pub id: String,
    /// The name the chat shows ("Home PC").
    pub name: String,
    /// The folder the agent works in there (the task's worktree), as that machine writes it;
    /// empty: its home folder.
    pub cwd: String,
    /// Where projects live there (`glint.machines`' `folder`); profiles keep their accounts
    /// under it.
    pub folder: String,
    /// Claude Code there (`claudePath`; empty: `claude` on that machine's `PATH`).
    pub claude: String,
    /// Codex there (`codexPath`; empty: `codex`).
    pub codex: String,
    /// The session the agent runs in there, on a machine paired by code: it goes on while this
    /// machine is away, and a later start with the same id takes it up again. `None`: it ends with
    /// the connection, as over SSH.
    pub session: Option<String>,
    /// The most sessions this machine may keep running there (`maxAgents`).
    pub max: u32,
    /// It is an ordinary chat's, not a task's ([`crate::Session::work_there`]): the link's helper
    /// waits for a machine that is away, and says how the session stands
    /// ([`glint_platform::remote::LinkNote`]).
    pub chat: bool,
}

impl Remote {
    /// The program that runs `agent` there.
    pub fn program(&self, agent: Agent) -> String {
        let (configured, name) = match agent {
            Agent::Codex => (&self.codex, "codex"),
            _ => (&self.claude, "claude"),
        };
        if configured.trim().is_empty() {
            name.to_string()
        } else {
            configured.trim().to_string()
        }
    }

    /// The folder `profile` keeps its account in there: `{folder}/.glint-profiles/{id}`.
    pub fn profile_folder(&self, profile: &Profile) -> String {
        self.machine
            .join(&self.folder, &[".glint-profiles", profile.id.as_str()])
    }

    /// The variable and its value a process of `profile` is started with there; none for
    /// the default profile.
    pub fn profile_env(&self, profile: Option<&Profile>) -> Vec<(String, String)> {
        profile
            .and_then(|profile| {
                crate::profile::variable(profile.agent)
                    .map(|name| (name.to_string(), self.profile_folder(profile)))
            })
            .into_iter()
            .collect()
    }

    /// The command that runs `agent` there with `args` and `env`, in the chat's folder.
    pub fn command(&self, agent: Agent, args: &[String], env: &[(String, String)]) -> Command {
        let mut command = Command::new(self.program(agent)).args(args.iter().cloned());
        // No folder (a sign-in, an account's status): the machine's home folder.
        if !self.cwd.is_empty() {
            command = command.current_dir(self.cwd.clone());
        }
        for (name, value) in env {
            command = command.env(name.clone(), value.clone());
        }
        command
    }

    /// What [`crate::process::Process::launch`] starts to run `agent` there: the local
    /// `ssh` with the command, from a folder that is always there. The folder's own
    /// configuration is the other machine's business: nothing of this machine is read for it.
    ///
    /// Claude Code there reads only the person's own settings (`--setting-sources user`) and
    /// starts no MCP server (`--strict-mcp-config`): the worktree there is a clone nobody
    /// trusted on that machine, and its `.claude/settings.json` hooks or `.mcp.json` servers
    /// would run unasked, as they would not in an untrusted folder here.
    pub fn launch(&self, agent: Agent, args: Vec<String>, env: Vec<(String, String)>) -> Launch {
        let mut args = args;
        if agent == Agent::Claude && args.iter().any(|arg| arg == "--input-format") {
            args.extend(
                ["--setting-sources", "user", "--strict-mcp-config"]
                    .into_iter()
                    .map(String::from),
            );
        }
        // `ssh` with the command's line, or Glint's link helper with the command as it is: either
        // way a local program whose streams are the agent's.
        let command = self.command(agent, &args, &env);
        let carried = match &self.session {
            Some(id) => self.machine.carry_session_args(&command, id, self.max),
            None => self.machine.carry_args(&command),
        };
        let ssh = self.machine.ssh.clone();
        let name = self.name.clone();
        Launch {
            program: Box::new(move || {
                if ssh.as_os_str().is_empty() {
                    return Err(ProgramError::NoSsh { name });
                }
                Ok(ssh)
            }),
            args: carried
                .into_iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
            // The helper's own, not the agent's.
            env: match (self.chat, agent) {
                (false, _) => Vec::new(),
                (true, Agent::Claude) => vec![(LINK_NOTES.into(), "1".into())],
                (true, _) => vec![
                    (LINK_NOTES.into(), "1".into()),
                    (LINK_ENDS.into(), "1".into()),
                ],
            },
            cwd: local_folder(),
            without_env: &[],
            untrusted_args: None,
            folder_args: None,
        }
    }
}

/// The local folder `ssh` starts in: the system's temporary folder, which is always there.
fn local_folder() -> PathBuf {
    std::env::temp_dir()
}

/// `path` (a file the chat named) as the other machine writes it, when it is inside the
/// chat's local stand-in folder `local`: the same file under `remote.cwd`. `None` for a
/// path outside it.
pub fn path_there(remote: &Remote, local: &Path, path: &Path) -> Option<String> {
    let inner = path.strip_prefix(local).ok()?;
    let parts: Vec<String> = inner
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    Some(remote.machine.join(&remote.cwd, &parts))
}
