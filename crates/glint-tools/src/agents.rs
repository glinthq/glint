//! The list of agents a chat can talk to: Glint's own three, then the agents
//! the person added (`glint.agent.servers`), the same in every place that
//! lists them — a blank chat's cards, ⇧⌘P, the Agents picker, Past Chats.
//! The app builds it from the settings and the ACP registry's copy and keeps
//! it here ([`set_agents`]); a chat reads it.

use std::time::SystemTime;

use glint_agent::acp::launch::{Launch, Missing, ServerEntry};
use glint_agent::acp::prepare::{self, Folders, Prepared};
use glint_agent::acp::{AcpAgent, Start};
use glint_agent::{Agent, Profile};
use gpui_kit::{
    AnyElement, App, Global, Hsla, IntoElement as _, ParentElement as _, Pixels, SharedString,
    Styled as _, div,
};

pub mod brand;

/// How an agent is drawn: its maker's mark (the three Glint has built in),
/// the icon the ACP registry gives it (one colour, drawn in the text colour),
/// or the first letter of its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mark {
    /// The maker's own mark, as it publishes it.
    Maker(glint_ui::AgentMark),
    /// The registry's icon, kept at this path on disk.
    Icon(SharedString),
    /// The first letter of the agent's name.
    Monogram(char),
}

/// One agent of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentInfo {
    /// The agent.
    pub agent: Agent,
    /// Who makes it, as a card names it (Anthropic, Google, `node`).
    pub maker: Option<SharedString>,
    /// How it is drawn.
    pub mark: Mark,
    /// Its entry of `glint.agent.servers`: an added agent's.
    pub entry: Option<ServerEntry>,
    /// How it runs, as the Agents picker says it ("npx @github/copilot
    /// 1.0.116", "node ~/agent/index.js").
    pub runs: SharedString,
}

impl AgentInfo {
    /// One of Glint's own agents.
    pub fn built_in(agent: Agent) -> Self {
        let (maker, mark) = match agent {
            Agent::Claude => ("Anthropic", glint_ui::AgentMark::Claude),
            Agent::Codex => ("OpenAI", glint_ui::AgentMark::OpenAi),
            Agent::Cursor => ("Anysphere", glint_ui::AgentMark::Cursor),
            // Not built in: drawn by its name's first letter.
            Agent::Added(added) => {
                return Self::added(agent, None, monogram(added.name()), ServerEntry::default());
            }
        };
        Self {
            agent,
            maker: Some(maker.into()),
            mark: Mark::Maker(mark),
            entry: None,
            // Its CLI, which Glint finds on this machine.
            runs: format!("{} CLI", agent.product()).into(),
        }
    }

    /// An agent the person added, as its entry and the registry name it.
    pub fn added(
        agent: Agent,
        maker: Option<SharedString>,
        mark: Mark,
        entry: ServerEntry,
    ) -> Self {
        Self {
            agent,
            maker,
            mark,
            entry: Some(entry),
            runs: SharedString::default(),
        }
    }
}

/// The monogram of an agent called `name`: its first letter, upper case.
pub fn monogram(name: &str) -> Mark {
    Mark::Monogram(
        name.chars()
            .find(|c| c.is_alphanumeric())
            .map(|c| c.to_uppercase().next().unwrap_or(c))
            .unwrap_or('?'),
    )
}

/// The list and where the agents' files are, for every chat of the app.
#[derive(Clone, Debug, Default)]
pub struct Agents {
    /// The added agents, after Glint's own three.
    pub added: Vec<AgentInfo>,
    /// Glint's folders for agents (`None` in a test that has none).
    pub folders: Option<Folders>,
    /// `glint.agent.registry` (`""`: off).
    pub registry: String,
    /// The profiles of `glint.agent.profiles`, their folders resolved: the accounts of Claude Code
    /// and Codex besides each one's default.
    pub profiles: Vec<Profile>,
}

impl Global for Agents {}

/// What an agent picker offers and a chat runs with: an agent, and one of its profiles (`None`: its
/// default profile, the account its CLI uses).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    /// The agent.
    pub agent: Agent,
    /// Its profile; `None`: its default profile.
    pub profile: Option<Profile>,
}

impl Pick {
    /// `agent` with its default profile.
    pub fn agent(agent: Agent) -> Self {
        Self {
            agent,
            profile: None,
        }
    }

    /// What settings, tasks and saved chats keep: the profile's id, or the agent's.
    pub fn id(&self) -> &str {
        self.profile
            .as_ref()
            .map_or(self.agent.as_str(), |profile| profile.id.as_str())
    }

