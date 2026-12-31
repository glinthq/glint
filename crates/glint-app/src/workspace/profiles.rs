//! The workspace's side of agent profiles: the Agent Profiles page, its commands, and what its
//! buttons do: sign in and out of one profile, add, rename, set the model and remove, each written
//! to `glint.agent.profiles` in the user's settings.

use std::collections::HashMap;
use std::time::Duration;

use glint_agent::{Agent, Profile};
use glint_agent_ui::agent::usage as chat_usage;
use glint_settings::settings::{AgentProfileSettings, ProfileAgent, SwitchOnLimit};
use glint_tools::agents::Pick;
use glint_ui::picker::Picker;
use gpui_kit::{
    App, AppContext as _, Context, DismissEvent, Entity, FocusHandle, Subscription, Task, Window,
};

use super::Workspace;
use glint_base::config;
use glint_base::notifications::Notification;
use glint_pickers::profiles_picker::{
    Account, MachineState, ProfileEntry, ProfileOutcome, ProfilesHost, ProfilesPicker,
};

gpui_kit::actions!(
    workspace,
    [
        /// Agents: Profiles: the Agent Profiles page.
        ProfilesOpen,
        /// Agents: Add Profile: the page, ready to name a new profile.
        ProfilesAdd,
        /// Machines: Add Machine, a picker: Connect by Code, or an SSH host.
        MachinesAdd,
        /// Machines: Check: the Agent Profiles page, every machine asked again.
        MachinesCheck,
    ]
);

/// The commands this module adds (registered by the command hub).
pub fn command_actions() -> Vec<(&'static str, Box<dyn gpui_kit::Action>)> {
    vec![
        ("glint.agent.profiles.open", Box::new(ProfilesOpen)),
        ("glint.agent.profiles.add", Box::new(ProfilesAdd)),
        ("glint.machines.add", Box::new(MachinesAdd)),
        ("glint.machines.check", Box::new(MachinesCheck)),
    ]
}

/// The settings key the page writes.
const KEY: &str = "glint.agent.profiles";

/// The models a profile's Model menu offers. Claude Code takes these names for its newest
/// models; Codex's list comes from its server once a chat runs, so its menu offers the
/// agent's own default and what the profile already names.
const CLAUDE_MODELS: &[&str] = &["opus", "sonnet", "haiku"];

/// How often an open page says anew what is left of the limits: it counts in minutes.
const MINUTE: Duration = Duration::from_secs(60);

/// The page of a workspace.
#[derive(Default)]
pub(crate) struct ProfilesState {
    picker: Option<(
        Entity<Picker<ProfilesPicker>>,
        Option<FocusHandle>,
        Subscription,
    )>,
    /// The accounts as last asked, by the row's key (a profile's id, or the agent's).
    accounts: HashMap<String, Account>,
    /// The accounts are a scene's, not asked of the agents (glint-shot).
    stood_in: bool,
    /// What each machine answered, and the profiles' accounts there, by machine id.
    pub(super) machines: HashMap<String, (MachineState, Vec<(String, Account)>)>,
    _watch: Vec<Subscription>,
    /// Says anew every minute what is left of the limits, while the page is open.
    _clock: Option<Task<()>>,
}

/// The listeners of the page's commands on the workspace's root.
pub(crate) fn profiles_listeners(
    root: gpui_kit::Stateful<gpui_kit::Div>,
    cx: &mut Context<Workspace>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    use gpui_kit::InteractiveElement as _;
    root.on_action(cx.listener(|this, _: &ProfilesOpen, window, cx| this.open_profiles(window, cx)))
        .on_action(cx.listener(|this, _: &ProfilesAdd, window, cx| {
            if this.profiles.picker.is_none() {
                this.open_profiles(window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &MachinesAdd, window, cx| {
            this.open_link_page(glint_pickers::link_picker::Page::Add, window, cx)
        }))
        .on_action(cx.listener(|this, _: &MachinesCheck, window, cx| {
            if this.profiles.picker.is_none() {
                this.open_profiles(window, cx);
            } else {
                this.check_machines(None, window, cx);
            }
        }))
}

/// A profile's id made from its name: lower-case letters, digits and `-`, never an agent's
/// and never one `taken` has ("Claude · work" → `claude-work`, then `claude-work-2`).
pub fn id_from_name(name: &str, taken: &[&str]) -> String {
    let mut id = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            id.push(c);
        } else if !id.ends_with('-') && !id.is_empty() {
            id.push('-');
        }
    }
    let id = id.trim_end_matches('-').to_owned();
    let id = if id.is_empty() {
        "profile".to_owned()
    } else {
        id
    };
    let free = |id: &str| glint_settings::settings::profile_id_problem(id, taken).is_none();
    if free(&id) {
        return id;
    }
    (2..)
        .map(|n| format!("{id}-{n}"))
        .find(|id| free(id))
        .unwrap_or(id)
}

/// The entry of the profile `id` among `entries`, to change in place.
fn entry_of<'a>(
    entries: &'a mut [serde_json::Value],
    id: &str,
) -> Option<&'a mut serde_json::Map<String, serde_json::Value>> {
    entries
        .iter_mut()
        .filter_map(serde_json::Value::as_object_mut)
        .find(|entry| entry.get("id").and_then(serde_json::Value::as_str) == Some(id))
}

