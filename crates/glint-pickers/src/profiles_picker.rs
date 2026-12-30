//! "Agent Profiles": the palette's popup that lists the accounts of Claude Code and Codex.
//!
//! - **A row** per profile: each agent's default profile first (the account its CLI uses),
//!   then the profiles of `glint.agent.profiles`. Its agent's mark, its name, the agent and
//!   its model, and at the right the account it is signed in to, or "Not signed in".
//! - **↵** signs a signed-out profile in. **⌘↵** removes an added one, after asking.
//! - **Under the list**, the selected profile: its account, model, usage and folder, and its
//!   actions (Sign In, Sign Out, Rename… or Rename to the query, Model, Remove). **The foot**: + Claude
//!   Profile and + Codex Profile, named by what the query holds.
//! - **Machines**, under it: each machine of `glint.machines`, its state (online, unreachable, not
//!   set up and what is missing), its limit, and the selected profile's account there; Check asks
//!   it again, Sign In There signs the profile in on it. + Machine adds one to settings.json.

use std::path::PathBuf;
use std::rc::Rc;

use glint_agent::Agent;
use glint_kit::button::Button;
use glint_kit::select::{Select, SelectOption, SelectSize};
use glint_l10n::{Locale, tr};
use glint_ui::HighlightedLabel;
use glint_ui::picker::{KeyHint, Picker, PickerDelegate, PickerRow};
use gpui_kit::{
    AnyElement, App, Context, DismissEvent, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement, SharedString, Styled, Task, Window, div, px,
};

/// What a profile's account is, as far as Glint knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Account {
    /// Being asked of the agent.
    Checking,
    /// No account is signed in.
    SignedOut,
    /// Signed in: the email and the plan, or what the agent says of it.
    SignedIn(String),
    /// The agent is not installed, or did not answer.
    Unknown,
}

/// One row of the page.
#[derive(Clone, Debug, PartialEq)]
pub struct ProfileEntry {
    /// The profile's id; `None`: the agent's default profile.
    pub id: Option<String>,
    /// Claude Code or Codex.
    pub agent: Agent,
    /// What the row is called ("Claude · work"; a default profile: the agent's product).
    pub name: String,
    /// Its config folder; `None`: the agent's own (a default profile).
    pub folder: Option<PathBuf>,
    /// The model a new chat of it starts with; `None`: the agent's default.
    pub model: Option<String>,
    /// Its account.
    pub account: Account,
    /// Its 5-hour and weekly use ("5-hour 40% · Weekly 12%"); `None` until a chat of it ran.
    pub usage: Option<String>,
    /// Paused: a switch on a usage limit never goes on with it.
    pub paused: bool,
}

impl ProfileEntry {
    /// The pick this row is (its id, or its agent's).
    pub fn key(&self) -> String {
        self.id
            .clone()
            .unwrap_or_else(|| self.agent.as_str().to_owned())
    }

    /// What the row says under its name: its agent and its model.
    pub fn detail_in(&self, locale: Locale) -> String {
        let model = self
            .model
            .clone()
            .unwrap_or_else(|| tr!(locale, "default model").to_owned());
        match &self.id {
            None => format!("{} · {model}", tr!(locale, "Default profile")),
            Some(_) => format!("{} · {model}", self.agent.product()),
        }
    }

    /// What the row says at its right: the account.
    pub fn end_in(&self, locale: Locale) -> String {
        match &self.account {
            Account::Checking => tr!(locale, "Checking…").to_owned(),
            Account::SignedOut => tr!(locale, "Not signed in").to_owned(),
            Account::SignedIn(who) => who.clone(),
            Account::Unknown => tr!(locale, "Not installed").to_owned(),
        }
    }
}

/// What a machine of `glint.machines` is, as far as Glint knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MachineState {
    /// Not asked yet.
    Unchecked,
    /// Being asked.
    Checking,
    /// It answers and has git and an agent: its system ("Windows").
    Online(String),
    /// It answers but lacks these ("git", "Claude Code").
    NotSetUp(Vec<String>),
    /// It does not answer, and why.
    Unreachable(String),
    /// The Glint there runs another version: its version.
    VersionsDiffer(String),
}

