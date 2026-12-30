//! Which coding agent a chat talks to.

use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, PoisonError};

use glint_platform::Platform;

/// A coding agent Glint can drive: one of the three it has built in, each a
/// command line tool installed on the machine and driven over its own
/// protocol, or an agent the person added (`glint.agent.servers`), which
/// speaks the Agent Client Protocol.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Agent {
    /// Claude Code (`claude`), over its stream-json protocol.
    #[default]
    Claude,
    /// OpenAI Codex (`codex app-server`), over JSON-RPC.
    Codex,
    /// Cursor's agent (`cursor-agent acp`), over the Agent Client Protocol
    /// (see [`crate::acp`]).
    Cursor,
    /// An agent the person added, over the Agent Client Protocol.
    Added(Added),
}

/// An agent the person added: its id, the key of `glint.agent.servers`, and
/// the name it is shown by. Two are the same agent when their ids are, so a
/// chat saved under an id finds the agent again after its name changed.
///
/// Both are kept once for the run of the app ([`intern`]), so an agent is as
/// cheap to pass around as a built-in one: a person adds a handful of agents,
/// and an id or a name stays the same while the app runs.
#[derive(Clone, Copy, Debug)]
pub struct Added {
    id: &'static str,
    name: &'static str,
}

impl Added {
    pub fn new(id: &str, name: &str) -> Self {
        Self {
            id: intern(id),
            name: intern(name),
        }
    }

    pub fn id(&self) -> &'static str {
        self.id
    }

    pub fn name(&self) -> &'static str {
        self.name
    }
}

/// `text` kept for the run of the app: the same text is the same string, so
/// the agents' ids and names are kept once each.
fn intern(text: &str) -> &'static str {
    static KEPT: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(found) = kept.get(text) {
        return found;
    }
    let text: &'static str = Box::leak(text.into());
    kept.insert(text);
    text
}

impl PartialEq for Added {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Added {}

impl Hash for Added {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl Agent {
    /// The agents Glint has built in, in the list's order. The agents the
    /// person added come after them (the list is the app's: settings and the
    /// registry name them).
    pub const ALL: [Agent; 3] = [Agent::Claude, Agent::Codex, Agent::Cursor];

    /// The added agent `id`, shown as `name`.
    pub fn added(id: &str, name: &str) -> Self {
        Agent::Added(Added::new(id, name))
    }

    pub fn is_built_in(self) -> bool {
        !matches!(self, Agent::Added(_))
    }

    /// Whether it speaks the Agent Client Protocol ([`crate::acp`]).
    pub fn speaks_acp(self) -> bool {
        matches!(self, Agent::Cursor | Agent::Added(_))
    }

    /// The name settings and saved state use: a built-in agent's, or the
    /// added agent's id.
    pub fn as_str(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::Cursor => "cursor",
            Agent::Added(added) => added.id(),
        }
    }