    /// The short name a button and a tag show: the profile's name, else the name given to
    /// the agent's default profile, else the agent's.
    pub fn label(&self, cx: &App) -> String {
        match &self.profile {
            Some(profile) => profile.name.clone(),
            None => default_name(self.agent, cx).unwrap_or_else(|| self.agent.label().to_string()),
        }
    }

    /// The name a menu row shows: the profile's name, else the name given to the agent's
    /// default profile, else the agent's product.
    pub fn title(&self, cx: &App) -> String {
        match &self.profile {
            Some(profile) => profile.name.clone(),
            None => {
                default_name(self.agent, cx).unwrap_or_else(|| self.agent.product().to_string())
            }
        }
    }
}

/// `id` kept for the run of the app, as an added agent's is: a card's element ids are
/// made from it, and a person has a handful of profiles.
pub fn kept_id(id: &str) -> &'static str {
    use std::collections::BTreeSet;
    use std::sync::{Mutex, PoisonError};
    static KEPT: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(found) = kept.get(id) {
        return found;
    }
    let id: &'static str = Box::leak(id.into());
    kept.insert(id);
    id
}

/// The names given to agents' default profiles (`glint.agent.profiles` entries of an
/// agent's id with `"name"`).
#[derive(Clone, Debug, Default)]
struct DefaultNames(Vec<(Agent, String)>);

impl Global for DefaultNames {}

/// Keeps the names given to agents' default profiles.
pub fn set_default_names(names: Vec<(Agent, String)>, cx: &mut App) {
    cx.set_global(DefaultNames(names));
}

/// The names given to agents' default profiles.
pub fn default_names(cx: &App) -> Vec<(Agent, String)> {
    cx.try_global::<DefaultNames>()
        .map(|names| names.0.clone())
        .unwrap_or_default()
}

/// The name given to `agent`'s default profile, if one was.
pub fn default_name(agent: Agent, cx: &App) -> Option<String> {
    cx.try_global::<DefaultNames>()?
        .0
        .iter()
        .find(|(of, _)| *of == agent)
        .map(|(_, name)| name.clone())
}

/// What an account is called: its profile's name, or for an agent's default profile the
/// name given to it, else the agent's product name ("Claude Code").
pub fn account_name(agent: Agent, profile: Option<&str>, cx: &App) -> String {
    profile
        .and_then(|id| self::profile(id, cx))
        .map(|profile| profile.name)
        .or_else(|| profile.is_none().then(|| default_name(agent, cx)).flatten())
        .unwrap_or_else(|| agent.product().to_string())
}

/// The profiles of `glint.agent.profiles`, in their order.
pub fn profiles(cx: &App) -> Vec<Profile> {
    cx.try_global::<Agents>()
        .map(|agents| agents.profiles.clone())
        .unwrap_or_default()
}

/// The profile `id`, when this machine has it.
pub fn profile(id: &str, cx: &App) -> Option<Profile> {
    cx.try_global::<Agents>()?
        .profiles
        .iter()
        .find(|profile| profile.id == id)
        .cloned()
}

/// Every pick an agent picker offers, in order: each agent of the list, then its profiles under it.
pub fn picks(cx: &App) -> Vec<Pick> {
    let profiles = profiles(cx);
    list(cx)
        .into_iter()
        .flat_map(|info| {
            std::iter::once(Pick::agent(info.agent)).chain(
                profiles
                    .iter()
                    .filter(move |profile| profile.agent == info.agent)
                    .map(move |profile| Pick {
                        agent: info.agent,
                        profile: Some(profile.clone()),
                    }),
            )
        })
        .collect()
}

/// The pick named `id`: a profile's id, or an agent's with its default profile. `None`: this
/// machine knows neither.
pub fn find_pick(id: &str, cx: &App) -> Option<Pick> {
    if let Some(profile) = profile(id, cx) {
        return Some(Pick {
            agent: profile.agent,
            profile: Some(profile),
        });
    }
    find(id, cx).map(Pick::agent)
}

/// Keeps the list and the places every chat uses (the app does, as the
/// settings change).
pub fn set_agents(agents: Agents, cx: &mut App) {
    cx.set_global(agents);
}

/// The list: Glint's own three, then the agents the person added.
pub fn list(cx: &App) -> Vec<AgentInfo> {
    let mut list: Vec<AgentInfo> = Agent::ALL.into_iter().map(AgentInfo::built_in).collect();
    if let Some(agents) = cx.try_global::<Agents>() {
        list.extend(agents.added.iter().cloned());
    }
    list
}