/// One machine of the Machines part.
#[derive(Clone, Debug, PartialEq)]
pub struct MachineEntry {
    /// Its id in `glint.machines`.
    pub id: String,
    /// Its name ("Home PC").
    pub name: String,
    /// How it is reached: "by code" for a paired computer, "SSH · `target`".
    pub target: String,
    /// It was paired by code: it can be forgotten.
    pub by_code: bool,
    /// Task chats at once there.
    pub max_agents: u32,
    /// What it answered.
    pub state: MachineState,
    /// The profiles' accounts there, by the row's key.
    pub accounts: Vec<(String, Account)>,
}

impl MachineEntry {
    /// What its row says of its state, in `locale`.
    pub fn state_in(&self, locale: Locale) -> String {
        match &self.state {
            MachineState::Unchecked => tr!(locale, "Not checked").to_owned(),
            MachineState::Checking => tr!(locale, "Checking…").to_owned(),
            MachineState::Online(system) => tr!(locale, "Online · {system}", system = system),
            MachineState::NotSetUp(missing) => tr!(
                locale,
                "Not set up: {missing} missing",
                missing = missing.join(", ")
            ),
            MachineState::Unreachable(why) => tr!(locale, "Unreachable: {why}", why = why),
            MachineState::VersionsDiffer(theirs) => tr!(
                locale,
                "Glint versions differ: {theirs} there, {ours} here. Update the older one.",
                theirs = theirs,
                ours = glint_link::VERSION
            ),
        }
    }

    /// The account of the profile `key` there.
    pub fn account_of(&self, key: &str) -> Option<&Account> {
        self.accounts
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, account)| account)
    }
}

/// What the page asks the workspace to do.
#[derive(Clone, Debug, PartialEq)]
pub enum ProfileOutcome {
    /// Sign the profile in (its key: a profile's id, or the agent's for its default).
    SignIn(String),
    /// Sign the profile out.
    SignOut(String),
    /// Add a profile of the agent, named so.
    Add(Agent, String),
    /// Rename a profile (its key: an id, or an agent's for its default; the new name).
    Rename(String, String),
    /// Rename…: puts the profile's name (here) in the query to be edited, so Rename to
    /// "…" follows. The page does it itself; the host never gets it.
    BeginRename(String),
    /// The model a new chat of a profile starts with (its id; `None`: the agent's default).
    Model(String, Option<String>),
    /// Remove a profile, once asked: its folder stays on disk.
    Remove(String),
    /// Pause (`true`) or resume a profile (its key): a switch on a usage limit never goes on with a
    /// paused one.
    Pause(String, bool),
    /// Edit `glint.agent.profiles` in settings.json.
    Edit,
    /// Ask the machine (its id) again: Check.
    CheckMachine(String),
    /// Sign the profile (its key) in on the machine (its id).
    SignInThere(String, String),
    /// Add a machine: the Add Machine picker.
    AddMachine,
    /// Forget a machine paired by code (its id), once asked.
    ForgetMachine(String),
    /// Look for a Glint update here (versions differ).
    UpdateGlint,
}

/// Does what the page was asked for.
pub type ProfilesHost = Rc<dyn Fn(ProfileOutcome, &mut Window, &mut App)>;

/// The [`PickerDelegate`] of the Agent Profiles page.
pub struct ProfilesPicker {
    host: Option<ProfilesHost>,
    entries: Vec<ProfileEntry>,
    query: String,
    rows: Vec<usize>,
    selected: usize,
    /// The profile Remove asks about, until the person answers.
    removing: Option<String>,
    /// The models a profile's menu offers, by agent.
    models: Vec<(Agent, Vec<String>)>,
    /// The machines of `glint.machines`.
    machines: Vec<MachineEntry>,
    locale: Locale,
}

