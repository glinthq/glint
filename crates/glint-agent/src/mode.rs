//! How much a chat's agent may do without asking, and what each agent calls it.

use serde::{Deserialize, Serialize};

use crate::agent::Agent;

/// How much the agent may do without asking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PermissionMode {
    /// Asks before edits and commands.
    #[default]
    Ask,
    /// Edits files freely, asks before commands.
    AcceptEdits,
    /// Reads and plans; changes nothing until the plan is approved.
    Plan,
    /// Claude decides each permission request itself, with a safety check
    /// before anything risky (Claude Code's auto mode; Claude only).
    Auto,
    /// Never asks.
    Bypass,
}

impl PermissionMode {
    pub const ALL: [PermissionMode; 5] = [
        PermissionMode::Ask,
        PermissionMode::AcceptEdits,
        PermissionMode::Plan,
        PermissionMode::Auto,
        PermissionMode::Bypass,
    ];

    /// The modes `agent`'s menu offers: Codex and Cursor have no auto mode.
    /// An added agent's own modes are its own (see [`crate::session::Session::agent_modes`]);
    /// Glint's are Default (it asks whenever the agent asks) and Run
    /// everything.
    pub fn offered(agent: Agent) -> &'static [PermissionMode] {
        match agent {
            Agent::Claude => &Self::ALL,
            Agent::Codex | Agent::Cursor => &[
                PermissionMode::Ask,
                PermissionMode::AcceptEdits,
                PermissionMode::Plan,
                PermissionMode::Bypass,
            ],
            Agent::Added(_) => &[PermissionMode::Ask, PermissionMode::Bypass],
        }
    }

    /// The mode `agent` runs for this one: itself where the agent has it.
    /// Auto, Claude's alone, is the nearest an agent without it has: Codex's
    /// own "Auto" (works inside the project, asks outside it), Cursor's Agent.
    /// An added agent asks as it does, unless everything runs.
    pub fn for_agent(self, agent: Agent) -> Self {
        match (agent, self) {
            (Agent::Codex, PermissionMode::Auto) => PermissionMode::AcceptEdits,
            (Agent::Cursor, PermissionMode::Auto) => PermissionMode::Ask,
            (Agent::Added(_), PermissionMode::Bypass) => PermissionMode::Bypass,
            (Agent::Added(_), _) => PermissionMode::Ask,
            (_, mode) => mode,
        }
    }

    /// The CLI's name for the mode. Asking stays `default`, the name every
    /// version of Claude Code takes (newer ones also call it `manual`).
    pub fn as_str(self) -> &'static str {
        match self {
            PermissionMode::Ask => "default",
            PermissionMode::AcceptEdits => "acceptEdits",
            PermissionMode::Plan => "plan",
            PermissionMode::Auto => "auto",
            PermissionMode::Bypass => "bypassPermissions",
        }
    }

    pub fn from_cli(name: &str) -> Option<Self> {
        if name == "manual" {
            return Some(PermissionMode::Ask);
        }
        Self::ALL.into_iter().find(|mode| mode.as_str() == name)
    }

    /// The name in the mode menu (the Claude Code app's names).
    pub fn label(self) -> &'static str {
        match self {
            PermissionMode::Ask => "Ask permissions",
            PermissionMode::AcceptEdits => "Auto accept edits",
            PermissionMode::Plan => "Plan mode",
            PermissionMode::Auto => "Auto",
            PermissionMode::Bypass => "Bypass permissions",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            PermissionMode::Ask => "Always ask before making changes",
            PermissionMode::AcceptEdits => "Automatically accept all file edits",
            PermissionMode::Plan => "Create a plan before making changes",
            PermissionMode::Auto => "Claude handles permission decisions",
            PermissionMode::Bypass => "Accepts all permissions",
        }
    }

    /// The name in `agent`'s mode menu. Codex has the same four steps under
    /// its own names: what it may do is its sandbox, and when it asks its
    /// approval policy (see [`crate::codex`]). Cursor's are its own modes —
    /// Agent, Ask, Plan — and "run everything" (see [`crate::acp`]). An added
    /// agent's menu has its own modes over Glint's Default and Run
    /// everything.
    pub fn label_for(self, agent: Agent) -> &'static str {
        match (agent, self) {
            (Agent::Claude, mode) => mode.label(),
            (Agent::Added(_), PermissionMode::Bypass) => "Run everything",
            (Agent::Added(_), _) => "Default",
            // Not in their menus; runs as what it stands for there.
            (agent, PermissionMode::Auto) => PermissionMode::Auto.for_agent(agent).label_for(agent),
            // Cursor's own modes, and its "Run Everything" (see `crate::acp`).
            (Agent::Cursor, PermissionMode::Ask) => "Agent",
            (Agent::Cursor, PermissionMode::AcceptEdits) => "Ask",
            (Agent::Cursor, PermissionMode::Plan) => "Plan",
            (Agent::Cursor, PermissionMode::Bypass) => "Run everything",
            (Agent::Codex, PermissionMode::Ask) => "Ask permissions",
            (Agent::Codex, PermissionMode::AcceptEdits) => "Auto",
            (Agent::Codex, PermissionMode::Plan) => "Read only",
            (Agent::Codex, PermissionMode::Bypass) => "Full access",
        }
    }

    pub fn description_for(self, agent: Agent) -> String {
        match (agent, self) {
            (Agent::Added(added), PermissionMode::Bypass) => {
                format!(
                    "Allows everything {} asks, without showing it",
                    added.name()
                )
            }
            (Agent::Added(added), _) => format!("Asks you whenever {} asks", added.name()),
            (Agent::Codex | Agent::Cursor, PermissionMode::Auto) => {
                PermissionMode::Auto.for_agent(agent).description_for(agent)
            }
            _ => self.built_in_description(agent).into(),
        }
    }

    fn built_in_description(self, agent: Agent) -> &'static str {
        match (agent, self) {
            (Agent::Claude, mode) => mode.description(),
            // Handled by `description_for`.
            (Agent::Added(_), _) | (_, PermissionMode::Auto) => "",
            (Agent::Cursor, PermissionMode::Ask) => {
                "Edits files, asks before commands it does not allow"
            }
            (Agent::Cursor, PermissionMode::AcceptEdits) => "Answers questions, changes nothing",
            (Agent::Cursor, PermissionMode::Plan) => "Plans first, builds once you approve",
            (Agent::Cursor, PermissionMode::Bypass) => "Never asks",
            (Agent::Codex, PermissionMode::Ask) => "Reads freely, asks before changes",
            (Agent::Codex, PermissionMode::AcceptEdits) => {
                "Edits and runs commands inside the project"
            }
            (Agent::Codex, PermissionMode::Plan) => "Reads and answers, changes nothing",
            (Agent::Codex, PermissionMode::Bypass) => "No sandbox, never asks",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PermissionMode::{self, AcceptEdits, Ask, Auto, Bypass, Plan};
    use crate::agent::Agent;

    /// What Claude Code calls each mode, and what each agent's menu calls it. A mode carried
    /// over from another agent runs there as one the agent has, never as a freer one.
    #[test]
    fn modes_of_every_agent() {
        let names = [
            "default",
            "acceptEdits",
            "plan",
            "auto",
            "bypassPermissions",
        ];
        assert_eq!(PermissionMode::ALL.map(PermissionMode::as_str), names);
        assert_eq!(
            names.map(PermissionMode::from_cli),
            PermissionMode::ALL.map(Some)
        );
        // Newer Claude Code calls asking `manual`; every version takes `default`.
        assert_eq!(PermissionMode::from_cli("manual"), Some(Ask));
        assert_eq!(PermissionMode::from_cli("dontAsk"), None);

        // The mode each one runs as there, its name, what the menu offers, and Auto's words.
        #[rustfmt::skip]
        let menus = [
            (Agent::Claude, PermissionMode::ALL,
                ["Ask permissions", "Auto accept edits", "Plan mode", "Auto", "Bypass permissions"],
                &PermissionMode::ALL[..], "Claude handles permission decisions"),
            // Codex's own "Auto" is its project sandbox.
            (Agent::Codex, [Ask, AcceptEdits, Plan, AcceptEdits, Bypass],
                ["Ask permissions", "Auto", "Read only", "Auto", "Full access"],
                &[Ask, AcceptEdits, Plan, Bypass], "Edits and runs commands inside the project"),
            (Agent::Cursor, [Ask, AcceptEdits, Plan, Ask, Bypass],
                ["Agent", "Ask", "Plan", "Agent", "Run everything"],
                &[Ask, AcceptEdits, Plan, Bypass], "Edits files, asks before commands it does not allow"),
            (Agent::added("gemini", "Gemini CLI"), [Ask, Ask, Ask, Ask, Bypass],
                ["Default", "Default", "Default", "Default", "Run everything"],
                &[Ask, Bypass], "Asks you whenever Gemini CLI asks"),
        ];
        for (agent, runs, called, offered, auto) in menus {
            let all = PermissionMode::ALL;
            assert_eq!(all.map(|mode| mode.for_agent(agent)), runs, "{agent:?}");
            assert_eq!(all.map(|mode| mode.label_for(agent)), called, "{agent:?}");
            assert_eq!(PermissionMode::offered(agent), offered, "{agent:?}");
            assert_eq!(Auto.description_for(agent), auto, "{agent:?}");
        }
    }
}
