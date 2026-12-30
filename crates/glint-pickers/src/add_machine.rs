//! Add Machine over SSH, apart from what is drawn: the hosts of `~/.ssh/config`, one check of a
//! target in one step, the `glint.machines` entry Glint writes itself, and one line per problem
//! with what to do about it — the way VS Code's Remote-SSH adds a host.
//!
//! Every function here that talks to another machine or the disk is blocking.

use std::path::{Path, PathBuf};

use glint_l10n::{Locale, tr};
use glint_platform::Platform;
use glint_settings::settings::{MachineKind, MachineSettings};

use crate::machines;

/// The hosts `~/.ssh/config` names (its text: `config`), in its order: each name of a
/// `Host` line that is not a pattern (`*`, `?`, `!`), once.
pub fn ssh_config_hosts(config: &str) -> Vec<String> {
    let mut hosts: Vec<String> = Vec::new();
    for line in config.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        // `Host name`, `Host=name` and `host name` are all the same line to ssh.
        let mut parts = line.splitn(2, |c: char| c.is_whitespace() || c == '=');
        let (Some(keyword), Some(rest)) = (parts.next(), parts.next()) else {
            continue;
        };
        if !keyword.eq_ignore_ascii_case("host") {
            continue;
        }
        for name in rest.split_whitespace() {
            let name = name.trim_matches('"');
            if name.is_empty()
                || name.contains(['*', '?', '!'])
                || hosts.iter().any(|known| known == name)
            {
                continue;
            }
            hosts.push(name.to_string());
        }
    }
    hosts
}

/// The `~/.ssh/config` of this account, `None` when there is none.
pub fn ssh_config_file() -> Option<PathBuf> {
    let home = std::env::var_os(
        if glint_platform::Platform::native() == glint_platform::Platform::Windows {
            "USERPROFILE"
        } else {
            "HOME"
        },
    )?;
    let file = PathBuf::from(home).join(".ssh").join("config");
    file.is_file().then_some(file)
}

/// The hosts of this account's `~/.ssh/config`.
pub fn ssh_hosts_here() -> Vec<String> {
    ssh_config_file()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .map(|text| ssh_config_hosts(&text))
        .unwrap_or_default()
}

/// Something that keeps a machine from taking tasks, as Add Machine's check found it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// Nothing answers on SSH's port.
    NoAnswer,
    /// It wants a password: this computer's key is not there.
    Password,
    /// Its host key is not known here yet, or changed.
    HostKey,
    /// A program agents need is not on its `PATH` (git, Claude Code, Codex).
    Missing(&'static str),
}

impl Problem {
    /// The line that says it and what to do, for the machine `name` reached as `target`.
    pub fn line(&self, name: &str, target: &str, locale: Locale) -> String {
        match self {
            Problem::NoAnswer => tr!(
                locale,
                "{name} doesn't answer on SSH. On Windows: Settings → Optional features → OpenSSH Server, then start it.",
                name = name
            ),
            Problem::Password => tr!(
                locale,
                "{name} wants a password. Copy your key: {command} (on Windows, add it to administrators_authorized_keys).",
                name = name,
                command = copy_key_command(target)
            ),
            Problem::HostKey => tr!(
                locale,
                "{name}'s host key is not trusted here yet. Connect once in a terminal and check it: {command}",
                name = name,
                command = format!("ssh {}", target.trim())
            ),
            Problem::Missing(program) => tr!(
                locale,
                "{program} isn't on {name}'s PATH. Install it there, or set its path.",
                program = *program,
                name = name
            ),
        }
    }

    /// What **Copy** puts on the clipboard for this problem, if anything.
    pub fn copy_text(&self, target: &str) -> Option<String> {
        match self {
            Problem::Password => Some(copy_key_command(target)),
            Problem::HostKey => Some(format!("ssh {}", target.trim())),
            _ => None,
        }
    }
}

/// The command that puts this computer's public key on `target`.
pub fn copy_key_command(target: &str) -> String {
    format!("ssh-copy-id {}", target.trim())
}

/// What Add Machine found for one target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tried {
    /// The entry Glint writes for it (with a fresh id).
    pub settings: MachineSettings,
    /// Its system, when it answered.
    pub platform: Option<Platform>,
    /// What keeps it from taking tasks; empty when nothing does.
    pub problems: Vec<Problem>,
}

/// The name a target is shown by: its host, without the user (`anna@home-pc` → `home-pc`).
pub fn name_of(target: &str) -> String {
    let host = target.rsplit('@').next().unwrap_or(target).trim();
    if host.is_empty() {
        "PC".to_string()
    } else {
        host.to_string()
    }
}

/// Checks `target` (a `~/.ssh/config` host or `user@host`) in one step through `ssh`: it
/// answers without a password, its system and shell, git, Claude Code and Codex there. The
/// entry to write gets an id `taken` does not have.
pub fn try_target(target: &str, ssh: &Path, data: &Path, taken: &[String]) -> Tried {
    let name = name_of(target);
    let settings = MachineSettings {
        id: glint_base::link::id_for(&name, taken),
        name,
        kind: MachineKind::Ssh,
        ssh: target.trim().to_string(),
        folder: glint_settings::settings::HOST_FOLDER.to_string(),
        max_agents: 2,
        ..MachineSettings::default()
    };
    let checked = machines::check(&settings, ssh, data);
    let problems = match &checked.reached {
        Err(why) => vec![reached_problem(&why.to_string())],
        Ok(()) => {
            let mut problems = Vec::new();
            if checked.git.is_none() {
                problems.push(Problem::Missing("git"));
            }
            // Either agent is enough to run tasks; with neither, both are named.
            if checked.claude.is_none() && checked.codex.is_none() {
                problems.push(Problem::Missing("Claude Code"));
                problems.push(Problem::Missing("Codex"));
            }
            problems
        }
    };
    Tried {
        settings,
        platform: checked.platform,
        problems,
    }
}

/// The problem `ssh`'s reason (`why`) names: a refused key or a password asked, else no
/// answer at all.
fn reached_problem(why: &str) -> Problem {
    let why = why.to_ascii_lowercase();
    if why.contains("host key") {
        Problem::HostKey
    } else if why.contains("permission denied") || why.contains("password") {
        Problem::Password
    } else {
        Problem::NoAnswer
    }
}

/// `tried` as an entry of `glint.machines`.
pub fn entry(tried: &Tried) -> serde_json::Value {
    let settings = &tried.settings;
    serde_json::json!({
        "id": settings.id,
        "name": settings.name,
        "kind": "ssh",
        "ssh": settings.ssh,
        "folder": settings.folder,
        "maxAgents": settings.max_agents,
    })
}
