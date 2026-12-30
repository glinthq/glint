//! The MCP dialogs: **Add Server…** (Local, Remote and Paste JSON tabs, with a "Keep in the
//! keychain" tick per secret value), **Import…** (what other apps have, each with a tick) and **Use
//! a Token…** (a header and a masked token); a connector's install form and the review of a server
//! from the MCP Registry, which says exactly what would run before anything is written.
//!
//! The dialog only gathers what the person typed and ticked; the workspace writes the
//! settings and the keychain (`workspace/mcp.rs`). What is typed is never logged.

use glint_kit::button::Button;
use std::collections::{BTreeMap, BTreeSet};

use glint_agent::mcp::registry::{Choice, Field, Install, Plan, RegistryServer, Runner};
use glint_extensions::glint::manifest::{McpSetting, McpToken};

use glint_kit::checkbox::Checkbox;
use glint_kit::field::{FieldDescription, FieldLabel, FieldLegend, FieldLegendVariant, FieldSet};
use glint_kit::input::Input;
use glint_kit::radio_group::{RadioGroup, RadioGroupItem};
use glint_kit::textarea::Textarea;
use glint_l10n::{Locale, tr};
use glint_settings::import::mcp::{self as import, FoundServer, SecretPlace};
use glint_settings::settings::{McpServerSettings, McpSignIn, McpTransport};
use glint_ui::DialogCard;
use gpui_kit::base::input::{self as kit_input, InputEvent, InputState, TextareaState};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Subscription,
    Window, div, prelude::FluentBuilder as _, px,
};

/// Width of the card (the git prompt's, a little wider for the lists).
const WIDTH: f32 = 480.;

/// What a dialog's servers carry to the workspace: the name, the entry as typed, and the
/// places whose values go to the keychain (`None`: as the secret rules tick them).
pub type NewServer = (String, McpServerSettings, Option<Vec<SecretPlace>>);

/// Add Server's tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddTab {
    /// A local command.
    Local,
    /// A remote URL.
    Remote,
    /// Pasted JSON.
    Paste,
}

/// Which dialog.
#[derive(Clone, Debug, PartialEq)]
pub enum McpDialogMode {
    /// Add Server…, on a tab.
    Add(AddTab),
    /// Import…: what the other apps have.
    Import(Vec<FoundServer>),
    /// Use a Token… for one of the person's servers.
    UseToken {
        /// The server's name in `glint.mcp.servers`.
        server: String,
    },
    /// A connector's install form: its settings, before it is installed.
    Connector {
        /// The extension's id.
        id: String,
        /// Its name, for the title.
        name: String,
        /// What it asks for.
        settings: Vec<McpSetting>,
    },
    /// The review of a server of the MCP Registry, before it is installed.
    Registry {
        /// The server.
        server: Box<RegistryServer>,
        /// The name it gets in Glint.
        name: String,
        /// What it needs that this computer does not have ("Needs Docker"), when known.
        missing: Option<String>,
    },
}

impl McpDialogMode {
    /// Add Server… on its first tab.
    pub fn add() -> Self {
        McpDialogMode::Add(AddTab::Local)
    }
}

/// The dialog is done.
#[derive(Clone, Debug, PartialEq)]
pub enum McpDialogEvent {
    /// Add or Import: these servers go into the settings.
    Add(Vec<NewServer>),
    /// Use a Token: the token goes to the keychain, the header into the entry.
    Token {
        /// The server's name.
        server: String,
        /// The header that carries it.
        header: String,
        /// The token.
        token: String,
    },
    /// A connector's form: install it, with these values.
    Connector {
        /// The extension's id.
        id: String,
        /// The values typed, by setting id (empty ones left out).
        values: BTreeMap<String, String>,
        /// The secret settings whose values go to the keychain.
        kept: BTreeSet<String>,
    },
    /// The review's Install: keep the secrets, then write the entry `name`.
    Registry {
        /// The name in Glint.
        name: String,
        /// What is written.
        install: Box<Install>,
    },
    /// Cancelled.
    Cancelled,
}

/// The kind of dialog, with its own state.
enum Body {
    Add {
        tab: AddTab,
        name: Entity<InputState>,
        command: Entity<InputState>,
        args: Entity<InputState>,
        env: Entity<TextareaState>,
        url: Entity<InputState>,
        /// Remote: a token rather than the agent's OAuth.
        token_sign_in: bool,
        header: Entity<InputState>,
        token: Entity<InputState>,
        paste: Entity<TextareaState>,
    },
    Import {
        found: Vec<FoundServer>,
        ticked: BTreeSet<String>,
    },
    Token {
        server: String,
        /// What the title calls the server: the connector's name for a connector's.
        title: String,
        header: Entity<InputState>,
        token: Entity<InputState>,
        /// What the connector that gives the server says of its token.
        connector: Option<McpToken>,
    },
    Connector {
        id: String,
        name: String,
        fields: Vec<(McpSetting, Entity<InputState>)>,
        /// Secret settings the person unticked: their values stay in settings.json.
        unkept: BTreeSet<String>,
    },
    Registry {
        server: Box<RegistryServer>,
        name: String,
        /// Its package rather than its remote ("Run it locally instead").
        local: bool,
        plan: Plan,
        /// A field typed in, by key; one with choices has none.
        inputs: RegistryInputs,
        /// What a field with choices holds, by key.
        picked: BTreeMap<String, String>,
        /// What the plan shown needs that this computer does not have ("Needs Docker").
        missing: Option<String>,
        /// The programs known to be missing here ("npx"), for either plan.
        absent: BTreeSet<String>,
    },
}