impl ProfilesPicker {
    /// A page for `host`, listing `entries`.
    pub fn new(host: Option<ProfilesHost>, entries: Vec<ProfileEntry>) -> Self {
        let mut picker = Self {
            host,
            entries,
            query: String::new(),
            rows: Vec::new(),
            selected: 0,
            removing: None,
            models: Vec::new(),
            machines: Vec::new(),
            locale: Locale::default(),
        };
        picker.rebuild("");
        picker
    }

    /// The page in `locale`.
    pub fn with_locale(mut self, locale: Locale) -> Self {
        self.locale = locale;
        self
    }

    /// The models each agent's Model menu offers.
    pub fn with_models(mut self, models: Vec<(Agent, Vec<String>)>) -> Self {
        self.models = models;
        self
    }

    /// The models each agent's Model menu offers, again.
    pub fn set_models(&mut self, models: Vec<(Agent, Vec<String>)>) {
        self.models = models;
    }

    /// The machines of the Machines part, again.
    pub fn set_machines(&mut self, machines: Vec<MachineEntry>) {
        self.machines = machines;
    }

    /// The Machines part as drawn: each machine's name, state, limit, and the selected
    /// profile's account there (tests).
    pub fn machine_rows(&self) -> Vec<(String, String, String, String)> {
        let key = self.selected_entry().map(ProfileEntry::key);
        self.machines
            .iter()
            .map(|machine| {
                let account = key
                    .as_deref()
                    .and_then(|key| machine.account_of(key))
                    .map_or_else(
                        || "—".to_owned(),
                        |account| account_text(account, self.locale),
                    );
                (
                    machine.name.clone(),
                    machine.state_in(self.locale),
                    tr!(self.locale, "limit {n}", n = machine.max_agents),
                    account,
                )
            })
            .collect()
    }

    /// The actions of the machine `id` for the selected profile, as their buttons say them
    /// in English (tests): Check, and Sign In There while the profile is signed out there.
    pub fn machine_actions(&self, id: &str) -> Vec<(String, ProfileOutcome)> {
        let Some(machine) = self.machines.iter().find(|m| m.id == id) else {
            return Vec::new();
        };
        let mut out = vec![(
            "Check".to_owned(),
            ProfileOutcome::CheckMachine(id.to_owned()),
        )];
        if matches!(machine.state, MachineState::VersionsDiffer(_)) {
            out.push(("Update".to_owned(), ProfileOutcome::UpdateGlint));
        }
        if machine.by_code {
            out.push((
                "Forget".to_owned(),
                ProfileOutcome::ForgetMachine(id.to_owned()),
            ));
        }
        if let Some(entry) = self.selected_entry()
            && matches!(machine.state, MachineState::Online(_))
            && entry.agent == Agent::Claude
            && machine.account_of(&entry.key()) == Some(&Account::SignedOut)
        {
            out.push((
                "Sign In There".to_owned(),
                ProfileOutcome::SignInThere(id.to_owned(), entry.key()),
            ));
        }
        out
    }

    /// Takes the rows again (something changed), keeping the selected profile.
    pub fn set_entries(&mut self, entries: Vec<ProfileEntry>) {
        let selected = self.selected_entry().map(ProfileEntry::key);
        self.entries = entries;
        let query = self.query.clone();
        self.rebuild(&query);
        if let Some(key) = selected {
            self.select(&key);
        }
    }

    /// The rows as drawn: each profile's name, what its right end says, and its usage
    /// ("—" before any chat of it ran) (tests).
    pub fn rows(&self) -> Vec<(String, String, String)> {
        self.rows
            .iter()
            .map(|ix| {
                let entry = &self.entries[*ix];
                (
                    entry.name.clone(),
                    entry.end_in(self.locale),
                    entry.usage.clone().unwrap_or_else(|| "—".to_owned()),
                )
            })
            .collect()
    }

    /// The selected row's profile.
    pub fn selected_entry(&self) -> Option<&ProfileEntry> {
        self.rows.get(self.selected).map(|ix| &self.entries[*ix])
    }