    /// The built-in agent named `name` (an added agent is found in the list,
    /// which knows its name).
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|agent| agent.as_str().eq_ignore_ascii_case(name.trim()))
    }

    /// The short name: a button, a tag.
    pub fn label(self) -> &'static str {
        match self {
            Agent::Claude => "Claude",
            Agent::Codex => "Codex",
            Agent::Cursor => "Cursor",
            Agent::Added(added) => added.name(),
        }
    }

    /// The product's name, as its maker writes it.
    pub fn product(self) -> &'static str {
        match self {
            Agent::Claude => "Claude Code",
            Agent::Codex => "Codex",
            Agent::Cursor => "Cursor",
            Agent::Added(added) => added.name(),
        }
    }

    /// Whose account signs in: the maker's for a built-in agent; an added
    /// agent keeps its own sign-in, under its own name.
    pub fn account(self) -> &'static str {
        match self {
            Agent::Claude => "Anthropic",
            Agent::Codex => "ChatGPT",
            Agent::Cursor => "Cursor",
            Agent::Added(added) => added.name(),
        }
    }

    /// Where its makers say how to install it. An added agent has no CLI of
    /// Glint's to install (empty): what it lacks is told by
    /// [`crate::acp::launch`].
    pub fn install_url(self) -> &'static str {
        match self {
            Agent::Claude => "https://code.claude.com/docs/en/setup",
            Agent::Codex => "https://developers.openai.com/codex/cli",
            Agent::Cursor => "https://cursor.com/docs/cli/installation",
            Agent::Added(_) => "",
        }
    }

    /// The name its command line tool is installed under (`cursor-agent` is
    /// the one of Cursor's two names no other tool takes).
    pub fn cli_name(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::Cursor => "cursor-agent",
            Agent::Added(_) => "",
        }
    }

    /// The command that installs it on this system:
    /// [`Agent::install_command_on`] for [`Platform::native`].
    pub fn install_command(self) -> &'static str {
        self.install_command_on(Platform::native())
    }

    /// The command that installs it on `platform`, as its makers give it for
    /// the shell a terminal opens there: a POSIX shell on macOS and Linux,
    /// PowerShell on Windows (where `curl … | bash` is nothing the shell
    /// can run).
    pub fn install_command_on(self, platform: Platform) -> &'static str {
        match (self, platform) {
            (Agent::Claude, Platform::Mac | Platform::Linux) => {
                "curl -fsSL https://claude.ai/install.sh | bash"
            }
            (Agent::Claude, Platform::Windows) => "irm https://claude.ai/install.ps1 | iex",
            // npm takes the same command in every shell.
            (Agent::Codex, _) => "npm install -g @openai/codex",
            (Agent::Cursor, Platform::Mac | Platform::Linux) => {
                "curl https://cursor.com/install -fsS | bash"
            }
            (Agent::Cursor, Platform::Windows) => {
                "irm 'https://cursor.com/install?win32=true' | iex"
            }
            (Agent::Added(_), _) => "",
        }
    }

    /// The command that updates it to its newest version on this system:
    /// [`Agent::update_command_on`] for [`Platform::native`].
    pub fn update_command(self) -> &'static str {
        self.update_command_on(Platform::native())
    }

    /// The command that updates it to its newest version on `platform`. It is
    /// the same everywhere today: Claude Code and Cursor's agent update
    /// themselves, and npm takes the same command in every shell. An added
    /// agent is updated by the registry's newer version, or by its own
    /// install.
    pub fn update_command_on(self, _platform: Platform) -> &'static str {
        match self {
            Agent::Claude => "claude update",
            Agent::Codex => "npm install -g @openai/codex@latest",
            Agent::Cursor => "cursor-agent update",
            Agent::Added(_) => "",
        }
    }

    /// The setting that names its program. An added agent's is the object
    /// key whose entry is its id ([`Agent::as_str`]): its `command` there.
    pub fn path_setting(self) -> &'static str {
        match self {
            Agent::Claude => "glint.agent.claudePath",
            Agent::Codex => "glint.agent.codexPath",
            Agent::Cursor => "glint.agent.cursorPath",
            Agent::Added(_) => "glint.agent.servers",
        }
    }

    /// The setting that keeps the model picked last for it. An added agent's
    /// is the object key whose entry is its id.
    pub fn model_setting(self) -> &'static str {
        match self {
            Agent::Claude => "glint.agent.claudeModel",
            Agent::Codex => "glint.agent.codexModel",
            Agent::Cursor => "glint.agent.cursorModel",
            Agent::Added(_) => "glint.agent.models",
        }
    }

    /// The setting that keeps the effort picked last for it. An added agent's
    /// is the object key whose entry is its id.
    pub fn effort_setting(self) -> &'static str {
        match self {
            Agent::Claude => "glint.agent.claudeEffort",
            Agent::Codex => "glint.agent.codexEffort",
            Agent::Cursor => "glint.agent.cursorEffort",
            Agent::Added(_) => "glint.agent.efforts",
        }
    }

    /// The setting that keeps the mode picked last for it; `None` for an added agent,
    /// whose modes are its own.
    pub fn mode_setting(self) -> Option<&'static str> {
        match self {
            Agent::Claude => Some("glint.agent.claudeMode"),
            Agent::Codex => Some("glint.agent.codexMode"),
            Agent::Cursor => Some("glint.agent.cursorMode"),
            Agent::Added(_) => None,
        }
    }

    /// Where its program is set, as a person finds it in the settings file:
    /// `glint.agent.cursorPath`, `glint.agent.servers.gemini.command`.
    pub fn path_setting_name(self) -> String {
        match self {
            Agent::Added(added) => format!("{}.{}.command", self.path_setting(), added.id()),
            _ => self.path_setting().to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An agent is its id, whatever name it is shown by: a saved id is read back only for a
    /// built-in one. A built-in agent keeps its settings in keys of its own, an added one in
    /// the entries of the shared ones, and Glint knows no way to install it.
    #[test]
    #[rustfmt::skip]
    fn an_agent_is_its_id_and_keeps_its_own_settings() {
        let gemini = Agent::added("gemini", "Gemini CLI");
        assert_eq!(gemini, Agent::added("gemini", "Gemini"));
        assert_ne!(gemini, Agent::added("opencode", "Gemini CLI"));
        assert_eq!(gemini.label(), "Gemini CLI");
        for (agent, id, acp, path, model, effort) in [
            (Agent::Claude, "claude", false, "glint.agent.claudePath", "glint.agent.claudeModel", "glint.agent.claudeEffort"),
            (Agent::Codex, "codex", false, "glint.agent.codexPath", "glint.agent.codexModel", "glint.agent.codexEffort"),
            (Agent::Cursor, "cursor", true, "glint.agent.cursorPath", "glint.agent.cursorModel", "glint.agent.cursorEffort"),
            (gemini, "gemini", true, "glint.agent.servers.gemini.command", "glint.agent.models", "glint.agent.efforts"),
        ] {
            assert_eq!(agent.as_str(), id);
            let built_in = agent != gemini;
            assert_eq!(agent.is_built_in(), built_in, "{id}");
            assert_eq!(Agent::from_name(id), built_in.then_some(agent), "{id}");
            assert_eq!(agent.speaks_acp(), acp, "{id}");
            let settings = [&agent.path_setting_name(), agent.model_setting(), agent.effort_setting()];
            assert_eq!(settings, [path, model, effort]);
            assert_eq!(agent.install_url().starts_with("https://"), built_in, "{id}");
            assert_eq!(agent.install_url().is_empty(), !built_in, "{id}");
            assert_eq!(agent.install_command().is_empty(), !built_in, "{id}");
            assert_eq!(agent.update_command().is_empty(), !built_in, "{id}");
        }
        assert_eq!(Agent::from_name(" Codex "), Some(Agent::Codex));
        assert_eq!(Agent::default(), Agent::Claude);
    }

    /// An install command is one the system's own shell runs: PowerShell has no `bash` to
    /// pipe into, and a POSIX shell no `iex`. Codex's is npm's, the same on each.
    #[test]
    fn the_install_command_is_one_the_systems_shell_runs() {
        for agent in Agent::ALL {
            // What a terminal on this machine is given.
            let native = Platform::native();
            assert_eq!(agent.install_command(), agent.install_command_on(native));
            assert_eq!(agent.update_command(), agent.update_command_on(native));
            for platform in Platform::ALL {
                let install = agent.install_command_on(platform);
                assert!(!install.is_empty(), "{agent:?} on {platform}");
                assert!(!agent.update_command_on(platform).is_empty());
                let shells = agent != Agent::Codex;
                let (bash, iex) = (install.contains("| bash"), install.contains("| iex"));
                assert_eq!(bash, shells && !platform.is_windows(), "{install}");
                assert_eq!(iex, shells && platform.is_windows(), "{install}");
            }
        }
    }
}