/// One of the MCP dialogs. See the [module docs](self).
pub struct McpDialog {
    body: Body,
    /// Secret values the person unticked, by server and place.
    unticked: BTreeSet<(String, SecretPlace)>,
    /// What is wrong, under the fields.
    error: Option<String>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<McpDialogEvent> for McpDialog {}

impl Focusable for McpDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl McpDialog {
    /// A dialog of `mode`.
    pub fn new(mode: McpDialogMode, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let token_placeholder = tr!(glint_ui::locale(cx), "Token");
        let mut subscriptions = Vec::new();
        let mut line = |placeholder: &str,
                        value: &str,
                        masked: bool,
                        window: &mut Window,
                        cx: &mut Context<Self>| {
            let state = cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(masked)
                    .placeholder(placeholder.to_owned())
            });
            if !value.is_empty() {
                state.update(cx, |state, cx| {
                    state.set_value(value.to_owned(), window, cx)
                });
            }
            subscriptions.push(cx.subscribe_in(
                &state,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::PressEnter { .. } => this.submit(cx),
                    InputEvent::Change => {
                        this.error = None;
                        cx.notify();
                    }
                    _ => {}
                },
            ));
            state
        };
        let body = match mode {
            McpDialogMode::Add(tab) => {
                let name = line("github", "", false, window, cx);
                let command = line("npx", "", false, window, cx);
                let args = line(
                    "-y @modelcontextprotocol/server-github",
                    "",
                    false,
                    window,
                    cx,
                );
                let url = line("https://mcp.example.com/mcp", "", false, window, cx);
                let header = line("Authorization", "Authorization", false, window, cx);
                let token = line(token_placeholder, "", true, window, cx);
                let area = |placeholder: &str, window: &mut Window, cx: &mut Context<Self>| {
                    cx.new(|cx| {
                        TextareaState::new(window, cx)
                            .auto_grow(3, 8)
                            .placeholder(placeholder.to_owned())
                    })
                };
                let env = area("GITHUB_TOKEN=ghp_…", window, cx);
                let paste = area("{\"mcpServers\": {…}}", window, cx);
                for state in [&env, &paste] {
                    subscriptions.push(cx.subscribe_in(
                        state,
                        window,
                        |this, _, event: &InputEvent, _, cx| {
                            if let InputEvent::Change = event {
                                this.error = None;
                                cx.notify();
                            }
                        },
                    ));
                }
                Body::Add {
                    tab,
                    name,
                    command,
                    args,
                    env,
                    url,
                    token_sign_in: false,
                    header,
                    token,
                    paste,
                }
            }
            McpDialogMode::Import(found) => {
                let ticked = found
                    .iter()
                    .filter(|found| found.ticked())
                    .map(|found| found.name.clone())
                    .collect();
                Body::Import { found, ticked }
            }
            McpDialogMode::UseToken { server } => {
                // A connector's server: its header, and what the vendor calls the token.
                let of = crate::connectors::connector_of(&server, cx);
                // The title names a connector's server by the connector's name ("GitHub").
                let title = of.as_ref().map_or_else(
                    || server.clone(),
                    |(installed, _)| installed.manifest.name.clone(),
                );
                let connector =
                    of.and_then(|(_, server)| server.sign_in.and_then(|sign_in| sign_in.token));
                let (header, placeholder) = match &connector {
                    Some(token) => (token.header.clone(), token.label.clone()),
                    None => ("Authorization".to_owned(), token_placeholder.to_owned()),
                };
                Body::Token {
                    server,
                    title,
                    header: line("Authorization", &header, false, window, cx),
                    token: line(&placeholder, "", true, window, cx),
                    connector,
                }
            }
            McpDialogMode::Registry {
                server,
                name,
                missing,
            } => {
                let plan = server
                    .plan(Choice::Offered)
                    .unwrap_or_else(|_| empty_plan());
                let (inputs, picked) =
                    registry_inputs(&plan, &BTreeMap::new(), &mut line, window, cx);
                // What the opener said is missing stands for the offered plan's program.
                let absent = match (&missing, plan.runner.program()) {
                    (Some(_), Some(program)) => BTreeSet::from([program.to_owned()]),
                    _ => BTreeSet::new(),
                };
                Body::Registry {
                    server,
                    name,
                    local: false,
                    plan,
                    inputs,
                    picked,
                    missing,
                    absent,
                }
            }
            McpDialogMode::Connector { id, name, settings } => {
                let fields = settings
                    .into_iter()
                    .map(|setting| {
                        let default = setting.default.clone().unwrap_or_default();
                        // The label is over the field: no placeholder to repeat it.
                        let state = line("", &default, setting.secret, window, cx);
                        (setting, state)
                    })
                    .collect();
                Body::Connector {
                    id,
                    name,
                    fields,
                    unkept: BTreeSet::new(),
                }
            }
        };
        Self {
            body,
            unticked: BTreeSet::new(),
            error: None,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    /// Puts the keyboard in the first field.
    pub fn take_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.body {
            Body::Add {
                tab, name, paste, ..
            } => match tab {
                AddTab::Paste => paste.update(cx, |input, cx| input.focus(window, cx)),
                _ => name.update(cx, |input, cx| input.focus(window, cx)),
            },
            Body::Token { token, .. } => token.update(cx, |input, cx| input.focus(window, cx)),
            Body::Connector { fields, .. } => match fields.first() {
                Some((_, input)) => input.update(cx, |input, cx| input.focus(window, cx)),
                None => window.focus(&self.focus, cx),
            },
            Body::Registry { inputs, .. } => {
                match inputs.iter().find_map(|(_, input)| input.as_ref()) {
                    Some(input) => input.update(cx, |input, cx| input.focus(window, cx)),
                    None => window.focus(&self.focus, cx),
                }
            }
            Body::Import { .. } => window.focus(&self.focus, cx),
        }
    }

    /// Shows another Add tab.
    pub fn set_tab(&mut self, to: AddTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Body::Add { tab, .. } = &mut self.body {
            *tab = to;
            self.error = None;
            self.take_focus(window, cx);
            cx.notify();
        }
    }

    /// Remote: a token instead of the agent's OAuth.
    pub fn set_token_sign_in(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Body::Add { token_sign_in, .. } = &mut self.body {
            *token_sign_in = on;
            cx.notify();
        }
    }

    /// Types `text` into a field, by its name: `name`, `command`, `args`, `env`, `url`,
    /// `header`, `token`, `paste` (what typing or a paste does).
    pub fn set_text(
        &mut self,
        field: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = text.to_owned();
        match (&self.body, field) {
            (Body::Add { env, .. }, "env") | (Body::Add { paste: env, .. }, "paste") => {
                env.update(cx, |state, cx| state.set_value(text, window, cx))
            }
            (Body::Add { name: state, .. }, "name")
            | (Body::Add { command: state, .. }, "command")
            | (Body::Add { args: state, .. }, "args")
            | (Body::Add { url: state, .. }, "url")
            | (Body::Add { header: state, .. }, "header")
            | (Body::Add { token: state, .. }, "token")
            | (Body::Token { header: state, .. }, "header")
            | (Body::Token { token: state, .. }, "token") => {
                state.update(cx, |state, cx| state.set_value(text, window, cx))
            }
            (Body::Connector { fields, .. }, field) => {
                if let Some((_, state)) = fields.iter().find(|(setting, _)| setting.id == field) {
                    state.update(cx, |state, cx| state.set_value(text, window, cx))
                }
            }
            (Body::Registry { inputs, .. }, field) => {
                let input = inputs.iter().find(|(f, _)| f.key == field);
                match input.map(|(_, input)| input.clone()) {
                    Some(Some(state)) => {
                        state.update(cx, |state, cx| state.set_value(text, window, cx))
                    }
                    Some(None) => {
                        if let Body::Registry { picked, .. } = &mut self.body {
                            picked.insert(field.to_owned(), text);
                        }
                    }
                    None => {}
                }
            }
            _ => {}
        }
        self.error = None;
        cx.notify();
    }

    /// Ticks or unticks the server `name` in Import.
    pub fn set_imported(&mut self, name: &str, on: bool, cx: &mut Context<Self>) {
        if let Body::Import { ticked, .. } = &mut self.body {
            if on {
                ticked.insert(name.to_owned());
            } else {
                ticked.remove(name);
            }
            cx.notify();
        }
    }

    /// Ticks or unticks "Keep in the keychain" for a secret value of server `name`.
    pub fn set_kept(&mut self, name: &str, place: SecretPlace, on: bool, cx: &mut Context<Self>) {
        let key = (name.to_owned(), place);
        if on {
            self.unticked.remove(&key);
        } else {
            self.unticked.insert(key);
        }
        cx.notify();
    }

    /// Ticks or unticks "Keep … in the keychain" for a connector's secret setting `id`.
    pub fn set_setting_kept(&mut self, id: &str, on: bool, cx: &mut Context<Self>) {
        if let Body::Connector { unkept, .. } = &mut self.body {
            if on {
                unkept.remove(id);
            } else {
                unkept.insert(id.to_owned());
            }
            cx.notify();
        }
    }

    /// The review of a registry server: its package rather than its remote, or back
    /// ("Run it locally instead"). What was typed in a field of the same key stays.
    pub fn set_registry_local(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let values = self.registry_values(cx);
        let Body::Registry { server, local, .. } = &self.body else {
            return;
        };
        if *local == on {
            return;
        }
        let choice = if on { Choice::Local } else { Choice::Offered };
        let Ok(plan) = server.plan(choice) else {
            return;
        };
        let mut subscriptions = Vec::new();
        let mut line = |placeholder: &str,
                        value: &str,
                        masked: bool,
                        window: &mut Window,
                        cx: &mut Context<Self>| {
            let state = cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(masked)
                    .placeholder(placeholder.to_owned())
            });
            if !value.is_empty() {
                state.update(cx, |state, cx| {
                    state.set_value(value.to_owned(), window, cx)
                });
            }
            subscriptions.push(cx.subscribe_in(
                &state,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::PressEnter { .. } => this.submit(cx),
                    InputEvent::Change => {
                        this.error = None;
                        cx.notify();
                    }
                    _ => {}
                },
            ));
            state
        };
        let (new_inputs, new_picked) = registry_inputs(&plan, &values, &mut line, window, cx);
        self._subscriptions.extend(subscriptions);
        if let Body::Registry {
            local,
            plan: shown,
            inputs,
            picked,
            missing,
            absent,
            ..
        } = &mut self.body
        {
            *missing = plan
                .runner
                .program()
                .filter(|program| absent.contains(*program))
                .and(plan.runner.needs())
                .map(str::to_owned);
            *local = on;
            *shown = plan;
            *inputs = new_inputs;
            *picked = new_picked;
        }
        self.error = None;
        cx.notify();
    }

    /// What the review's fields hold, by key, empty ones left out.
    fn registry_values(&self, cx: &App) -> BTreeMap<String, String> {
        let Body::Registry { inputs, picked, .. } = &self.body else {
            return BTreeMap::new();
        };
        inputs
            .iter()
            .filter_map(|(field, input)| {
                let value = match input {
                    Some(input) => input.read(cx).value().trim().to_owned(),
                    None => picked.get(&field.key).cloned().unwrap_or_default(),
                };
                (!value.is_empty()).then(|| (field.key.clone(), value))
            })
            .collect()
    }

    /// Whether it is the review of a registry server (`glint.mcp.installFromRegistry`).
    pub fn is_registry_review(&self) -> bool {
        matches!(self.body, Body::Registry { .. })
    }

    /// `program` ("npx", "uvx", "docker") is not on this computer: the review says what
    /// it needs whenever the plan shown runs it, the package's too after "Run it locally
    /// instead".
    pub fn set_registry_absent(&mut self, program: &str, cx: &mut Context<Self>) {
        if let Body::Registry {
            absent,
            plan,
            missing,
            ..
        } = &mut self.body
        {
            absent.insert(program.to_owned());
            if plan.runner.program() == Some(program) {
                *missing = plan.runner.needs().map(str::to_owned);
            }
            cx.notify();
        }
    }

    /// The labels of a connector's required settings still empty: Install waits for them.
    pub fn missing(&self, cx: &App) -> Vec<String> {
        match &self.body {
            Body::Registry { plan, .. } => plan.missing(&self.registry_values(cx)),
            Body::Connector { fields, .. } => fields
                .iter()
                .filter(|(setting, input)| {
                    setting.required && input.read(cx).value().trim().is_empty()
                })
                .map(|(setting, _)| setting.label.clone())
                .collect(),
            _ => Vec::new(),
        }
    }

    /// What is wrong, as shown under the fields.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The servers the dialog would add now, or what is wrong.
    pub fn servers(&self, cx: &App) -> anyhow::Result<Vec<(String, McpServerSettings)>> {
        let locale = glint_ui::locale(cx);
        match &self.body {
            Body::Add {
                tab,
                name,
                command,
                args,
                env,
                url,
                token_sign_in,
                header,
                token,
                paste,
            } => {
                let value = |state: &Entity<InputState>| state.read(cx).value().trim().to_owned();
                if *tab == AddTab::Paste {
                    let text = paste.read(cx).value().to_string();
                    if text.trim().is_empty() {
                        return Err(anyhow::Error::msg(tr!(locale, "Paste a server's JSON")));
                    }
                    let found = import::paste(&text)?;
                    if found.is_empty() {
                        return Err(anyhow::Error::msg(tr!(
                            locale,
                            "Glint found no server in this JSON"
                        )));
                    }
                    return Ok(found);
                }
                let name = value(name);
                if name.is_empty() {
                    return Err(anyhow::Error::msg(tr!(locale, "The server needs a name")));
                }
                let mut entry = McpServerSettings::default();
                if *tab == AddTab::Local {
                    let program = value(command);
                    if program.is_empty() {
                        return Err(anyhow::Error::msg(tr!(
                            locale,
                            "A local server needs a command"
                        )));
                    }
                    entry.command = Some(program);
                    entry.args = split_args(&value(args));
                    for line in env.read(cx).value().lines() {
                        let line = line.trim();
                        if line.is_empty() || line.starts_with('#') {
                            continue;
                        }
                        let Some((key, val)) = line.split_once('=') else {
                            return Err(anyhow::Error::msg(tr!(
                                locale,
                                "“{line}” is not NAME=value",
                                line = line
                            )));
                        };
                        entry
                            .env
                            .insert(key.trim().to_owned(), val.trim().to_owned());
                    }
                } else {
                    let address = value(url);
                    if !(address.starts_with("https://") || address.starts_with("http://")) {
                        return Err(anyhow::Error::msg(tr!(
                            locale,
                            "A remote server needs an http:// or https:// URL"
                        )));
                    }
                    entry.transport = Some(McpTransport::Http);
                    entry.url = Some(address);
                    if *token_sign_in {
                        let header = match value(header) {
                            h if h.is_empty() => "Authorization".to_owned(),
                            h => h,
                        };
                        let secret = token.read(cx).value().trim().to_owned();
                        if secret.is_empty() {
                            return Err(anyhow::Error::msg(tr!(
                                locale,
                                "Type the token, or choose the agent's sign-in"
                            )));
                        }
                        let secret = if header.eq_ignore_ascii_case("authorization") {
                            format!("Bearer {secret}")
                        } else {
                            secret
                        };
                        entry.headers.insert(header, secret);
                        entry.sign_in = Some(McpSignIn::Token);
                    } else {
                        entry.sign_in = Some(McpSignIn::Oauth);
                    }
                }
                if let Some(problem) = entry.problem() {
                    return Err(problem.into());
                }
                Ok(vec![(name, entry)])
            }
            Body::Import { found, ticked } => Ok(found
                .iter()
                .filter(|found| ticked.contains(&found.name))
                .map(|found| (found.name.clone(), found.entry.clone()))
                .collect()),
            Body::Token { .. } | Body::Connector { .. } | Body::Registry { .. } => Ok(Vec::new()),
        }
    }

    /// The secret values of `entry` with their ticks: (place, ticked, movable).
    fn secrets_of(&self, name: &str, entry: &McpServerSettings) -> Vec<(SecretPlace, bool, bool)> {
        import::secret_values(entry)
            .into_iter()
            .map(|value| {
                let ticked = value.ticked
                    && value.movable
                    && !self
                        .unticked
                        .contains(&(name.to_owned(), value.place.clone()));
                (value.place, ticked, value.movable)
            })
            .collect()
    }

    /// Add, Import or Save: checks what was typed, then hands it to the workspace.
    pub fn submit(&mut self, cx: &mut Context<Self>) {
        let locale = glint_ui::locale(cx);
        if let Body::Registry { name, plan, .. } = &self.body {
            match plan.entry(name, &self.registry_values(cx)) {
                Ok(install) => cx.emit(McpDialogEvent::Registry {
                    name: name.clone(),
                    install: Box::new(install),
                }),
                Err(label) => {
                    self.error = Some(tr!(locale, "Fill in {what}", what = label));
                    cx.notify();
                }
            }
            return;
        }
        if let Body::Connector {
            id, fields, unkept, ..
        } = &self.body
        {
            let missing = self.missing(cx);
            if let Some(first) = missing.first() {
                self.error = Some(tr!(locale, "Fill in {what}", what = first));
                cx.notify();
                return;
            }
            let values: BTreeMap<String, String> = fields
                .iter()
                .map(|(setting, input)| {
                    (setting.id.clone(), input.read(cx).value().trim().to_owned())
                })
                .filter(|(_, value)| !value.is_empty())
                .collect();
            let kept = fields
                .iter()
                .filter(|(setting, _)| setting.secret && !unkept.contains(&setting.id))
                .map(|(setting, _)| setting.id.clone())
                .collect();
            cx.emit(McpDialogEvent::Connector {
                id: id.clone(),
                values,
                kept,
            });
            return;
        }
        if let Body::Token {
            server,
            header,
            token,
            ..
        } = &self.body
        {
            let header = match header.read(cx).value().trim() {
                "" => "Authorization".to_owned(),
                h => h.to_owned(),
            };
            let token = token.read(cx).value().trim().to_owned();
            if token.is_empty() {
                self.error = Some(tr!(locale, "Type the token").to_owned());
                cx.notify();
                return;
            }
            cx.emit(McpDialogEvent::Token {
                server: server.clone(),
                header,
                token,
            });
            return;
        }
        // Add never replaces one of yours; Import says "Replaces yours" and leaves such a
        // server unticked until the person ticks it.
        let taken = glint_base::config::settings(cx).glint.mcp_servers.clone();
        let servers = self.servers(cx).and_then(|servers| {
            match servers
                .iter()
                .find(|(name, _)| matches!(self.body, Body::Add { .. }) && taken.contains_key(name))
            {
                Some((name, _)) => Err(anyhow::Error::msg(tr!(
                    locale,
                    "You already have a server named {name}. Choose another name.",
                    name = name
                ))),
                None => Ok(servers),
            }
        });
        match servers {
            Ok(servers) if servers.is_empty() => {
                self.error = Some(tr!(locale, "Tick a server to import").to_owned());
                cx.notify();
            }
            Ok(servers) => {
                let out = servers
                    .into_iter()
                    .map(|(name, entry)| {
                        let ticked = self
                            .secrets_of(&name, &entry)
                            .into_iter()
                            .filter(|(_, ticked, _)| *ticked)
                            .map(|(place, _, _)| place)
                            .collect();
                        (name, entry, Some(ticked))
                    })
                    .collect();
                cx.emit(McpDialogEvent::Add(out));
            }
            Err(error) => {
                self.error = Some(error.to_string());
                cx.notify();
            }
        }
    }

    /// Cancel or esc.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        cx.emit(McpDialogEvent::Cancelled);
    }
}