    /// Selects the profile `key` (an id, or an agent's for its default), if it is listed.
    pub fn select(&mut self, key: &str) {
        if let Some(at) = self
            .rows
            .iter()
            .position(|ix| self.entries[*ix].key() == key)
        {
            self.selected = at;
        }
    }

    /// The query as typed: the name + Profile and Rename take.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// What ↵ (`secondary`: ⌘↵) does to the selected row.
    pub fn outcome(&self, secondary: bool) -> Option<ProfileOutcome> {
        let entry = self.selected_entry()?;
        match (secondary, &entry.id, &entry.account) {
            (true, Some(id), _) => Some(ProfileOutcome::Remove(id.clone())),
            (false, _, Account::SignedOut) => Some(ProfileOutcome::SignIn(entry.key())),
            _ => None,
        }
    }

    /// The selected profile's actions, as their buttons say them in English (tests).
    pub fn actions(&self) -> Vec<(String, ProfileOutcome)> {
        let Some(entry) = self.selected_entry() else {
            return Vec::new();
        };
        let key = entry.key();
        let mut out = Vec::new();
        match entry.account {
            Account::SignedIn(_) => {
                out.push(("Sign Out".to_owned(), ProfileOutcome::SignOut(key.clone())))
            }
            Account::SignedOut => {
                out.push(("Sign In".to_owned(), ProfileOutcome::SignIn(key.clone())))
            }
            Account::Checking | Account::Unknown => {}
        }
        // A switch on a usage limit passes over a paused profile.
        if entry.paused {
            out.push(("Resume".to_owned(), ProfileOutcome::Pause(key, false)));
        } else {
            out.push(("Pause".to_owned(), ProfileOutcome::Pause(key, true)));
        }
        // Every profile can be named, an agent's default one too.
        let name = self.query.trim();
        if !name.is_empty() && name != entry.name {
            out.push((
                format!("Rename to “{name}”"),
                ProfileOutcome::Rename(entry.key(), name.to_owned()),
            ));
        } else {
            // With no new name typed, renaming still has a way in that can be seen.
            out.push((
                "Rename…".to_owned(),
                ProfileOutcome::BeginRename(entry.name.clone()),
            ));
        }
        if let Some(id) = &entry.id {
            out.push(("Remove…".to_owned(), ProfileOutcome::Remove(id.clone())));
        }
        out
    }

    /// The foot's buttons: + a profile of each agent, named by the query (else "<Agent> ·
    /// <n>").
    pub fn adds(&self) -> Vec<(String, ProfileOutcome)> {
        [Agent::Claude, Agent::Codex]
            .into_iter()
            .map(|agent| {
                let name = match self.query.trim() {
                    "" => self.next_name(agent),
                    name => name.to_owned(),
                };
                (
                    format!("{} Profile", agent.label()),
                    ProfileOutcome::Add(agent, name),
                )
            })
            .collect()
    }

    /// A name for a new profile of `agent` no row has: "Claude · 2", "Claude · 3", …
    fn next_name(&self, agent: Agent) -> String {
        (2..)
            .map(|n| format!("{} · {n}", agent.label()))
            .find(|name| !self.entries.iter().any(|entry| &entry.name == name))
            .unwrap_or_default()
    }

    fn rebuild(&mut self, query: &str) {
        self.query = query.to_owned();
        // The query names a new profile or a new name: every row stays listed.
        self.rows = (0..self.entries.len()).collect();
        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
    }

    /// Asks before Remove; the answer runs it.
    fn ask_remove(&mut self, id: String, cx: &mut Context<Picker<Self>>) {
        self.removing = Some(id);
        cx.notify();
    }

    fn run(
        &mut self,
        outcome: ProfileOutcome,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) {
        // Filled in by the button that has the query (`act`).
        if matches!(outcome, ProfileOutcome::BeginRename(_)) {
            return;
        }
        if let ProfileOutcome::Remove(id) = &outcome
            && self.removing.as_deref() != Some(id.as_str())
        {
            self.ask_remove(id.clone(), cx);
            return;
        }
        self.removing = None;
        let closes = matches!(outcome, ProfileOutcome::Edit);
        if let Some(host) = self.host.clone() {
            window.defer(cx, move |window, cx| host(outcome, window, cx));
        }
        if closes {
            cx.emit(DismissEvent);
        }
    }