/// Pauses (`true`) or resumes the profile `key` among `entries`: an added profile gets
/// `"paused": true` or loses it; an agent's default profile (`claude`, `codex`) gets an entry of
/// its id with `"paused": true`, which turning its switch on again takes out.
pub fn pause_entry(entries: &mut Vec<serde_json::Value>, key: &str, paused: bool) {
    set_field(entries, key, "paused", paused.then(|| true.into()));
}

/// Names the profile `key` among `entries`: an added profile's `"name"`; an agent's default
/// profile (`claude`, `codex`) gets an entry of its id with `"name"`, which its product name
/// ("Claude Code") takes out again.
pub fn rename_entry(entries: &mut Vec<serde_json::Value>, key: &str, name: &str) {
    let name = name.trim();
    let product = [Agent::Claude, Agent::Codex]
        .into_iter()
        .find(|agent| agent.as_str() == key)
        .map(Agent::product);
    let value = (Some(name) != product && !name.is_empty()).then(|| name.into());
    if product.is_none() && value.is_none() {
        return;
    }
    set_field(entries, key, "name", value);
}

/// Sets (`Some`) or takes out `field` of the profile `key`'s entry. An agent's default
/// profile has an entry only while it holds something: it is made when needed and taken
/// out when only its id is left.
fn set_field(
    entries: &mut Vec<serde_json::Value>,
    key: &str,
    field: &str,
    value: Option<serde_json::Value>,
) {
    let is_default = key == Agent::Claude.as_str() || key == Agent::Codex.as_str();
    // An agent's id names no profile of its own: its entry holds its id, `paused` and
    // `name` only.
    let ours = |entry: &serde_json::Value| {
        entry.as_object().is_some_and(|entry| {
            entry.get("id").and_then(serde_json::Value::as_str) == Some(key)
                && (!is_default
                    || entry
                        .keys()
                        .all(|k| k == "id" || k == "paused" || k == "name"))
        })
    };
    let at = entries.iter().position(ours);
    let at = match (at, &value) {
        (Some(at), _) => at,
        (None, Some(_)) if is_default => {
            entries.push(serde_json::json!({ "id": key }));
            entries.len() - 1
        }
        (None, _) => return,
    };
    let Some(entry) = entries[at].as_object_mut() else {
        return;
    };
    match value {
        Some(value) => {
            entry.insert(field.into(), value);
        }
        None => {
            entry.remove(field);
        }
    }
    if is_default && entry.keys().all(|k| k == "id") {
        entries.remove(at);
    }
}

/// The JSON of `profiles` as settings.json keeps it: unset fields left out.
fn to_json(profiles: &[AgentProfileSettings]) -> serde_json::Value {
    let entries = profiles
        .iter()
        .map(|profile| {
            let mut entry = serde_json::Map::new();
            entry.insert("id".into(), profile.id.clone().into());
            if !profile.name.trim().is_empty() {
                entry.insert("name".into(), profile.name.clone().into());
            }
            entry.insert(
                "agent".into(),
                match profile.agent {
                    ProfileAgent::Claude => "claude",
                    ProfileAgent::Codex => "codex",
                }
                .into(),
            );
            if let Some(folder) = &profile.folder {
                entry.insert("folder".into(), folder.clone().into());
            }
            if let Some(model) = &profile.model {
                entry.insert("model".into(), model.clone().into());
            }
            serde_json::Value::Object(entry)
        })
        .collect();
    serde_json::Value::Array(entries)
}