/// Arguments as a shell splits them: spaces apart, quotes kept together.
pub fn split_args(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut any = false;
    for c in text.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => current.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                any = true;
            }
            (None, c) if c.is_whitespace() => {
                if any || !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                    any = false;
                }
            }
            (None, c) => current.push(c),
        }
    }
    if any || !current.is_empty() {
        out.push(current);
    }
    out
}

/// A secret's place in words: `GITHUB_TOKEN`, `Authorization header`, …
fn place_label(place: &SecretPlace, entry: &McpServerSettings, locale: Locale) -> String {
    match place {
        SecretPlace::Env(name) => name.clone(),
        SecretPlace::Header(name) => tr!(locale, "{name} header", name = name),
        SecretPlace::UrlPassword => tr!(locale, "The URL's password").to_owned(),
        SecretPlace::UrlQuery(name) => tr!(locale, "{name} in the URL", name = name),
        SecretPlace::Arg(index) => {
            let arg = entry.args.get(*index).map(String::as_str).unwrap_or("");
            match arg.split_once('=') {
                Some((flag, _)) if flag.starts_with("--") => flag.to_owned(),
                _ => index
                    .checked_sub(1)
                    .and_then(|before| entry.args.get(before))
                    .cloned()
                    .unwrap_or_else(|| tr!(locale, "Argument {n}", n = index + 1)),
            }
        }
    }
}