    fn models_of(&self, agent: Agent) -> Vec<String> {
        self.models
            .iter()
            .find(|(a, _)| *a == agent)
            .map(|(_, models)| models.clone())
            .unwrap_or_default()
    }
}

/// Runs an action of the selected profile. Rename… fills the query with the profile's name
/// and puts the cursor there, which only the picker that holds the query can do.
pub fn act(
    picker: &mut Picker<ProfilesPicker>,
    outcome: ProfileOutcome,
    window: &mut Window,
    cx: &mut Context<Picker<ProfilesPicker>>,
) {
    if let ProfileOutcome::BeginRename(name) = outcome {
        picker.set_query(name, window, cx);
        picker.focus(window, cx);
        return;
    }
    picker.delegate.run(outcome, window, cx)
}

/// What a row says of an account, in `locale`.
fn account_text(account: &Account, locale: Locale) -> String {
    match account {
        Account::Checking => tr!(locale, "Checking…").to_owned(),
        Account::SignedOut => tr!(locale, "Not signed in").to_owned(),
        Account::SignedIn(who) => who.clone(),
        Account::Unknown => tr!(locale, "Not installed").to_owned(),
    }
}

/// The words of an action's button in `locale`.
fn shown(label: &str, outcome: &ProfileOutcome, locale: Locale) -> String {
    match outcome {
        ProfileOutcome::CheckMachine(_) => tr!(locale, "Check").to_owned(),
        ProfileOutcome::SignInThere(..) => tr!(locale, "Sign In There").to_owned(),
        ProfileOutcome::AddMachine => tr!(locale, "Machine").to_owned(),
        ProfileOutcome::ForgetMachine(_) => tr!(locale, "Forget").to_owned(),
        ProfileOutcome::UpdateGlint => tr!(locale, "Update").to_owned(),
        ProfileOutcome::SignIn(_) => tr!(locale, "Sign In").to_owned(),
        ProfileOutcome::SignOut(_) => tr!(locale, "Sign Out").to_owned(),
        ProfileOutcome::Rename(_, name) => tr!(locale, "Rename to “{name}”", name = name.clone()),
        ProfileOutcome::BeginRename(_) => tr!(locale, "Rename…").to_owned(),
        ProfileOutcome::Remove(_) => tr!(locale, "Remove…").to_owned(),
        ProfileOutcome::Pause(_, true) => tr!(locale, "Pause").to_owned(),
        ProfileOutcome::Pause(_, false) => tr!(locale, "Resume").to_owned(),
        ProfileOutcome::Add(agent, _) => {
            tr!(locale, "{agent} Profile", agent = agent.label())
        }
        _ => label.to_owned(),
    }
}

/// The agent's mark, as the chat's cards draw it.
fn mark(agent: Agent, t: &glint_theme::Theme) -> AnyElement {
    let mark = match agent {
        Agent::Codex => glint_ui::AgentMark::OpenAi,
        _ => glint_ui::AgentMark::Claude,
    };
    div()
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(mark.render(px(14.), t.appearance))
        .into_any_element()
}

