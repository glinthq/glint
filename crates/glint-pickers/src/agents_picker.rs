//! "Agents": the agents a chat can talk to, and the ACP registry.
//!
//! - **Agents**: the list — Glint's own three, then the added agents — each
//!   with its maker and how it runs. ↵ opens a chat with it (as "Agent:
//!   <name>" does); ⌘↵ removes an added agent (its settings entry, and its
//!   downloaded build once no chat runs it).
//! - **ACP Registry**: the registry's agents but Glint's own three, filtered
//!   as you type by name and description; added ones are marked. Its detail
//!   says who makes it, its license and how it would run. ↵ adds it to
//!   `glint.agent.servers` and opens a chat with it. The registry is read
//!   when this tab opens.

use std::collections::HashSet;
use std::ops::Range;
use std::time::SystemTime;

use glint_agent::Agent;
use glint_agent::acp::launch::{NODE_GUIDE, UV_GUIDE};
use glint_agent::http;
use glint_agent::icons;
use glint_agent::registry::{self, Distribution, Format, Read, Registry, RegistryAgent};
use glint_project::fuzzy_match_paths;
use glint_tools::agents::{AgentInfo, Mark, brand};
use glint_ui::HighlightedLabel;
use glint_ui::picker::{KeyHint, Picker, PickerDelegate, PickerRow};
use gpui_kit::{
    AnyElement, Context, DismissEvent, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement, SharedString, Styled, Task, Window, div, px,
};

/// Which list the picker shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentsTab {
    /// The agents a chat can talk to.
    Agents,
    /// The ACP registry.
    Registry,
}

/// What confirming the picker does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentsOutcome {
    /// Open a chat with this agent.
    Use(Agent),
    /// Remove this added agent.
    Remove {
        /// Its id.
        id: String,
        /// Its name.
        name: String,
    },
    /// Add this agent of the registry and open a chat with it.
    Add {
        /// Its id.
        id: String,
        /// Its name.
        name: String,
    },
}

/// Reading the registry for its tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistryState {
    /// Being read.
    Reading,
    /// Read (or its kept copy, with why it could not be read now).
    Read {
        /// Its agents but Glint's own three, by name.
        agents: Vec<RegistryRow>,
        /// Why it could not be read now (its kept copy is shown).
        stale: Option<String>,
    },
    /// Not read, and no copy kept.
    Failed(String),
    /// `glint.agent.registry` is `""`.
    Off,
}

/// An agent of the registry, as its row and detail say it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistryRow {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its version.
    pub version: String,
    /// Who makes it.
    pub maker: Option<String>,
    /// What it is.
    pub description: String,
    /// Its license.
    pub license: Option<String>,
    /// How it would run here ("Runs npx -y @github/copilot@1.0.116 --acp
    /// (needs Node.js)").
    pub runs: String,
    /// Why it cannot be added here ("Glint cannot unpack .tar.bz2 archives
    /// yet"): its row has a Soon tag.
    pub blocked: Option<String>,
    /// Where the registry has its icon.
    pub icon: Option<String>,
}

impl RegistryRow {
    /// The row of `agent`, for this system.
    pub fn new(agent: &RegistryAgent, system: Option<&str>) -> Self {
        let blocked = agent.blocked(system);
        let runs = match agent.distribution(system) {
            _ if blocked.is_some() => blocked.clone().unwrap_or_default(),
            Some(Distribution::Npx(package)) => {
                let mut words = vec!["npx".to_string(), "-y".into(), package.package.clone()];
                words.extend(package.args.iter().cloned());
                format!("Runs {} (needs Node.js)", words.join(" "))
            }
            Some(Distribution::Uvx(package)) => {
                let mut words = vec!["uvx".to_string(), package.package.clone()];
                words.extend(package.args.iter().cloned());
                format!("Runs {} (needs uv)", words.join(" "))
            }
            Some(Distribution::Build(build)) => {
                // A plain program by the name it is saved as (`./opencode`
                // is "opencode"), an archive by its own.
                let file = match build.format() {
                    Format::Raw => std::path::Path::new(&build.cmd).file_name().map_or_else(
                        || build.cmd.clone(),
                        |name| name.to_string_lossy().into_owned(),
                    ),
                    _ => build
                        .archive
                        .split(['?', '#'])
                        .next()
                        .and_then(|path| path.rsplit('/').next())
                        .unwrap_or_default()
                        .to_string(),
                };
                let host = http::host(&build.archive).unwrap_or_default();
                let checked = if build.sha256.is_some() {
                    "SHA-256 checked"
                } else {
                    "no checksum in the registry"
                };
                format!("Downloads {file} from {host}, {checked}")
            }
            None => "Has no build for this system".into(),
        };
        Self {
            id: agent.id.clone(),
            name: agent.name.clone(),
            version: agent.version.clone(),
            maker: agent.maker.clone(),
            description: agent.description.clone(),
            license: agent.license.clone(),
            runs,
            blocked,
            icon: agent.icon.clone(),
        }
    }
}