impl McpDialog {
    fn title(&self, locale: Locale) -> String {
        match &self.body {
            Body::Add { .. } => tr!(locale, "Add MCP Server").to_owned(),
            Body::Import { .. } => tr!(locale, "Import MCP Servers").to_owned(),
            Body::Token { title, .. } => tr!(locale, "Use a Token for {server}", server = title),
            Body::Connector { name, .. } => tr!(locale, "Install {name}", name = name),
            Body::Registry { server, .. } => {
                tr!(locale, "Install {name}", name = server.display_name())
            }
        }
    }

    fn field(label: FieldLabel, control: impl IntoElement, note: Option<&str>) -> AnyElement {
        let field = glint_kit::field::Field::new().label(label).child(control);
        match note {
            Some(note) => field
                .description(FieldDescription::new().child(note.to_owned()))
                .into_any_element(),
            None => field.into_any_element(),
        }
    }

    /// A line to type in, under its label: a click on the label goes to it.
    fn line(label: &str, state: &Entity<InputState>, note: Option<&str>, cx: &App) -> AnyElement {
        let label = FieldLabel::new()
            .names(&state.focus_handle(cx))
            .child(label.to_owned());
        Self::field(label, Input::new(state), note)
    }

    /// The same, of many lines.
    fn lines(
        label: &str,
        state: &Entity<TextareaState>,
        note: Option<&str>,
        cx: &App,
    ) -> AnyElement {
        let label = FieldLabel::new()
            .names(&state.focus_handle(cx))
            .child(label.to_owned());
        Self::field(label, Textarea::new(state), note)
    }