impl ProfilesPicker {
    /// The Machines part: a heading, then a row per machine with its state, its limit, the selected
    /// profile's account there and its buttons. Nothing without machines.
    fn render_machines(
        &self,
        t: &glint_theme::Theme,
        cx: &mut Context<Picker<Self>>,
    ) -> Option<AnyElement> {
        if self.machines.is_empty() {
            return None;
        }
        let locale = self.locale;
        let rows = self.machine_rows();
        let mut part = div()
            .debug_selector(|| "agent-profiles-machines".into())
            .flex()
            .flex_col()
            .gap(px(6.))
            .pt(px(6.))
            .child(
                div()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child(tr!(locale, "Machines")),
            );
        for (ix, (machine, (name, state, limit, account))) in
            self.machines.iter().zip(rows).enumerate()
        {
            let dot = match machine.state {
                MachineState::Online(_) => t.status.success,
                MachineState::Unreachable(_) | MachineState::VersionsDiffer(_) => t.status.error,
                MachineState::NotSetUp(_) => t.status.warning,
                _ => t.text.faint,
            };
            let buttons = self
                .machine_actions(&machine.id)
                .into_iter()
                .enumerate()
                .map(|(at, (label, outcome))| {
                    Button::new(("machine-action", ix * 8 + at))
                        .xsmall()
                        .ghost()
                        .label(shown(&label, &outcome, locale))
                        .on_click(cx.listener(move |picker, _, window, cx| {
                            picker.delegate.run(outcome.clone(), window, cx)
                        }))
                });
            let id = machine.id.clone();
            part = part.child(
                div()
                    .debug_selector(move || format!("machine-row-{id}"))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(t.font.ui_size_sm)
                    .child(div().size(px(6.)).flex_none().rounded_full().bg(dot))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .flex()
                                    .gap(px(6.))
                                    .child(div().text_color(t.text.primary).child(name))
                                    .child(
                                        div()
                                            .text_color(t.text.faint)
                                            .truncate()
                                            .child(format!("{} · {limit}", machine.target)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_color(t.text.secondary)
                                    .truncate()
                                    .child(format!("{state} · {account}")),
                            ),
                    )
                    .children(buttons),
            );
        }
        Some(part.into_any_element())
    }
}

impl PickerDelegate for ProfilesPicker {
    fn modes(&self) -> Vec<SharedString> {
        vec![tr!(self.locale, "Profiles").into()]
    }

    fn placeholder(&self) -> SharedString {
        tr!(self.locale, "Name a new profile, or a new name…").into()
    }

    fn match_count(&self) -> usize {
        self.rows.len()
    }

    fn selected_index(&self) -> usize {
        self.selected
    }

    fn set_selected_index(&mut self, ix: usize, _: &mut Window, _: &mut Context<Picker<Self>>) {
        if ix != self.selected {
            self.removing = None;
        }
        self.selected = ix;
    }

    fn update_matches(
        &mut self,
        query: &str,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        self.rebuild(query);
        Task::ready(())
    }

    fn render_match(
        &self,
        ix: usize,
        _selected: bool,
        _: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let Some(entry) = self.rows.get(ix).map(|ix| &self.entries[*ix]) else {
            return div().into_any_element();
        };
        let end = entry.end_in(self.locale);
        let signed_out = matches!(entry.account, Account::SignedOut);
        // A paused profile says so after its name.
        let name = if entry.paused {
            format!("{} · {}", entry.name, tr!(self.locale, "paused"))
        } else {
            entry.name.clone()
        };
        PickerRow::new(HighlightedLabel::new(name, Vec::new()))
            .leading(mark(entry.agent, &t))
            .detail(entry.detail_in(self.locale))
            .trailing(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .text_size(t.font.ui_size_sm)
                    .child(
                        div()
                            .text_color(t.text.faint)
                            .child(entry.usage.clone().unwrap_or_else(|| "—".to_owned())),
                    )
                    .child(
                        div()
                            .text_color(if signed_out {
                                t.status.warning
                            } else {
                                t.text.muted
                            })
                            .child(end),
                    ),
            )
            .into_any_element()
    }

    fn confirm(&mut self, secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        if let Some(outcome) = self.outcome(secondary) {
            self.run(outcome, window, cx);
        }
    }

    fn preview_scrolls_to(&self) -> Option<gpui_kit::Pixels> {
        Some(px(320.))
    }