/// The rows of `registry` for this system: all but Glint's own three, by
/// name.
pub fn registry_rows(registry: &Registry, system: Option<&str>) -> Vec<RegistryRow> {
    let mut rows: Vec<RegistryRow> = registry
        .offered()
        .map(|agent| RegistryRow::new(agent, system))
        .collect();
    rows.sort_by_key(|row| row.name.to_lowercase());
    rows
}

#[derive(Clone, Debug)]
enum Row {
    Agent {
        ix: usize,
        ranges: Vec<Range<usize>>,
    },
    Registry {
        ix: usize,
        ranges: Vec<Range<usize>>,
    },
}

/// What does what the Agents picker was confirmed for: a project window, or the Agents window.
pub type AgentsHost = std::rc::Rc<dyn Fn(AgentsOutcome, &mut Window, &mut gpui_kit::App)>;

/// The [`PickerDelegate`] of the Agents picker.
pub struct AgentsPicker {
    host: Option<AgentsHost>,
    tab: AgentsTab,
    agents: Vec<AgentInfo>,
    added: HashSet<String>,
    registry: RegistryState,
    /// Where the registry is (`glint.agent.registry`) and its copy is kept.
    source: Option<(std::path::PathBuf, String)>,
    query: String,
    rows: Vec<Row>,
    selected: usize,
    /// The registry is being read: typing asks for no other read.
    reading: bool,
    /// The registry's icons kept on disk, by agent id.
    icons: std::collections::HashMap<String, SharedString>,
}

impl AgentsPicker {
    /// A picker for `host` at `tab`, listing `agents`; the registry is at
    /// `registry` (`""`: off), its copy kept in `cache`.
    pub fn new(
        host: Option<AgentsHost>,
        tab: AgentsTab,
        agents: Vec<AgentInfo>,
        source: Option<(std::path::PathBuf, String)>,
    ) -> Self {
        let added = agents
            .iter()
            .filter(|info| !info.agent.is_built_in())
            .map(|info| info.agent.as_str().to_string())
            .collect();
        let registry = match &source {
            Some((_, address)) if address.trim().is_empty() => RegistryState::Off,
            Some(_) => RegistryState::Reading,
            None => RegistryState::Failed("Glint has no cache folder".into()),
        };
        let mut picker = Self {
            host,
            tab,
            agents,
            added,
            registry,
            source,
            query: String::new(),
            rows: Vec::new(),
            selected: 0,
            reading: false,
            icons: Default::default(),
        };
        picker.rebuild("");
        picker
    }

    /// The list shown.
    pub fn tab(&self) -> AgentsTab {
        self.tab
    }