impl Workspace {
    /// `glint.agent.profiles.open`: the Agent Profiles page, or closes it.
    pub fn open_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.profiles.picker.is_some() {
            self.close_profiles(window, cx);
            return;
        }
        self.close_agents_picker(window, cx);
        self.close_popup(window, cx);
        self.clear_overlay(window, cx);
        let workspace = cx.entity().downgrade();
        let host: ProfilesHost = std::rc::Rc::new(move |outcome, window, cx| {
            workspace
                .update(cx, |workspace, cx| {
                    workspace.apply_profile_outcome(outcome, window, cx)
                })
                .ok();
        });
        let mut delegate = ProfilesPicker::new(Some(host), self.profile_entries(cx));
        delegate.set_machines(self.machine_entries(cx));
        delegate.set_switching(Self::switches_accounts(cx));
        let delegate = delegate
            .with_locale(glint_ui::locale(cx))
            .with_models(self.profile_models(cx));
        let animate = self.options.animate;
        let picker = cx.new(|cx| {
            let picker = Picker::new(delegate, window, cx);
            if animate {
                picker
            } else {
                picker.without_animation()
            }
        });
        let return_focus = window.focused(cx);
        let subscription =
            cx.subscribe_in(&picker, window, |this, _, _: &DismissEvent, window, cx| {
                this.close_profiles(window, cx);
            });
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        self.profiles.picker = Some((picker, return_focus, subscription));
        self.profiles._watch = vec![
            cx.observe_global_in::<glint_tools::agents::Agents>(window, |this, window, cx| {
                this.refill_profiles(window, cx)
            }),
            cx.observe_global_in::<chat_usage::UsageState>(window, |this, window, cx| {
                this.refill_profiles(window, cx)
            }),
        ];
        self.profiles._clock = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(MINUTE).await;
                let filled = this.update_in(cx, |this, window, cx| {
                    this.refill_profiles(window, cx);
                });
                if filled.is_err() {
                    break;
                }
            }
        }));
        self.check_accounts(None, window, cx);
        self.check_machines(None, window, cx);
        cx.notify();
    }

    /// Closes the Agent Profiles page.
    pub fn close_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, return_focus, _)) = self.profiles.picker.take() {
            self.profiles._watch.clear();
            self.profiles._clock = None;
            match return_focus {
                Some(handle) => window.focus(&handle, cx),
                None => self.focus_editor(window, cx),
            }
            cx.notify();
        }
    }

    /// The open Agent Profiles page (to draw, and for tests).
    pub fn profiles_picker(&self) -> Option<Entity<Picker<ProfilesPicker>>> {
        self.profiles
            .picker
            .as_ref()
            .map(|(picker, _, _)| picker.clone())
    }

    /// The page's rows, in the status bar's order: Claude Code's default profile, its added ones,
    /// then Codex's.
    fn profile_entries(&self, cx: &App) -> Vec<ProfileEntry> {
        let profiles = glint_tools::agents::profiles(cx);
        let mode = chat_usage::mode(cx);
        let rows = chat_usage::popover(
            &chat_usage::usage(cx),
            &profiles,
            mode,
            std::time::SystemTime::now(),
            glint_ui::locale(cx),
        );
        let limits = |agent: Agent, profile: Option<&str>| {
            (mode != glint_agent::usage::Mode::Off).then(|| {
                rows.iter()
                    .find(|rows| rows.agent == agent && rows.profile.as_deref() == profile)
                    .map(|rows| rows.windows.clone())
                    .unwrap_or_default()
            })
        };
        let account = |key: &str| {
            self.profiles
                .accounts
                .get(key)
                .cloned()
                .unwrap_or(Account::Checking)
        };
        let settings = config::settings(cx);
        let paused = glint_base::accounts::paused(&settings.glint);
        let is_paused = |agent: Agent, id: Option<&str>| {
            paused.contains(&glint_agent::switch::Key::new(agent, id))
        };
        let own = [
            (Agent::Claude, &settings.glint.agent_claude_model),
            (Agent::Codex, &settings.glint.agent_codex_model),
        ];
        let own = own.map(|(agent, model)| ProfileEntry {
            id: None,
            agent,
            name: glint_tools::agents::account_name(agent, None, cx),
            folder: None,
            model: model.clone(),
            account: account(agent.as_str()),
            limits: limits(agent, None),
            paused: is_paused(agent, None),
        });
        let added = profiles.iter().map(|profile| ProfileEntry {
            id: Some(profile.id.clone()),
            agent: profile.agent,
            name: profile.name.clone(),
            folder: Some(profile.folder.clone()),
            model: profile.model.clone(),
            account: account(&profile.id),
            limits: limits(profile.agent, Some(&profile.id)),
            paused: is_paused(profile.agent, Some(&profile.id)),
        });
        let mut entries: Vec<ProfileEntry> = own.into_iter().chain(added).collect();
        entries.sort_by_key(|entry| chat_usage::place(entry.agent, entry.id.as_deref(), &profiles));
        entries
    }

    /// Whether `glint.agent.switchOnLimit` lets a chat go on with another account.
    fn switches_accounts(cx: &App) -> bool {
        config::settings(cx).glint.agent_switch_on_limit != SwitchOnLimit::Off
    }

    /// The models each agent's Model menu offers.
    fn profile_models(&self, cx: &App) -> Vec<(Agent, Vec<String>)> {
        let mut codex: Vec<String> = glint_tools::agents::profiles(cx)
            .into_iter()
            .filter(|profile| profile.agent == Agent::Codex)
            .filter_map(|profile| profile.model)
            .collect();
        codex.sort();
        codex.dedup();
        vec![
            (
                Agent::Claude,
                CLAUDE_MODELS.iter().map(|m| (*m).to_owned()).collect(),
            ),
            (Agent::Codex, codex),
        ]
    }

    /// Fills the page again, as the settings, the accounts and the usage say now.
    pub(super) fn refill_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.profiles_picker() else {
            return;
        };
        let entries = self.profile_entries(cx);
        let models = self.profile_models(cx);
        let machines = self.machine_entries(cx);
        let switching = Self::switches_accounts(cx);
        picker.update(cx, |picker, cx| {
            picker.delegate.set_switching(switching);
            picker.delegate.set_machines(machines);
            picker.delegate.set_entries(entries);
            picker.delegate.set_models(models);
            picker.matches_updated(window, cx);
        });
    }

    /// The profile of the row `key`: `None` with its agent for a default profile, `None`
    /// altogether when no row has that key.
    pub(super) fn profile_of_key(&self, key: &str, cx: &App) -> Option<(Agent, Option<Profile>)> {
        match glint_tools::agents::find_pick(key, cx)? {
            Pick {
                agent,
                profile: None,
            } if matches!(agent, Agent::Claude | Agent::Codex) => Some((agent, None)),
            Pick {
                agent,
                profile: Some(profile),
            } => Some((agent, Some(profile))),
            _ => None,
        }
    }

    /// The program the settings name for `agent` (empty: find it on the PATH).
    fn program_of(agent: &Agent, cx: &App) -> String {
        let glint = &config::settings(cx).glint;
        match agent {
            Agent::Claude => glint.agent_claude_path.clone(),
            Agent::Codex => glint.agent_codex_path.clone(),
            _ => None,
        }
        .unwrap_or_default()
    }

    /// The page shows `accounts` and asks no agent (screenshots: the picture does not
    /// change with the machine's own sign-ins).
    pub fn stand_in_profile_accounts(&mut self, accounts: HashMap<String, Account>) {
        self.profiles.accounts = accounts;
        self.profiles.stood_in = true;
    }

    /// The page shows `machines` as they answered, and asks none (screenshots).
    pub fn stand_in_machines(
        &mut self,
        machines: HashMap<String, (MachineState, Vec<(String, Account)>)>,
    ) {
        self.profiles.machines = machines;
        self.profiles.stood_in = true;
    }

    /// Whether the page's answers are a scene's.
    pub(super) fn profiles_stood_in(&self) -> bool {
        self.profiles.stood_in
    }

    /// Asks each profile's agent which account it is signed in to (only `only`, when
    /// given), in the background: the rows say "Checking…" until it answers.
    fn check_accounts(&mut self, only: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        if self.profiles.stood_in {
            self.refill_profiles(window, cx);
            return;
        }
        let mut asks: Vec<(String, Agent, Option<Profile>, String)> = Vec::new();
        for agent in [Agent::Claude, Agent::Codex] {
            let program = Self::program_of(&agent, cx);
            asks.push((agent.as_str().to_owned(), agent, None, program));
        }
        for profile in glint_tools::agents::profiles(cx) {
            let program = Self::program_of(&profile.agent, cx);
            asks.push((profile.id.clone(), profile.agent, Some(profile), program));
        }
        if let Some(only) = only {
            asks.retain(|(key, ..)| key == only);
        }
        for (key, ..) in &asks {
            self.profiles
                .accounts
                .insert(key.clone(), Account::Checking);
        }
        self.refill_profiles(window, cx);
        let locale = glint_ui::locale(cx);
        for (key, agent, profile, program) in asks {
            let id = profile.as_ref().map(|profile| profile.id.clone());
            let asked = cx.background_spawn(async move {
                match agent {
                    Agent::Claude => {
                        match glint_agent::auth::status_as(&program, profile.as_ref()) {
                            None => Account::Unknown,
                            Some(status) if !status.logged_in => Account::SignedOut,
                            // An API key (`ANTHROPIC_API_KEY` in Glint's environment, which
                            // every profile inherits) has no account to name: say it is a key,
                            // never that the profile's folder is signed in.
                            Some(status)
                                if status.email.is_none() && status.method == "api_key" =>
                            {
                                Account::SignedIn(glint_l10n::tr!(locale, "API key").to_owned())
                            }
                            Some(status) => Account::SignedIn(
                                [status.email, status.subscription]
                                    .into_iter()
                                    .flatten()
                                    .collect::<Vec<_>>()
                                    .join(" · "),
                            ),
                        }
                    }
                    _ => match glint_agent::auth::codex_status_as(&program, profile.as_ref()) {
                        None => Account::Unknown,
                        Some(None) => Account::SignedOut,
                        Some(Some(who)) => Account::SignedIn(who),
                    },
                }
            });
            cx.spawn_in(window, async move |this, cx| {
                let account = asked.await;
                this.update_in(cx, |this, window, cx| {
                    // A switch on a usage limit passes over a profile seen signed out.
                    match &account {
                        Account::SignedOut | Account::SignedIn(_) => {
                            glint_agent_ui::agent::switch::note_signed_in(
                                agent,
                                id.as_deref(),
                                matches!(account, Account::SignedIn(_)),
                                cx,
                            );
                        }
                        Account::Checking | Account::Unknown => {}
                    }
                    this.profiles.accounts.insert(key, account);
                    this.refill_profiles(window, cx);
                })
                .ok();
            })
            .detach();
        }
    }

    /// Does what the page asked.
    pub fn apply_profile_outcome(
        &mut self,
        outcome: ProfileOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            ProfileOutcome::SignIn(key) => self.sign_in_profile(&key, window, cx),
            ProfileOutcome::SignOut(key) => self.sign_out_profile(&key, window, cx),
            ProfileOutcome::Add(agent, name) => {
                let taken: Vec<String> = config::settings(cx)
                    .glint
                    .agent_profiles
                    .iter()
                    .map(|profile| profile.id.clone())
                    .collect();
                let taken: Vec<&str> = taken.iter().map(String::as_str).collect();
                let id = id_from_name(&name, &taken);
                let entry = to_json(&[AgentProfileSettings {
                    id: id.clone(),
                    name: name.trim().to_owned(),
                    agent: match agent {
                        Agent::Codex => ProfileAgent::Codex,
                        _ => ProfileAgent::Claude,
                    },
                    folder: None,
                    model: None,
                    paused: false,
                }]);
                let added = self.change_profiles(cx, |entries| {
                    if let serde_json::Value::Array(new) = entry {
                        entries.extend(new);
                    }
                });
                if added {
                    // A new profile is signed out: the page offers Sign In at once.
                    self.profiles
                        .accounts
                        .insert(id.clone(), Account::SignedOut);
                    self.refill_profiles(window, cx);
                    if let Some(picker) = self.profiles_picker() {
                        picker.update(cx, |picker, cx| {
                            picker.delegate.select(&id);
                            picker.set_query("", window, cx);
                        });
                    }
                }
            }
            ProfileOutcome::Rename(id, name) => {
                let renamed = self.change_profiles(cx, |entries| rename_entry(entries, &id, &name));
                if renamed && let Some(picker) = self.profiles_picker() {
                    picker.update(cx, |picker, cx| picker.set_query("", window, cx));
                    self.refill_profiles(window, cx);
                }
            }
            ProfileOutcome::Model(id, model) => {
                self.change_profiles(cx, |entries| {
                    if let Some(entry) = entry_of(entries, &id) {
                        match model {
                            Some(model) => entry.insert("model".into(), model.into()),
                            None => entry.remove("model"),
                        };
                    }
                });
            }
            ProfileOutcome::Remove(id) => {
                let removed = self.change_profiles(cx, |entries| {
                    entries.retain(|entry| {
                        entry.get("id").and_then(serde_json::Value::as_str) != Some(id.as_str())
                    });
                });
                if removed {
                    self.profiles.accounts.remove(&id);
                }
            }
            ProfileOutcome::Pause(key, paused) => {
                if self.change_profiles(cx, |entries| pause_entry(entries, &key, paused)) {
                    self.refill_profiles(window, cx);
                }
            }
            ProfileOutcome::Edit => self.open_settings_json(false, Some(KEY), window, cx),
            ProfileOutcome::CheckMachine(id) => self.check_machines(Some(&id), window, cx),
            ProfileOutcome::SignInThere(machine, key) => {
                self.sign_in_there(&machine, &key, window, cx);
            }
            ProfileOutcome::AddMachine => {
                self.close_profiles(window, cx);
                self.open_link_page(glint_pickers::link_picker::Page::Add, window, cx);
            }
            ProfileOutcome::ForgetMachine(id) => self.forget_machine(&id, window, cx),
            ProfileOutcome::UpdateGlint => glint_base::updater::check_now(true, cx),
            // The page fills its own query; nothing reaches here.
            ProfileOutcome::BeginRename(_) => {}
        }
    }

    /// Changes the entries of `glint.agent.profiles` as the user's settings.json holds them
    /// (the ones Glint refuses too, which stay as written); says so when it can't.
    fn change_profiles(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Vec<serde_json::Value>),
    ) -> bool {
        let written = config::update_user_setting(
            KEY,
            |current| {
                let mut entries = match current {
                    Some(serde_json::Value::Array(entries)) => entries.clone(),
                    _ => Vec::new(),
                };
                change(&mut entries);
                serde_json::Value::Array(entries)
            },
            cx,
        );
        match written {
            Ok(()) => true,
            Err(error) => {
                self.notify(
                    Notification::error("Could not save the profiles").message(error.to_string()),
                    cx,
                );
                false
            }
        }
    }

    /// Sign In: a chat of the profile opens beside and signs in there, with the browser and
    /// the code as any chat's sign-in, into that profile's folder only.
    fn sign_in_profile(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((agent, profile)) = self.profile_of_key(key, cx) else {
            return;
        };
        self.close_profiles(window, cx);
        let id = profile.as_ref().map(|profile| profile.id.clone());
        let pick = Pick { agent, profile };
        self.open_agent_chat_beside_as(None, None, Some(pick), None, window, cx);
        // The chat just opened: blank, of that agent and profile, the newest such.
        let chat = self
            .items_of::<glint_tabs::items::tools::AgentItem>(cx)
            .into_iter()
            .map(|item| item.read(cx).tool().clone())
            .rfind(|view| {
                let view = view.read(cx);
                view.takes_a_chat()
                    && view.agent() == agent
                    && view.profile().map(|profile| profile.id.as_str()) == id.as_deref()
            });
        if let Some(view) = chat {
            view.update(cx, |view, cx| {
                view.start_sign_in(glint_agent::auth::LoginMethod::Claude, cx)
            });
        }
        // The page asks again when it opens next.
        self.profiles.accounts.remove(key);
    }

    /// Sign Out: that profile's folder alone loses its account.
    fn sign_out_profile(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((agent, profile)) = self.profile_of_key(key, cx) else {
            return;
        };
        let program = Self::program_of(&agent, cx);
        let key = key.to_owned();
        self.profiles
            .accounts
            .insert(key.clone(), Account::Checking);
        self.refill_profiles(window, cx);
        let done = cx.background_spawn(async move {
            glint_agent::auth::sign_out(agent, &program, profile.as_ref())
        });
        cx.spawn_in(window, async move |this, cx| {
            let done = done.await;
            this.update_in(cx, |this, window, cx| {
                if let Err(error) = done {
                    this.notify(
                        Notification::error("Could not sign out").message(error.to_string()),
                        cx,
                    );
                }
                this.check_accounts(Some(&key), window, cx);
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_come_from_names() {
        assert_eq!(id_from_name("Claude · work", &[]), "claude-work");
        assert_eq!(
            id_from_name("Claude · work", &["claude-work"]),
            "claude-work-2"
        );
        assert_eq!(id_from_name("Claude", &[]), "claude-2");
        assert_eq!(id_from_name("  ", &[]), "profile");
        assert_eq!(id_from_name("Личный", &[]), "profile");
    }

    #[test]
    fn unset_fields_are_left_out() {
        let json = to_json(&[AgentProfileSettings {
            id: "work".into(),
            name: String::new(),
            agent: ProfileAgent::Codex,
            folder: None,
            model: Some("gpt".into()),
            paused: false,
        }]);
        assert_eq!(
            json,
            serde_json::json!([{"id": "work", "agent": "codex", "model": "gpt"}])
        );
    }
}
