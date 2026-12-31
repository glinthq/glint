//! Which machines can take a task, and which of them Auto takes: the runner, the Where choices and
//! a page about machines all ask here.

use glint_l10n::{Locale, tr};
use glint_platform::Platform;

use glint_tasks::Stage;
use glint_tasks::roles::Role;

use super::{RolesConfig, TaskEntry};

/// Why a machine cannot take a task, whatever its state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CannotTake {
    /// It is reached over SSH, so there is no Glint for the agent's `Glint task`.
    NoGlint,
    /// The task works in rounds until its check passes, which this machine runs.
    Loop,
    /// The agent of one of its roles, by name, is one that Glint starts only on this machine.
    Agent(String),
}

impl CannotTake {
    /// The reason as the choice says it, in `locale`.
    pub fn text(&self, locale: Locale) -> String {
        match (self, Platform::native()) {
            (CannotTake::Agent(agent), Platform::Mac) => {
                return tr!(locale, "{agent} runs only on this Mac", agent = agent);
            }
            (CannotTake::Agent(agent), Platform::Windows) => {
                return tr!(locale, "{agent} runs only on this PC", agent = agent);
            }
            (CannotTake::Agent(agent), Platform::Linux) => {
                return tr!(locale, "{agent} runs only on this computer", agent = agent);
            }
            (CannotTake::NoGlint, _) => tr!(locale, "no Glint there: connect it by code"),
            (CannotTake::Loop, Platform::Mac) => tr!(locale, "a loop runs only on this Mac"),
            (CannotTake::Loop, Platform::Windows) => tr!(locale, "a loop runs only on this PC"),
            (CannotTake::Loop, Platform::Linux) => {
                tr!(locale, "a loop runs only on this computer")
            }
        }
        .to_string()
    }

    /// The reason in a few words, as a list of machines shows it beside the name. [`Self::text`]
    /// is its tooltip.
    pub fn short(&self, locale: Locale) -> String {
        match self {
            CannotTake::NoGlint => tr!(locale, "no Glint there").to_string(),
            CannotTake::Loop => tr!(locale, "loop: only here").to_string(),
            CannotTake::Agent(agent) => tr!(locale, "{agent}: only here", agent = agent),
        }
    }
}

/// Why another machine cannot take `entry`; `None` when it can. `has_glint`: it is paired by code.
/// A `task.md` task needs no Glint there. `config`: the project's agents for the roles.
pub fn cannot_take(entry: &TaskEntry, has_glint: bool, config: &RolesConfig) -> Option<CannotTake> {
    if let Some(agent) = agent_of_here(entry, config) {
        return Some(CannotTake::Agent(agent));
    }
    if !entry.is_json() {
        return None;
    }
    // A loop that cannot be read may be on.
    if super::rounds::loop_of(entry).is_some_and(|l| l.map_or(true, |l| l.is_on())) {
        return Some(CannotTake::Loop);
    }
    (!has_glint).then_some(CannotTake::NoGlint)
}

/// The name of the first agent of a role the task still needs that Glint starts only on this machine.
pub fn agent_of_here(entry: &TaskEntry, config: &RolesConfig) -> Option<String> {
    let fields = &entry.task.file.fields;
    needed_of_here(fields.stage, config, |role| {
        glint_tasks::roles::agent_for(fields, role, &config.defaults)
    })
}

/// [`agent_of_here`] for a task in `stage` whose role has the agent `agent` says.
pub fn needed_of_here(
    stage: Stage,
    config: &RolesConfig,
    agent: impl Fn(Role) -> String,
) -> Option<String> {
    Role::ALL
        .into_iter()
        .filter(|role| match role {
            Role::Plan => matches!(stage, Stage::Inbox | Stage::Plan),
            Role::Build => true,
            Role::Review => config.reviewer,
        })
        .find_map(|role| {
            let id = agent(role);
            let id = if config.knows(&id) {
                id.as_str()
            } else {
                config.fallback()
            };
            config
                .only_here
                .iter()
                .any(|here| here == id)
                .then(|| config.name(id))
        })
}

/// How many of the agents a machine may run it runs now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Load {
    /// The tasks' agents there.
    pub busy: usize,
    /// How many may work there at once.
    pub limit: usize,
}

impl Load {
    /// Whether a smaller share of this machine's agents is busy than of the `other`'s. The shares
    /// are compared as fractions, so 1 of 3 is less than 2 of 5 with no rounding.
    fn is_freer_than(self, other: Load) -> bool {
        self.busy * other.limit.max(1) < other.busy * self.limit.max(1)
    }
}