    /// The labels of the rows as drawn (tests).
    pub fn row_labels(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|row| match row {
                Row::Agent { ix, .. } => self.agents[*ix].agent.label().to_string(),
                Row::Registry { ix, .. } => match &self.registry {
                    RegistryState::Read { agents, .. } => agents[*ix].name.clone(),
                    _ => String::new(),
                },
            })
            .collect()
    }

    /// Whether the registry's agent `id` is added (its row is ticked).
    pub fn is_added(&self, id: &str) -> bool {
        self.added.contains(id)
    }

    /// What the row `ix` says at its end, `selected` or not, on `platform`:
    /// "⌘↵ Remove" on a selected added agent (Ctrl+Enter off the Mac);
    /// a registry agent's version, ticked once added, or "Soon".
    pub fn row_end(
        &self,
        ix: usize,
        selected: bool,
        platform: glint_theme::Platform,
    ) -> Option<String> {
        match self.rows.get(ix)? {
            Row::Agent { ix, .. } => {
                let agent = self.agents[*ix].agent;
                (selected && !agent.is_built_in()).then(|| {
                    format!(
                        "{} Remove",
                        glint_ui::format_keystroke("secondary-enter", platform)
                    )
                })
            }
            Row::Registry { ix, .. } => {
                let RegistryState::Read { agents, .. } = &self.registry else {
                    return None;
                };
                let agent = agents.get(*ix)?;
                Some(if agent.blocked.is_some() {
                    "Soon".to_string()
                } else if self.added.contains(&agent.id) {
                    format!("✓ {}", agent.version)
                } else {
                    agent.version.clone()
                })
            }
        }
    }

    /// The line above the list: how reading the registry went (tests).
    pub fn status_text(&self) -> Option<SharedString> {
        PickerDelegate::status(self)
    }

    /// The hints at the foot of the list (tests).
    pub fn hints(&self) -> Vec<(String, String)> {
        PickerDelegate::key_hints(self)
            .into_iter()
            .map(|hint| (hint.keystroke.to_string(), hint.label.to_string()))
            .collect()
    }

    /// The registry's tab, as it stands (tests).
    pub fn registry(&self) -> &RegistryState {
        &self.registry
    }

    /// Takes what reading the registry found (tests call it directly).
    pub fn set_registry(&mut self, state: RegistryState) {
        self.registry = state;
        let query = self.query.clone();
        self.rebuild(&query);
    }

    /// Reads the registry in the background (the tab opened).
    fn read_registry(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some((cache, address)) = self.source.clone() else {
            return;
        };
        if address.trim().is_empty() || self.reading {
            return;
        }
        self.reading = true;
        self.registry = RegistryState::Reading;
        let icon_cache = Some(cache.clone());
        cx.spawn_in(window, async move |picker, cx| {
            let loaded = cx
                .background_executor()
                .spawn(
                    async move { registry::load(&cache, &address, Read::Asked, SystemTime::now()) },
                )
                .await;
            let state = match (loaded.copy, loaded.error) {
                (Some(copy), stale) => RegistryState::Read {
                    agents: registry_rows(&copy.registry, registry::this_system()),
                    stale: stale.map(|error| error.to_string()),
                },
                (None, Some(error)) => RegistryState::Failed(error.to_string()),
                (None, None) => RegistryState::Failed("nothing came back".into()),
            };
            let wanted: Vec<(String, String)> = match &state {
                RegistryState::Read { agents, .. } => agents
                    .iter()
                    .filter_map(|row| Some((row.id.clone(), row.icon.clone()?)))
                    .collect(),
                _ => Vec::new(),
            };
            picker
                .update_in(cx, |picker, window, cx| {
                    picker.delegate.reading = false;
                    picker.delegate.set_registry(state);
                    picker.matches_updated(window, cx);
                })
                .ok();
            // The icons of the rows, read once each, as they are first shown.
            let Some(cache) = icon_cache else {
                return;
            };
            let icons = cx
                .background_executor()
                .spawn(async move {
                    wanted
                        .into_iter()
                        .filter_map(|(id, address)| {
                            let path = icons::kept(&cache, &id)
                                .or_else(|| icons::fetch(&cache, &id, &address).ok())?;
                            Some((id, SharedString::from(path.display().to_string())))
                        })
                        .collect::<std::collections::HashMap<_, _>>()
                })
                .await;
            picker
                .update(cx, |picker, cx| {
                    picker.delegate.icons = icons;
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }

    fn rebuild(&mut self, query: &str) {
        self.query = query.trim().to_string();
        let query = self.query.as_str();
        let matched = |text: &str| -> Option<Vec<Range<usize>>> {
            if query.is_empty() {
                return Some(Vec::new());
            }
            fuzzy_match_paths([text], query, 1)
                .into_iter()
                .next()
                .map(|found| found.highlight_ranges())
        };
        let mut rows = Vec::new();
        match self.tab {
            AgentsTab::Agents => {
                for (ix, info) in self.agents.iter().enumerate() {
                    if let Some(ranges) = matched(info.agent.label()) {
                        rows.push(Row::Agent { ix, ranges });
                    }
                }
            }
            AgentsTab::Registry => {
                if let RegistryState::Read { agents, .. } = &self.registry {
                    for (ix, agent) in agents.iter().enumerate() {
                        // By name, then by what it is.
                        let ranges = match matched(&agent.name) {
                            Some(ranges) => ranges,
                            None if !query.is_empty()
                                && agent
                                    .description
                                    .to_lowercase()
                                    .contains(&query.to_lowercase()) =>
                            {
                                Vec::new()
                            }
                            None => continue,
                        };
                        rows.push(Row::Registry { ix, ranges });
                    }
                }
            }
        }
        self.rows = rows;
        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
    }

    fn outcome(&self, secondary: bool) -> Option<AgentsOutcome> {
        match self.rows.get(self.selected)? {
            Row::Agent { ix, .. } => {
                let agent = self.agents[*ix].agent;
                match (secondary, agent) {
                    (true, Agent::Added(added)) => Some(AgentsOutcome::Remove {
                        id: added.id().to_string(),
                        name: added.name().to_string(),
                    }),
                    // A built-in agent cannot be removed.
                    (true, _) => None,
                    (false, agent) => Some(AgentsOutcome::Use(agent)),
                }
            }
            Row::Registry { ix, .. } => {
                let RegistryState::Read { agents, .. } = &self.registry else {
                    return None;
                };
                let row = &agents[*ix];
                if row.blocked.is_some() {
                    return None;
                }
                if self.added.contains(&row.id) {
                    // Added already: a chat with it.
                    return self
                        .agents
                        .iter()
                        .find(|info| info.agent.as_str() == row.id)
                        .map(|info| AgentsOutcome::Use(info.agent));
                }
                Some(AgentsOutcome::Add {
                    id: row.id.clone(),
                    name: row.name.clone(),
                })
            }
        }
    }

    fn finish(
        &mut self,
        outcome: AgentsOutcome,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) {
        if let Some(host) = self.host.clone() {
            window.defer(cx, move |window, cx| host(outcome, window, cx));
        }
        cx.emit(DismissEvent);
    }

    fn selected_registry_row(&self) -> Option<&RegistryRow> {
        let Row::Registry { ix, .. } = self.rows.get(self.selected)? else {
            return None;
        };
        match &self.registry {
            RegistryState::Read { agents, .. } => agents.get(*ix),
            _ => None,
        }
    }
}

/// An agent's mark, small, for a row; a registry icon or a monogram in `tint`, the agent's brand
/// colour.
fn row_mark(mark: Mark, tint: gpui_kit::Hsla, t: &glint_theme::Theme) -> AnyElement {
    let tile = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(18.))
        .rounded(t.radius.sm)
        .bg(t.surface.selected);
    match mark {
        Mark::Maker(mark) => tile.child(mark.render(px(11.), t.appearance)),
        // One colour, as the registry requires: drawn in the brand's.
        Mark::Icon(path) => tile.child(
            gpui_kit::svg()
                .external_path(path)
                .size(px(11.))
                .text_color(tint),
        ),
        Mark::Monogram(letter) => tile
            .text_size(px(10.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tint)
            .child(letter.to_string()),
    }
    .into_any_element()
}

impl PickerDelegate for AgentsPicker {
    fn modes(&self) -> Vec<SharedString> {
        vec!["Agents".into(), "ACP Registry".into()]
    }

    fn active_mode(&self) -> usize {
        match self.tab {
            AgentsTab::Agents => 0,
            AgentsTab::Registry => 1,
        }
    }

    fn set_active_mode(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.tab = if ix == 1 {
            AgentsTab::Registry
        } else {
            AgentsTab::Agents
        };
        self.selected = 0;
        if self.tab == AgentsTab::Registry && self.registry == RegistryState::Reading {
            self.read_registry(window, cx);
        }
    }

    fn placeholder(&self) -> SharedString {
        match self.tab {
            AgentsTab::Agents => "Search agents…".into(),
            AgentsTab::Registry => "Search the ACP registry…".into(),
        }
    }

    fn match_count(&self) -> usize {
        self.rows.len()
    }

    fn selected_index(&self) -> usize {
        self.selected
    }

    fn set_selected_index(&mut self, ix: usize, _: &mut Window, _: &mut Context<Picker<Self>>) {
        self.selected = ix;
    }

    fn update_matches(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        if self.tab == AgentsTab::Registry && self.registry == RegistryState::Reading {
            self.read_registry(window, cx);
        }
        self.rebuild(query);
        Task::ready(())
    }

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        _: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx);
        let Some(row) = self.rows.get(ix) else {
            return div().into_any_element();
        };
        let ix_row = ix;
        match row {
            Row::Agent { ix, ranges } => {
                let info = &self.agents[*ix];
                let detail = match &info.maker {
                    Some(maker) if !info.runs.is_empty() => format!("{maker} · {}", info.runs),
                    Some(maker) => maker.to_string(),
                    None => info.runs.to_string(),
                };
                let row = PickerRow::new(HighlightedLabel::new(
                    info.agent.label().to_string(),
                    ranges.clone(),
                ))
                .leading(row_mark(
                    info.mark.clone(),
                    brand::agent_color(info.agent, t.appearance, t.text.primary),
                    t,
                ))
                .detail(detail);
                match self.row_end(ix_row, selected, glint_theme::platform(cx)) {
                    Some(text) => row
                        .selected(selected)
                        .trailing_text(text)
                        .into_any_element(),
                    None => row.into_any_element(),
                }
            }
            Row::Registry { ix, ranges } => {
                let RegistryState::Read { agents, .. } = &self.registry else {
                    return div().into_any_element();
                };
                let agent = &agents[*ix];
                let detail = match &agent.maker {
                    Some(maker) => format!("{maker} · {}", agent.description),
                    None => agent.description.clone(),
                };
                let trailing = self
                    .row_end(ix_row, selected, glint_theme::platform(cx))
                    .unwrap_or_default();
                let mark = match self.icons.get(&agent.id) {
                    Some(path) => Mark::Icon(path.clone()),
                    None => glint_tools::agents::monogram(&agent.name),
                };
                PickerRow::new(HighlightedLabel::new(agent.name.clone(), ranges.clone()))
                    .leading(row_mark(
                        mark,
                        brand::color_of(&agent.id, t.appearance, t.text.primary),
                        t,
                    ))
                    .detail(detail)
                    .selected(selected)
                    .trailing_text(trailing)
                    .into_any_element()
            }
        }
    }

    fn confirm(&mut self, secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        if let Some(outcome) = self.outcome(secondary) {
            self.finish(outcome, window, cx);
        }
    }

    /// The registry could not be read, so nothing is listed: ↵ is Try Again.
    fn confirm_without_rows(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        if self.tab == AgentsTab::Registry && matches!(self.registry, RegistryState::Failed(_)) {
            self.read_registry(window, cx);
            cx.notify();
        }
    }

    fn status(&self) -> Option<SharedString> {
        if self.tab != AgentsTab::Registry {
            return None;
        }
        Some(match &self.registry {
            RegistryState::Reading => "Reading the ACP registry…".into(),
            RegistryState::Failed(why) => {
                format!("Glint could not read the ACP registry: {why}.").into()
            }
            RegistryState::Off => "The ACP registry is off (glint.agent.registry).".into(),
            RegistryState::Read {
                stale: Some(why), ..
            } => format!("The ACP registry as read before: {why}.").into(),
            RegistryState::Read { stale: None, .. } => return None,
        })
    }

    fn render_preview(&self, _: &mut Window, cx: &mut Context<Picker<Self>>) -> Option<AnyElement> {
        let row = self.selected_registry_row()?.clone();
        let t = glint_theme::theme(cx);
        let line = |label: &'static str, text: String| {
            div()
                .flex()
                .gap(px(8.))
                .text_size(t.font.ui_size_sm)
                // As wide as the longest label ("Install guide"), on one line.
                .child(
                    div()
                        .flex_none()
                        .w(px(96.))
                        .whitespace_nowrap()
                        .text_color(t.text.faint)
                        .child(label),
                )
                .child(div().min_w_0().text_color(t.text.secondary).child(text))
        };
        let made_by = match (&row.maker, &row.license) {
            (Some(maker), Some(license)) => format!("{maker} · {license}"),
            (Some(maker), None) => maker.clone(),
            (None, Some(license)) => license.clone(),
            (None, None) => "—".into(),
        };
        let guide = if row.runs.contains("needs Node.js") {
            Some(NODE_GUIDE)
        } else if row.runs.contains("needs uv") {
            Some(UV_GUIDE)
        } else {
            None
        };
        Some(
            div()
                .debug_selector(|| "agents-picker-detail".into())
                .px(px(12.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_color(t.text.primary)
                                .font_weight(FontWeight::MEDIUM)
                                .child(row.name.clone()),
                        )
                        .child(div().text_color(t.text.faint).child(row.version.clone())),
                )
                .child(line("Made by", made_by))
                .child(line("How it runs", row.runs))
                .children(guide.map(|guide| line("Install guide", guide.to_string())))
                .into_any_element(),
        )
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        match self.tab {
            AgentsTab::Agents => vec![
                KeyHint::new("enter", "open a chat"),
                // Ctrl+Enter off the Mac, as the picker binds it.
                KeyHint::new("secondary-enter", "remove an added agent"),
                KeyHint::new("tab", "ACP Registry"),
            ],
            AgentsTab::Registry if matches!(self.registry, RegistryState::Failed(_)) => vec![
                KeyHint::new("enter", "Try Again"),
                KeyHint::new("tab", "agents"),
            ],
            // What ↵ does to the selected row: nothing to a Soon one (its
            // detail says why), a chat with one added already.
            AgentsTab::Registry => match self.selected_registry_row() {
                Some(row) if row.blocked.is_some() => vec![KeyHint::new("tab", "agents")],
                Some(row) if self.added.contains(&row.id) => vec![
                    KeyHint::new("enter", "open a chat"),
                    KeyHint::new("tab", "agents"),
                ],
                _ => vec![
                    KeyHint::new("enter", "add and open a chat"),
                    KeyHint::new("tab", "agents"),
                ],
            },
        }
    }

    fn empty_text(&self) -> SharedString {
        match self.tab {
            AgentsTab::Agents => "No agent matches".into(),
            AgentsTab::Registry => match &self.registry {
                RegistryState::Read { .. } => "No agent of the ACP registry matches".into(),
                _ => SharedString::default(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn published() -> Registry {
        Registry::parse(include_str!(
            "../../glint-agent/tests/fixtures/registry.json"
        ))
        .expect("the registry's copy")
    }

    /// The selected row of an added agent says how to remove it, as each platform writes the key; a
    /// built-in one, or a row not selected, says nothing.
    #[test]
    fn the_selected_added_agent_says_how_to_remove_it() {
        use glint_tools::agents::AgentInfo;
        let mut agents: Vec<AgentInfo> = Agent::ALL.into_iter().map(AgentInfo::built_in).collect();
        agents.push(AgentInfo::added(
            Agent::added("gemini", "Gemini CLI"),
            None,
            glint_tools::agents::monogram("Gemini CLI"),
            Default::default(),
        ));
        let picker = AgentsPicker::new(None, AgentsTab::Agents, agents, None);
        let mac = glint_theme::Platform::Mac;
        assert_eq!(picker.row_end(3, true, mac).as_deref(), Some("⌘↵ Remove"));
        assert_eq!(
            picker
                .row_end(3, true, glint_theme::Platform::Windows)
                .as_deref(),
            Some("Ctrl+Enter Remove")
        );
        assert_eq!(picker.row_end(3, false, mac), None, "not selected");
        assert_eq!(picker.row_end(0, true, mac), None, "Claude stays");
    }

    /// The registry's tab lists the registry but Glint's own three, by name, and says how each
    /// would run.
    #[test]
    fn the_registry_tab_lists_the_registry_but_glints_own() {
        let rows = registry_rows(&published(), Some("darwin-aarch64"));
        assert_eq!(rows.len(), 43);
        assert!(
            !rows
                .iter()
                .any(|row| ["cursor", "claude-acp", "codex-acp"].contains(&row.id.as_str()))
        );
        let names: Vec<String> = rows.iter().map(|row| row.name.to_lowercase()).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted, "by name");
        let row = |id: &str| rows.iter().find(|row| row.id == id).expect(id).clone();
        assert_eq!(
            row("github-copilot-cli").runs,
            "Runs npx -y @github/copilot@1.0.116 --acp (needs Node.js)"
        );
        assert_eq!(
            row("opencode").runs,
            "Downloads opencode-darwin-arm64.zip from github.com, SHA-256 checked"
        );
        assert!(row("junie").runs.ends_with("no checksum in the registry"));
        let goose = row("goose");
        assert_eq!(
            goose.blocked.as_deref(),
            Some("Glint cannot unpack .tar.bz2 archives yet")
        );
    }
}