    /// The "Keep in the keychain" ticks of each server's secret values.
    fn render_secrets(&self, t: &glint_theme::Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let locale = glint_ui::locale(cx);
        let servers = self.servers(cx).ok()?;
        let mut rows: Vec<AnyElement> = Vec::new();
        let several = servers.len() > 1;
        for (ix, (name, entry)) in servers.iter().enumerate() {
            for (jx, (place, ticked, movable)) in
                self.secrets_of(name, entry).into_iter().enumerate()
            {
                let what = place_label(&place, entry, locale);
                let what = if several {
                    format!("{name}: {what}")
                } else {
                    what
                };
                if !movable {
                    rows.push(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .text_size(t.font.ui_size_sm)
                            .child(div().text_color(t.text.secondary).child(what))
                            .child(div().text_color(t.status.warning).child(tr!(
                                locale,
                                "Visible to other programs on this computer. Use an environment variable if the server takes one."
                            )))
                            .into_any_element(),
                    );
                    continue;
                }
                let server = name.clone();
                rows.push(
                    Checkbox::new(("mcp-keep", ix * 100 + jx))
                        .label(tr!(locale, "Keep {what} in the keychain", what = what))
                        .checked(ticked)
                        .on_change(cx.listener(move |this, on: &bool, _, cx| {
                            this.set_kept(&server, place.clone(), *on, cx)
                        }))
                        .into_any_element(),
                );
            }
        }
        (!rows.is_empty()).then(|| {
            div()
                .id("mcp-secrets")
                .debug_selector(|| "mcp-secrets".into())
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(FieldLabel::new().child(tr!(locale, "Secrets")))
                .children(rows)
                .into_any_element()
        })
    }