    fn render_preview(&self, _: &mut Window, cx: &mut Context<Picker<Self>>) -> Option<AnyElement> {
        let t = glint_theme::theme(cx).clone();
        let locale = self.locale;
        let foot = div().flex().gap(px(6.)).pt(px(4.)).children(
            self.adds()
                .into_iter()
                .chain([("Machine".to_owned(), ProfileOutcome::AddMachine)])
                .enumerate()
                .map(|(ix, (label, outcome))| {
                    Button::new(("profiles-add", ix))
                        .outline()
                        .small()
                        .icon(glint_ui::IconName::Plus)
                        .label(shown(&label, &outcome, locale))
                        .on_click(cx.listener(move |picker, _, window, cx| {
                            picker.delegate.run(outcome.clone(), window, cx)
                        }))
                }),
        );
        let machines = self.render_machines(&t, cx);
        let entry = self.selected_entry().cloned()?;
        let line = |label: String, value: String| {
            div()
                .flex()
                .gap(px(8.))
                .text_size(t.font.ui_size_sm)
                .child(
                    div()
                        .w(px(72.))
                        .flex_none()
                        .text_color(t.text.faint)
                        .child(label),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(t.text.secondary)
                        .child(value),
                )
        };
        let folder = entry.folder.as_ref().map_or_else(
            || tr!(locale, "The agent's own").to_owned(),
            |folder| folder.display().to_string(),
        );
        // Remove asks first, and says the folder stays.
        let asking = entry
            .id
            .as_deref()
            .is_some_and(|id| self.removing.as_deref() == Some(id));
        let buttons: Vec<AnyElement> = if asking {
            let id = entry.id.clone().unwrap_or_default();
            vec![
                div()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.secondary)
                    .child(tr!(
                        locale,
                        "Remove {name}? Its folder stays on disk: {folder}",
                        name = &entry.name,
                        folder = folder
                    ))
                    .into_any_element(),
                Button::new("profiles-remove-yes")
                    .small()
                    .danger()
                    .label(tr!(locale, "Remove"))
                    .on_click(cx.listener(move |picker, _, window, cx| {
                        picker
                            .delegate
                            .run(ProfileOutcome::Remove(id.clone()), window, cx)
                    }))
                    .into_any_element(),
                Button::new("profiles-remove-no")
                    .outline()
                    .small()
                    .label(tr!(locale, "Cancel"))
                    .on_click(cx.listener(|picker, _, _, cx| {
                        picker.delegate.removing = None;
                        cx.notify();
                    }))
                    .into_any_element(),
            ]
        } else {
            let mut buttons: Vec<AnyElement> = self
                .actions()
                .into_iter()
                .enumerate()
                .map(|(ix, (label, outcome))| {
                    let primary = matches!(outcome, ProfileOutcome::SignIn(_));
                    let button = Button::new(("profiles-action", ix))
                        .outline()
                        .small()
                        .label(shown(&label, &outcome, locale))
                        .on_click(cx.listener(move |picker, _, window, cx| {
                            act(picker, outcome.clone(), window, cx)
                        }));
                    if primary { button.primary() } else { button }.into_any_element()
                })
                .collect();
            // The model a new chat of it starts with, picked from the agent's.
            if let Some(id) = entry.id.clone() {
                let mut choices: Vec<Option<String>> = vec![None];
                choices.extend(self.models_of(entry.agent).into_iter().map(Some));
                let name = |model: &Option<String>| {
                    model
                        .clone()
                        .unwrap_or_else(|| tr!(locale, "Default model").to_owned())
                };
                buttons.push(
                    Select::new("profiles-model")
                        .size(SelectSize::Sm)
                        .accessibility_label(tr!(locale, "Model"))
                        // A model the agent no longer lists is still the profile's.
                        .value(name(&entry.model))
                        .options(choices.iter().map(|model| SelectOption::new(name(model))))
                        .selected(choices.iter().position(|model| *model == entry.model))
                        .on_change(cx.listener(move |picker, ix: &usize, window, cx| {
                            if let Some(model) = choices.get(*ix) {
                                let outcome = ProfileOutcome::Model(id.clone(), model.clone());
                                picker.delegate.run(outcome, window, cx);
                            }
                        }))
                        .into_any_element(),
                );
            }
            buttons
        };
        Some(
            div()
                .debug_selector(|| "agent-profiles-detail".into())
                .px(px(12.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .text_color(t.text.primary)
                        .font_weight(FontWeight::MEDIUM)
                        .child(entry.name.clone()),
                )
                .child(line(
                    tr!(locale, "Account").to_owned(),
                    entry.end_in(locale),
                ))
                .child(line(
                    tr!(locale, "Model").to_owned(),
                    entry
                        .model
                        .clone()
                        .unwrap_or_else(|| tr!(locale, "Default model").to_owned()),
                ))
                .child(line(
                    tr!(locale, "Usage").to_owned(),
                    entry.usage.unwrap_or_else(|| "—".to_owned()),
                ))
                .child(line(tr!(locale, "Folder").to_owned(), folder))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .pt(px(2.))
                        .children(buttons),
                )
                .children(machines)
                .child(foot)
                .into_any_element(),
        )
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        let Some(entry) = self.selected_entry() else {
            return Vec::new();
        };
        let mut hints = Vec::new();
        if entry.account == Account::SignedOut {
            hints.push(KeyHint::new("enter", tr!(self.locale, "sign in")));
        }
        if entry.id.is_some() {
            hints.push(KeyHint::new("secondary-enter", tr!(self.locale, "remove")));
        }
        hints
    }

    fn empty_text(&self) -> SharedString {
        tr!(self.locale, "No profiles").into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: Option<&str>, agent: Agent, name: &str, account: Account) -> ProfileEntry {
        ProfileEntry {
            id: id.map(str::to_owned),
            agent,
            name: name.to_owned(),
            folder: id.map(|id| PathBuf::from(format!("/p/{id}"))),
            model: None,
            account,
            usage: None,
            paused: false,
        }
    }

    /// The rows say each account, ↵ signs a signed-out one in, ⌘↵ removes an added one
    /// and a default profile cannot be removed.
    #[test]
    fn rows_and_what_enter_does() {
        let mut picker = ProfilesPicker::new(
            None,
            vec![
                entry(
                    None,
                    Agent::Claude,
                    "Claude Code",
                    Account::SignedIn("me@home.dev · max".into()),
                ),
                entry(
                    Some("work"),
                    Agent::Claude,
                    "Claude · work",
                    Account::SignedOut,
                ),
            ],
        );
        assert_eq!(
            picker.rows(),
            [
                (
                    "Claude Code".to_owned(),
                    "me@home.dev · max".to_owned(),
                    "—".to_owned()
                ),
                (
                    "Claude · work".to_owned(),
                    "Not signed in".to_owned(),
                    "—".to_owned()
                ),
            ]
        );
        assert_eq!(picker.outcome(false), None);
        assert_eq!(picker.outcome(true), None, "a default profile stays");
        let labels: Vec<String> = picker.actions().into_iter().map(|(l, _)| l).collect();
        assert_eq!(labels, ["Sign Out", "Pause", "Rename…"]);
        picker.select("work");
        assert_eq!(
            picker.outcome(false),
            Some(ProfileOutcome::SignIn("work".into()))
        );
        assert_eq!(
            picker.outcome(true),
            Some(ProfileOutcome::Remove("work".into()))
        );
        let labels: Vec<String> = picker.actions().into_iter().map(|(l, _)| l).collect();
        assert_eq!(labels, ["Sign In", "Pause", "Rename…", "Remove…"]);
        assert_eq!(
            picker.actions()[2].1,
            ProfileOutcome::BeginRename("Claude · work".into())
        );
        picker.rebuild("Claude · office");
        let labels: Vec<String> = picker.actions().into_iter().map(|(l, _)| l).collect();
        assert_eq!(
            labels,
            ["Sign In", "Pause", "Rename to “Claude · office”", "Remove…"]
        );
        assert_eq!(
            picker.adds()[1].1,
            ProfileOutcome::Add(Agent::Codex, "Claude · office".into())
        );
        picker.rebuild("");
        assert_eq!(
            picker.adds()[0].1,
            ProfileOutcome::Add(Agent::Claude, "Claude · 2".into())
        );
    }
}
