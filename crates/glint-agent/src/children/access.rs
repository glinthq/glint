//! How much a chat may do without asking the person, on one scale for every agent, so
//! that a chat never starts another that may do more than itself.

use crate::agent::Agent;
use crate::mode::PermissionMode;

/// What a chat's agent does without asking, from nothing to everything.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Step {
    /// Reads and answers, changes nothing.
    Read,
    /// Asks before it changes a file or runs a command.
    Ask,
    /// Edits files, asks before commands.
    Edit,
    /// Edits files and runs commands inside its sandbox.
    Sandbox,
    /// Decides itself what needs asking.
    Auto,
    /// Never asks.
    All,
}

/// The step `mode` is for `agent`.
pub fn step(agent: Agent, mode: PermissionMode) -> Step {
    match (agent, mode.for_agent(agent)) {
        (_, PermissionMode::Bypass) => Step::All,
        (_, PermissionMode::Plan) => Step::Read,
        // Cursor's Agent edits without asking; its Ask changes nothing (see
        // [`PermissionMode::label_for`]).
        (Agent::Cursor, PermissionMode::Ask) => Step::Edit,
        (Agent::Cursor, PermissionMode::AcceptEdits) => Step::Read,
        // Codex's Auto runs commands too, in its sandbox.
        (Agent::Codex, PermissionMode::AcceptEdits) => Step::Sandbox,
        (_, PermissionMode::Ask) => Step::Ask,
        (_, PermissionMode::AcceptEdits) => Step::Edit,
        (_, PermissionMode::Auto) => Step::Auto,
    }
}

/// The mode of a child of `agent` whose parent stands at `parent` now: the widest that is
/// neither above the parent's step nor above `at_most`, the one the parent asked for.
/// `None`: `agent` has no such mode, and must not be started.
pub fn child_mode(agent: Agent, parent: Step, at_most: Option<Step>) -> Option<PermissionMode> {
    let limit = at_most.map_or(parent, |step| step.min(parent));
    PermissionMode::offered(agent)
        .iter()
        .copied()
        .filter(|mode| step(agent, *mode) <= limit)
        // Of two modes on one step, one that answers comes before one that plans and
        // waits for the plan's approval: Cursor's Ask before its Plan.
        .max_by_key(|mode| (step(agent, *mode), *mode != PermissionMode::Plan))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEPS: [Step; 6] = [
        Step::Read,
        Step::Ask,
        Step::Edit,
        Step::Sandbox,
        Step::Auto,
        Step::All,
    ];

    fn agents() -> [Agent; 4] {
        [
            Agent::Claude,
            Agent::Codex,
            Agent::Cursor,
            Agent::added("goose", "Goose"),
        ]
    }

    /// Every parent in every mode, every child's agent, every `access`.
    #[test]
    fn a_child_never_does_more() {
        for parent in agents() {
            for mode in PermissionMode::ALL {
                let parents = step(parent, mode);
                for child in agents() {
                    for at_most in std::iter::once(None).chain(STEPS.map(Some)) {
                        let said = format!("{parent:?} in {mode:?}, {child:?}, {at_most:?}");
                        let limit = at_most.map_or(parents, |at_most| at_most.min(parents));
                        let fits: Vec<Step> = PermissionMode::offered(child)
                            .iter()
                            .map(|mode| step(child, *mode))
                            .filter(|step| *step <= limit)
                            .collect();
                        match child_mode(child, parents, at_most) {
                            Some(mode) => {
                                let got = step(child, mode);
                                assert!(got <= parents, "{said}: more than the parent, {got:?}");
                                assert!(
                                    at_most.is_none_or(|at_most| got <= at_most),
                                    "{said}: more than asked, {got:?}"
                                );
                                assert_eq!(Some(&got), fits.iter().max(), "{said}: not the widest");
                            }
                            None => assert_eq!(fits, [], "{said}: refused a mode that fits"),
                        }
                    }
                }
            }
        }
    }

    /// The pairs the spec names.
    #[test]
    fn agents_with_other_names_for_their_modes() {
        // Claude in Ask starts Cursor in its Ask, which changes nothing.
        let ask = step(Agent::Claude, PermissionMode::Ask);
        assert_eq!(
            child_mode(Agent::Cursor, ask, None),
            Some(PermissionMode::AcceptEdits)
        );
        // Codex in Auto is no wider than Claude in Accept Edits.
        let sandbox = step(Agent::Codex, PermissionMode::AcceptEdits);
        assert_eq!(
            child_mode(Agent::Claude, sandbox, None),
            Some(PermissionMode::AcceptEdits)
        );
        // Claude's Auto stays Claude's; Codex's Auto is the nearest under it.
        let auto = step(Agent::Claude, PermissionMode::Auto);
        assert_eq!(
            child_mode(Agent::Codex, auto, None),
            Some(PermissionMode::AcceptEdits)
        );
        // An added agent asks when it wants to: nothing for a parent that only reads.
        let goose = Agent::added("goose", "Goose");
        assert_eq!(child_mode(goose, Step::Read, None), None);
        assert_eq!(
            child_mode(goose, Step::Ask, None),
            Some(PermissionMode::Ask)
        );
        assert_eq!(child_mode(goose, Step::All, Some(Step::Read)), None);
    }
}