    fn render_body(&self, t: &glint_theme::Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let locale = glint_ui::locale(cx);
        let mut out: Vec<AnyElement> = Vec::new();
        match &self.body {
            Body::Add {
                tab,
                name,
                command,
                args,
                env,
                url,
                token_sign_in,
                header,
                token,
                paste,
            } => {
                let tab_button = |id: &'static str, label: &'static str, to: AddTab| {
                    Button::new(id)
                        .small()
                        .ghost()
                        .label(label)
                        .open(*tab == to)
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.set_tab(to, window, cx)),
                        )
                };
                out.push(
                    div()
                        .flex()
                        .gap(px(4.))
                        .child(tab_button(
                            "mcp-tab-local",
                            tr!(locale, "Local"),
                            AddTab::Local,
                        ))
                        .child(tab_button(
                            "mcp-tab-remote",
                            tr!(locale, "Remote"),
                            AddTab::Remote,
                        ))
                        .child(tab_button(
                            "mcp-tab-paste",
                            tr!(locale, "Paste JSON"),
                            AddTab::Paste,
                        ))
                        .into_any_element(),
                );
                match tab {
                    AddTab::Local => {
                        out.push(Self::line(tr!(locale, "Name"), name, None, cx));
                        out.push(Self::line(
                            tr!(locale, "Command"),
                            command,
                            Some(tr!(
                                locale,
                                "A path, or a program on PATH: npx, uvx, docker"
                            )),
                            cx,
                        ));
                        out.push(Self::line(tr!(locale, "Arguments"), args, None, cx));
                        out.push(Self::lines(
                            tr!(locale, "Environment variables"),
                            env,
                            Some(tr!(locale, "One NAME=value a line")),
                            cx,
                        ));
                    }
                    AddTab::Remote => {
                        out.push(Self::line(tr!(locale, "Name"), name, None, cx));
                        out.push(Self::line("URL", url, None, cx));
                        let on = *token_sign_in;
                        out.push(
                            FieldSet::new()
                                .legend(
                                    FieldLegend::new()
                                        .variant(FieldLegendVariant::Label)
                                        .child(tr!(locale, "Sign-in")),
                                )
                                .choices(
                                    RadioGroup::new("mcp-sign-in")
                                        .child(
                                            RadioGroupItem::new("mcp-sign-in-oauth")
                                                .label(tr!(locale, "The agent signs in (OAuth)"))
                                                .checked(!on)
                                                .on_change(cx.listener(|this, _: &bool, _, cx| {
                                                    this.set_token_sign_in(false, cx)
                                                })),
                                        )
                                        .child(
                                            RadioGroupItem::new("mcp-sign-in-token")
                                                .label(tr!(locale, "A token"))
                                                .checked(on)
                                                .on_change(cx.listener(|this, _: &bool, _, cx| {
                                                    this.set_token_sign_in(true, cx)
                                                })),
                                        ),
                                )
                                .into_any_element(),
                        );
                        if on {
                            out.push(Self::line(tr!(locale, "Header"), header, None, cx));
                            out.push(Self::line(
                                tr!(locale, "Token"),
                                token,
                                Some(tr!(locale, "Sent as “Bearer <token>” in Authorization")),
                                cx,
                            ));
                        }
                    }
                    AddTab::Paste => {
                        out.push(Self::lines("JSON",
                            paste,
                            Some(&tr!(
                                locale,
                                "{claude} from Claude Code, Claude Desktop or Cursor, VS Code's {vscode}, or one server",
                                claude = "{\"mcpServers\": {…}}",
                                vscode = "{\"servers\": {…}}",
                            )), cx));
                        if let Ok(found) = self.servers(cx) {
                            let names: Vec<String> =
                                found.into_iter().map(|(name, _)| name).collect();
                            out.push(
                                div()
                                    .id("mcp-paste-found")
                                    .debug_selector(|| "mcp-paste-found".into())
                                    .text_size(t.font.ui_size_sm)
                                    .text_color(t.text.secondary)
                                    .child(tr!(locale, "Found: {names}", names = names.join(", ")))
                                    .into_any_element(),
                            );
                        }
                    }
                }
                out.extend(self.render_secrets(t, cx));
            }
            Body::Import { found, ticked } => {
                if found.is_empty() {
                    out.push(
                        div()
                            .text_size(t.font.ui_size)
                            .text_color(t.text.muted)
                            .child(tr!(
                                locale,
                                "Glint found no MCP servers in Claude Code, Claude Desktop, Cursor, Codex or VS Code."
                            ))
                            .into_any_element(),
                    );
                }
                for (ix, server) in found.iter().enumerate() {
                    let name = server.name.clone();
                    let mut note = tr!(locale, "From {source}", source = server.source.name());
                    if server.replaces_yours {
                        note.push_str(" · ");
                        note.push_str(tr!(locale, "Replaces yours"));
                    }
                    let what = server
                        .entry
                        .url
                        .clone()
                        .or_else(|| {
                            server.entry.command.clone().map(|command| {
                                std::iter::once(command)
                                    .chain(server.entry.args.iter().cloned())
                                    .collect::<Vec<_>>()
                                    .join(" ")
                            })
                        })
                        .unwrap_or_default();
                    out.push(
                        div()
                            .id(("mcp-import-row", ix))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                Checkbox::new(("mcp-import", ix))
                                    .label(server.name.clone())
                                    .checked(ticked.contains(&server.name))
                                    .on_change(cx.listener(move |this, on: &bool, _, cx| {
                                        this.set_imported(&name, *on, cx)
                                    })),
                            )
                            .child(
                                div()
                                    .pl(px(24.))
                                    .min_w_0()
                                    .truncate()
                                    .text_size(t.font.ui_size_sm)
                                    .text_color(if server.replaces_yours {
                                        t.status.warning
                                    } else {
                                        t.text.muted
                                    })
                                    .child(format!("{note} · {what}")),
                            )
                            .into_any_element(),
                    );
                }
                out.extend(self.render_secrets(t, cx));
            }
            Body::Token {
                header,
                token,
                connector,
                ..
            } => {
                let header_note = match connector {
                    Some(connector) => tr!(
                        locale,
                        "Sent as “{value}”",
                        value = connector.value.replace("{token}", "<token>")
                    ),
                    None => tr!(locale, "Authorization sends it as “Bearer <token>”").to_owned(),
                };
                out.push(Self::line(
                    tr!(locale, "Header"),
                    header,
                    Some(&header_note),
                    cx,
                ));
                out.push(Self::line(
                    connector
                        .as_ref()
                        .map_or(tr!(locale, "Token"), |connector| connector.label.as_str()),
                    token,
                    Some(tr!(
                        locale,
                        "Kept in the system keychain; settings.json holds a placeholder"
                    )),
                    cx,
                ));
                // The vendor's page that makes one.
                if let Some(connector) = connector {
                    let url = connector.create.clone();
                    let host = glint_extensions::glint::manifest::host_of(&url);
                    out.push(
                        div()
                            .flex()
                            .child(
                                Button::new("mcp-token-create")
                                    .small()
                                    .ghost()
                                    .icon(glint_ui::IconName::ExternalLink)
                                    .label(tr!(locale, "Make one on {host}", host = host))
                                    .on_click(move |_, _, cx| cx.open_url(&url)),
                            )
                            .into_any_element(),
                    );
                }
            }
            Body::Registry {
                server,
                name,
                local,
                plan,
                inputs,
                picked,
                missing,
                ..
            } => {
                out.extend(self.render_registry(
                    t,
                    RegistryReview {
                        server,
                        name,
                        local: *local,
                        plan,
                        inputs,
                        picked,
                        missing: missing.as_deref(),
                        reaches: plan.reaches_for(&self.registry_values(cx)),
                    },
                    cx,
                ));
            }
            Body::Connector { fields, unkept, .. } => {
                for (ix, (setting, input)) in fields.iter().enumerate() {
                    // Marked while empty: once filled, "Required" would read as an error.
                    let note = (setting.required && input.read(cx).value().trim().is_empty())
                        .then(|| tr!(locale, "Required"));
                    out.push(Self::line(&setting.label, input, note, cx));
                    if setting.secret {
                        let id = setting.id.clone();
                        out.push(
                            Checkbox::new(("mcp-connector-keep", ix))
                                .label(tr!(
                                    locale,
                                    "Keep {what} in the keychain",
                                    what = setting.label
                                ))
                                .checked(!unkept.contains(&setting.id))
                                .on_change(cx.listener(move |this, on: &bool, _, cx| {
                                    this.set_setting_kept(&id, *on, cx)
                                }))
                                .into_any_element(),
                        );
                    }
                }
            }
        }
        out
    }
}