/// What is known of a machine when Auto looks for one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Says {
    /// It answers and has a free slot.
    Room(Load),
    /// It has all the agents it may.
    Full,
    /// It is busy, or someone uses it.
    Busy,
    /// It does not answer.
    Lost,
    /// It has a free slot, but nothing is known of it yet: it is asked, and waited for when it
    /// would be the one.
    Unknown(Load),
    /// The project has no `origin`, so nothing can go there.
    NoOrigin,
    /// It can never take this task.
    Cannot(CannotTake),
}

/// Where Auto sends a task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Auto {
    /// To this machine.
    Takes(String),
    /// Nowhere yet: this machine is asked first, before a later one is used.
    Asks(String),
    /// Nowhere now, and why.
    Waits(AutoWaits),
}

/// Why Auto found no machine: the first one of each kind.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutoWaits {
    /// A machine that could take the task has all the agents it may.
    pub full: bool,
    /// Busy or in use.
    pub busy: Option<String>,
    /// Does not answer.
    pub lost: Option<String>,
    /// The project has no `origin`, so another machine was passed over.
    pub no_origin: bool,
    /// Can never take the task, and why.
    pub cannot: Option<(String, CannotTake)>,
}

/// The rule of Auto: of the machines of `order` (`glint.work.runOn`) with room, the one with the
/// smallest share of its agents busy; of equal ones, the first. One that is busy, does not answer
/// or cannot take the task is passed over.
pub fn auto(order: &[String], mut says: impl FnMut(&str) -> Says) -> Auto {
    let mut waits = AutoWaits::default();
    let mut freest: Option<(Load, Auto)> = None;
    for id in order {
        let (load, found) = match says(id) {
            Says::Room(load) => (load, Auto::Takes(id.clone())),
            Says::Unknown(load) => (load, Auto::Asks(id.clone())),
            Says::Full => {
                waits.full = true;
                continue;
            }
            Says::Busy => {
                waits.busy.get_or_insert_with(|| id.clone());
                continue;
            }
            Says::Lost => {
                waits.lost.get_or_insert_with(|| id.clone());
                continue;
            }
            Says::NoOrigin => {
                waits.no_origin = true;
                continue;
            }
            Says::Cannot(why) => {
                waits.cannot.get_or_insert_with(|| (id.clone(), why));
                continue;
            }
        };
        if freest
            .as_ref()
            .is_none_or(|(best, _)| load.is_freer_than(*best))
        {
            freest = Some((load, found));
        }
    }
    freest.map_or(Auto::Waits(waits), |(_, found)| found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_passes_over_who_cannot() {
        let order: Vec<String> = ["ssh", "pc", "local"].map(String::from).to_vec();
        let auto = |ssh, pc, local| {
            auto(&order, |id: &str| match id {
                "ssh" => Says::clone(&ssh),
                "pc" => Says::clone(&pc),
                _ => Says::clone(&local),
            })
        };
        let load = |busy, limit| Load { busy, limit };
        let no_glint = || Says::Cannot(CannotTake::NoGlint);
        assert_eq!(
            auto(no_glint(), Says::Room(load(0, 4)), Says::Room(load(0, 3))),
            Auto::Takes("pc".into()),
            "equal shares go by the order"
        );
        assert_eq!(
            auto(no_glint(), Says::Room(load(1, 3)), Says::Room(load(0, 4))),
            Auto::Takes("local".into())
        );
        assert_eq!(
            auto(no_glint(), Says::Busy, Says::Room(load(1, 2))),
            Auto::Takes("local".into())
        );
        assert_eq!(
            auto(
                no_glint(),
                Says::Unknown(load(0, 2)),
                Says::Room(load(0, 2))
            ),
            Auto::Asks("pc".into())
        );
        assert_eq!(
            auto(
                no_glint(),
                Says::Unknown(load(1, 2)),
                Says::Room(load(0, 2))
            ),
            Auto::Takes("local".into()),
            "a machine that would not be the one is not waited for"
        );
        assert_eq!(
            auto(no_glint(), Says::Lost, Says::Full),
            Auto::Waits(AutoWaits {
                full: true,
                lost: Some("pc".into()),
                cannot: Some(("ssh".into(), CannotTake::NoGlint)),
                ..AutoWaits::default()
            })
        );
    }
}