/// What the list says of `agent` (one no longer listed is drawn by its name).
pub fn info(agent: Agent, cx: &App) -> AgentInfo {
    if agent.is_built_in() {
        return AgentInfo::built_in(agent);
    }
    cx.try_global::<Agents>()
        .and_then(|agents| {
            agents
                .added
                .iter()
                .find(|info| info.agent == agent)
                .cloned()
        })
        .unwrap_or_else(|| AgentInfo::built_in(agent))
}

/// The agent of the list named `id` (a chat's saved agent, a setting).
pub fn find(id: &str, cx: &App) -> Option<Agent> {
    Agent::from_name(id).or_else(|| {
        cx.try_global::<Agents>()?
            .added
            .iter()
            .find(|info| info.agent.as_str() == id)
            .map(|info| info.agent)
    })
}

/// Whether `agent` is in the list.
pub fn is_listed(agent: Agent, cx: &App) -> bool {
    agent.is_built_in() || find(agent.as_str(), cx) == Some(agent)
}

/// Glint's folders for agents and the registry's address, when the app gave
/// them.
pub fn places(cx: &App) -> Option<(Folders, String)> {
    let agents = cx.try_global::<Agents>()?;
    Some((agents.folders.clone()?, agents.registry.clone()))
}

/// What getting an added agent ready needs: taken on the UI thread, used off
/// it (it reads the disk and may ask the network and the login shell).
#[derive(Clone, Debug)]
pub struct Preparation {
    /// The agent's id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its entry of `glint.agent.servers`.
    pub entry: ServerEntry,
    /// Glint's folders for agents.
    pub folders: Folders,
    /// `glint.agent.registry` (`""`: off).
    pub registry: String,
}

/// What getting `agent` ready needs; `None` for a built-in agent, one no
/// longer in the list, or while the app has given no folders.
pub fn preparation(agent: Agent, cx: &App) -> Option<Preparation> {
    let Agent::Added(added) = agent else {
        return None;
    };
    // Removed: nothing of it starts or downloads again (its entry is gone).
    if !is_listed(agent, cx) {
        return None;
    }
    let (folders, registry) = places(cx)?;
    Some(Preparation {
        id: added.id().to_string(),
        name: added.name().to_string(),
        entry: info(agent, cx).entry.unwrap_or_default(),
        folders,
        registry,
    })
}

impl Preparation {
    /// Gets the agent ready: how it starts, or what it lacks.
    pub fn prepare(&self) -> Prepared {
        prepare::prepare(
            &self.id,
            &self.entry,
            &self.registry,
            &self.folders,
            SystemTime::now(),
        )
    }

    /// How it starts when it is there already (its own command, a downloaded build, a package that
    /// started before), asking nothing of the network: Past Chats' way, which a commit message's
    /// throwaway chat takes too. `None`: not there yet.
    pub fn launch_if_there(&self) -> Option<Launch> {
        prepare::launch_for_history(&self.id, &self.entry, &self.registry, &self.folders)
    }

    /// What it lacks as far as the disk says (for a card), asking nothing.
    pub fn status(&self) -> Result<(), Missing> {
        prepare::status(&self.id, &self.entry, &self.registry, &self.folders)
    }

    /// The agent, started by `launch`.
    pub fn acp_agent(&self, launch: Launch) -> AcpAgent {
        AcpAgent {
            id: self.id.clone(),
            name: self.name.clone(),
            start: Start::Launch(launch),
        }
    }
}

/// `agent`'s mark in a `size` tile, as the blank chat's cards draw it: a row of the list
/// shows whose chat it is.
pub fn mark(agent: Agent, size: Pixels, cx: &App) -> AnyElement {
    let t = glint_theme::theme(cx);
    // The one agent's entry, not the whole list cloned for every row.
    let info = info(agent, cx);
    let tint = brand::agent_color(agent, t.appearance, t.text.primary);
    agent_mark(info.mark, size, tint, t)
}

/// An agent's mark in a `size` tile: its maker's, as the makers publish them
/// (see `assets/agents/`), the registry's icon (one colour by the registry's
/// rule) in `tint`, the agent's brand colour, or the first letter of its name
/// in it.
pub fn agent_mark(mark: Mark, size: Pixels, tint: Hsla, t: &glint_theme::Theme) -> AnyElement {
    let tile = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size)
        .rounded(t.radius.md)
        .bg(t.surface.selected);
    match mark {
        Mark::Maker(mark) => tile.child(mark.render(size * 0.6, t.appearance)),
        // One colour, as the registry requires: drawn in the brand's.
        Mark::Icon(path) => tile.child(
            gpui_kit::svg()
                .external_path(path)
                .size(size * 0.6)
                .text_color(tint),
        ),
        Mark::Monogram(letter) => tile
            .text_size(size * 0.46)
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .text_color(tint)
            .child(letter.to_string()),
    }
    .into_any_element()
}