impl Render for McpDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let body = self.render_body(&t, cx);
        let submit = match &self.body {
            Body::Add { .. } => tr!(locale, "Add"),
            Body::Import { .. } => tr!(locale, "Import"),
            Body::Token { .. } => tr!(locale, "Save"),
            Body::Connector { .. } | Body::Registry { .. } => tr!(locale, "Install"),
        };
        let blocked = !self.missing(cx).is_empty();
        let error = self.error.clone();
        DialogCard::new("mcp-dialog", px(WIDTH))
            .track_focus(&self.focus)
            .capture_action(cx.listener(|this, _: &kit_input::Escape, _, cx| {
                this.cancel(cx);
                cx.stop_propagation();
            }))
            .on_close(cx.listener(|this, _, _, cx| this.cancel(cx)))
            .title(self.title(locale))
            .children(body)
            .when_some(error, |this, error| {
                this.notice(
                    div()
                        .id("mcp-dialog-error")
                        .debug_selector(|| "mcp-dialog-error".into())
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.status.error)
                        .child(error),
                )
            })
            .button(
                Button::new("mcp-dialog-cancel")
                    .outline()
                    .label(tr!(locale, "Cancel"))
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
            )
            .button(
                Button::new("mcp-dialog-submit")
                    .primary()
                    .label(submit)
                    .disabled(blocked)
                    .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
            )
    }
}

/// What the review of a registry server draws.
struct RegistryReview<'a> {
    server: &'a RegistryServer,
    name: &'a str,
    local: bool,
    plan: &'a Plan,
    inputs: &'a [(Field, Option<Entity<InputState>>)],
    picked: &'a BTreeMap<String, String>,
    missing: Option<&'a str>,
    /// What Docker's arguments reach, with the fields as they are filled now.
    reaches: Vec<String>,
}

impl McpDialog {
    /// The review of a registry server: what it may do, what runs in full and its name in Glint,
    /// what a Docker image reaches, what it needs, and its fields.
    fn render_registry(
        &self,
        t: &glint_theme::Theme,
        review: RegistryReview,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let locale = glint_ui::locale(cx);
        let plan = review.plan;
        let small = |text: String, color| {
            div()
                .text_size(t.font.ui_size_sm)
                .text_color(color)
                .child(text)
                .into_any_element()
        };
        let mut out = vec![
            small(
                crate::extensions_picker::REGISTRY_FROM.to_owned(),
                t.text.muted,
            ),
            div()
                .debug_selector(|| "registry-review-may-do".into())
                .text_color(t.text.primary)
                .child(plan.what_it_may_do())
                .into_any_element(),
            Self::field(
                FieldLabel::new().child(if plan.runner == Runner::Remote {
                    "URL"
                } else {
                    tr!(locale, "Command")
                }),
                div()
                    .debug_selector(|| "registry-review-runs".into())
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(t.radius.md)
                    .bg(t.surface.selected)
                    .font_family(t.font.code_family.clone())
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.primary)
                    .child(plan.summary()),
                Some(&tr!(
                    locale,
                    "Its name in Glint: {name}",
                    name = review.name
                )),
            ),
        ];
        if review.server.has_both() {
            out.push(
                Checkbox::new("registry-review-local")
                    .label(tr!(locale, "Run it locally instead"))
                    .checked(review.local)
                    .on_change(cx.listener(|this, on: &bool, window, cx| {
                        this.set_registry_local(*on, window, cx)
                    }))
                    .into_any_element(),
            );
        }
        if plan.runner == Runner::Docker {
            out.push(small(
                tr!(locale, "A Docker tag can change after you install.").to_owned(),
                t.text.muted,
            ));
        }
        for (ix, reach) in review.reaches.iter().enumerate() {
            out.push(
                div()
                    .id(("registry-review-reaches", ix))
                    .debug_selector(move || format!("registry-review-reaches-{ix}"))
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.status.warning)
                    .child(reach.clone())
                    .into_any_element(),
            );
        }
        if let Some(missing) = review.missing {
            out.push(
                div()
                    .debug_selector(|| "registry-review-needs".into())
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.status.warning)
                    .child(missing.to_owned())
                    .into_any_element(),
            );
        }
        for (ix, (field, input)) in review.inputs.iter().enumerate() {
            let mut note: Vec<String> = Vec::new();
            if field.required {
                note.push(tr!(locale, "Required").to_owned());
            }
            if !field.description.is_empty() {
                note.push(field.description.clone());
            }
            if field.secret {
                note.push(
                    tr!(
                        locale,
                        "Kept in the system keychain; settings.json holds a placeholder"
                    )
                    .to_owned(),
                );
            }
            let note = note.join(" · ");
            let note = (!note.is_empty()).then_some(note.as_str());
            match input {
                Some(input) => out.push(Self::line(&field.label, input, note, cx)),
                None => {
                    let chosen = review.picked.get(&field.key).cloned().unwrap_or_default();
                    let radios = field.choices.iter().enumerate().map(|(jx, choice)| {
                        let key = field.key.clone();
                        let value = choice.clone();
                        RadioGroupItem::new(("registry-review-choice", ix * 100 + jx))
                            .label(choice.clone())
                            .checked(chosen == *choice)
                            .on_change(cx.listener(move |this, _: &bool, _, cx| {
                                if let Body::Registry { picked, .. } = &mut this.body {
                                    picked.insert(key.clone(), value.clone());
                                }
                                this.error = None;
                                cx.notify();
                            }))
                    });
                    out.push(Self::field(
                        FieldLabel::new().child(field.label.clone()),
                        RadioGroup::new(("registry-review-choices", ix)).children(radios),
                        note,
                    ));
                }
            }
        }
        out
    }
}

/// A review's fields, each with its input (none for one picked from choices).
type RegistryInputs = Vec<(Field, Option<Entity<InputState>>)>;

/// The review's inputs for `plan`'s fields, each starting with what `values` had for its
/// key, else its default; a field with choices is picked instead, its default first.
fn registry_inputs(
    plan: &Plan,
    values: &BTreeMap<String, String>,
    line: &mut impl FnMut(&str, &str, bool, &mut Window, &mut Context<McpDialog>) -> Entity<InputState>,
    window: &mut Window,
    cx: &mut Context<McpDialog>,
) -> (RegistryInputs, BTreeMap<String, String>) {
    let mut picked = BTreeMap::new();
    let inputs = plan
        .fields
        .iter()
        .map(|field| {
            let start = values
                .get(&field.key)
                .cloned()
                .or_else(|| field.default.clone())
                .unwrap_or_default();
            if field.choices.is_empty() {
                // The placeholder says what to put there when the registry says so.
                let placeholder = if field.description.trim().is_empty() {
                    &field.label
                } else {
                    &field.description
                };
                let input = line(placeholder, &start, field.secret, window, cx);
                (field.clone(), Some(input))
            } else {
                let start = if field.choices.contains(&start) {
                    start
                } else {
                    String::new()
                };
                picked.insert(field.key.clone(), start);
                (field.clone(), None)
            }
        })
        .collect();
    (inputs, picked)
}

/// A plan that writes nothing: the review of a server that is not offered (never opened
/// so, as its row has no Install).
fn empty_plan() -> Plan {
    Plan {
        runner: Runner::Remote,
        command: None,
        args: Vec::new(),
        url: None,
        sse: false,
        env_flags_at: None,
        headers: Vec::new(),
        env: Vec::new(),
        fields: Vec::new(),
        reaches: Vec::new(),
        from: String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_split_as_a_shell_does() {
        assert_eq!(
            split_args("-y @scope/server --dir \"My Files\" ''"),
            ["-y", "@scope/server", "--dir", "My Files", ""]
        );
        assert!(split_args("   ").is_empty());
    }
}
