//! "MCP Servers": the palette's popup with the Installed tab.
//!
//! - **A row** per server: Glint's (yours, imported, the project's) and the agents' own.
//!   Its initial in a tinted square, its name, what it runs or where it connects and where
//!   it comes from, and at the right its state across the open chats.
//! - **↵** switches one of yours on or off for every chat (`enabled`), answers Allow for a
//!   project server waiting for an answer, and imports an agent's own server. **⌘↵**
//!   removes one of yours.
//! - **Under the list**, the selected server: its tools with switches (`disabledTools`), one
//!   line per agent, and its actions. **The foot**: + Add Server… and Import….

use std::ops::Range;
use std::rc::Rc;

use glint_agent::mcp::McpServer;
use glint_agent_ui::agent::mcp::{self as chat_mcp, ProjectChoice, SignInStatus};
use glint_kit::button::Button;
use glint_kit::switch::Switch;
use glint_l10n::{Locale, tr, trn};
use glint_project::fuzzy_match_paths;
use glint_ui::HighlightedLabel;
use glint_ui::picker::{KeyHint, Picker, PickerDelegate, PickerRow};
use gpui_kit::{
    AnyElement, App, Context, DismissEvent, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement, SharedString, Styled, Task, Window, div, px,
};

/// Where a row's server comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum McpOrigin {
    /// `glint.mcp.servers`: on for every chat or not, and where it was imported from.
    Yours {
        /// `enabled`.
        enabled: bool,
        /// Its `from` (`"import:claude-code"`).
        from: Option<String>,
    },
    /// The project's `.mcp.json`, with the person's answer.
    Project(ProjectChoice),
    /// An agent's own, from what it reports ("Claude Code's own").
    AgentOwn {
        /// The agent's name.
        agent: String,
        /// Where the agent has it ("user", "claude.ai").
        scope: Option<String>,
    },
    /// An installed connector's: its definition is the extension's, the person's switches are a
    /// partial entry of `glint.mcp.servers`.
    Store {
        /// `enabled`.
        enabled: bool,
        /// The extension that gives it.
        extension: String,
    },
}

/// One row of the window.
#[derive(Clone, Debug, PartialEq)]
pub struct McpEntry {
    /// The server, as Glint's list has it (an agent's own: its name alone).
    pub server: McpServer,
    /// Where it comes from.
    pub origin: McpOrigin,
    /// Its state across the open chats: "Connected in Claude Code · Needs sign-in in Codex".
    pub state: String,
    /// One line per agent: "Claude Code: connected".
    pub agents: Vec<String>,
    /// Agents that report it needs a sign-in, for Sign In.
    pub needs_sign_in: Vec<String>,
    /// Its tools, as an agent last listed them, and when (seconds since 1970).
    pub tools: Vec<(String, Option<String>)>,
    /// When the tools were read, when they were kept from an earlier status.
    pub tools_read: Option<u64>,
    /// Why it is not given, where it is not ("Needs Node.js").
    pub why: Option<String>,
    /// Where Glint's sign-in to it stands, for a server Glint signs in to.
    pub sign_in: Option<SignInStatus>,
    /// Agents of open chats that keep a sign-in Glint no longer holds, until restarted
    /// ("Cursor").
    pub keeps_access: Vec<String>,
}

impl McpEntry {
    /// What the row says under its name: what it runs and where it comes from.
    pub fn detail(&self) -> String {
        self.detail_in(Locale::default())
    }

    /// [`Self::detail`] in `locale`.
    pub fn detail_in(&self, locale: Locale) -> String {
        let runs = chat_mcp::runs(&self.server);
        let origin = match &self.origin {
            McpOrigin::Yours {
                from: Some(from), ..
            } => match from.strip_prefix("import:") {
                Some(source) => tr!(
                    locale,
                    "Imported from {source}",
                    source = source_name(source)
                ),
                None if from.starts_with("registry:") => {
                    tr!(locale, "From the MCP Registry").to_owned()
                }
                None => tr!(locale, "Yours").to_owned(),
            },
            McpOrigin::Yours { .. } => tr!(locale, "Yours").to_owned(),
            McpOrigin::Project(_) => tr!(locale, "This project").to_owned(),
            McpOrigin::Store { .. } => tr!(locale, "From the store").to_owned(),
            McpOrigin::AgentOwn { agent, scope } => match scope.as_deref() {
                Some("claude.ai") => tr!(
                    locale,
                    "claude.ai connector · works in {agent} chats only",
                    agent = agent
                ),
                _ => tr!(locale, "{agent}'s own", agent = agent),
            },
        };
        if runs.is_empty() {
            origin
        } else {
            format!("{runs} · {origin}")
        }
    }

    /// What the row says at its right.
    pub fn end(&self) -> String {
        self.end_in(Locale::default())
    }

    /// [`Self::end`] in `locale`.
    pub fn end_in(&self, locale: Locale) -> String {
        match &self.origin {
            McpOrigin::Project(ProjectChoice::Waiting) => {
                tr!(locale, "Waiting for your answer").to_owned()
            }
            McpOrigin::Project(ProjectChoice::NotAllowed) => tr!(locale, "Not allowed").to_owned(),
            McpOrigin::Yours { enabled: false, .. } | McpOrigin::Store { enabled: false, .. } => {
                tr!(locale, "Off").to_owned()
            }
            _ => match (&self.why, self.sign_in) {
                (Some(why), _) => why.clone(),
                (None, Some(SignInStatus::SignedIn)) => tr!(locale, "Signed in").to_owned(),
                (None, Some(SignInStatus::NeedsSignIn)) => tr!(locale, "Needs sign-in").to_owned(),
                (None, Some(SignInStatus::SigningIn)) => tr!(locale, "Signing in…").to_owned(),
                (None, None) if self.state.is_empty() => {
                    tr!(locale, "Starts with a chat").to_owned()
                }
                (None, None) => self.state.clone(),
            },
        }
    }

    /// Whether the person switches it and its tools: one of theirs or a connector's.
    fn switches(&self) -> bool {
        matches!(
            self.origin,
            McpOrigin::Yours { .. } | McpOrigin::Store { .. }
        )
    }
}

/// The name of an import source's id, as the window says it.
fn source_name(id: &str) -> &str {
    match id {
        "claude-code" => "Claude Code",
        "claude-desktop" => "Claude Desktop",
        "cursor" => "Cursor",
        "codex" => "Codex",
        "vscode" => "VS Code",
        other => other,
    }
}

/// What the window asks the workspace to do.
#[derive(Clone, Debug, PartialEq)]
pub enum McpOutcome {
    /// Switch one of yours on or off for every chat.
    Toggle(String),
    /// Allow (`true`) or Don't Allow a project server.
    Answer(String, bool),
    /// Switch a tool of one of yours on or off (`disabledTools`).
    ToggleTool(String, String),
    /// Glint's sign-in to a server, for every agent.
    SignIn(String),
    /// Use a Token… for a server.
    UseToken(String),
    /// Sign Out of a server: Glint forgets its sign-in.
    SignOut(String),
    /// Edit in settings.json (`.mcp.json` for a project server).
    Edit(String),
    /// Remove one of yours, and its secrets.
    Remove(String),
    /// Copy an agent's own server (name, agent) into Glint's list.
    Import(String, String),
    /// + Add Server….
    AddServer,
    /// Import….
    ImportServers,
    /// Open Extension Page of the connector (extension id) that gives a server.
    OpenExtension(String),
    /// Browse Connectors… (`glint.mcp.showStore`).
    BrowseConnectors,
}

/// Does what the window was asked for; `true` keeps it open (it is filled again).
pub type McpHost = Rc<dyn Fn(McpOutcome, &mut Window, &mut App)>;

/// The [`PickerDelegate`] of the MCP Servers window.
pub struct McpPicker {
    host: Option<McpHost>,
    entries: Vec<McpEntry>,
    query: String,
    rows: Vec<(usize, Vec<Range<usize>>)>,
    selected: usize,
    /// The language of the window's own words.
    locale: Locale,
}

impl McpPicker {
    /// A window for `host`, listing `entries`.
    pub fn new(host: Option<McpHost>, entries: Vec<McpEntry>) -> Self {
        let mut picker = Self {
            host,
            entries,
            query: String::new(),
            rows: Vec::new(),
            selected: 0,
            locale: Locale::default(),
        };
        picker.rebuild("");
        picker
    }

    /// The window in `locale`.
    pub fn with_locale(mut self, locale: Locale) -> Self {
        self.locale = locale;
        self
    }

    /// Takes the rows again (something changed), keeping the selected server.
    pub fn set_entries(&mut self, entries: Vec<McpEntry>) {
        let selected = self.selected_entry().map(|entry| entry.server.name.clone());
        self.entries = entries;
        let query = self.query.clone();
        self.rebuild(&query);
        if let Some(name) = selected
            && let Some(at) = self
                .rows
                .iter()
                .position(|(ix, _)| self.entries[*ix].server.name == name)
        {
            self.selected = at;
        }
    }

    /// The selected row's server.
    pub fn selected_entry(&self) -> Option<&McpEntry> {
        self.rows
            .get(self.selected)
            .map(|(ix, _)| &self.entries[*ix])
    }

    /// Selects the server `name`, if it is listed.
    pub fn select(&mut self, name: &str) {
        if let Some(at) = self
            .rows
            .iter()
            .position(|(ix, _)| self.entries[*ix].server.name == name)
        {
            self.selected = at;
        }
    }

    /// What ↵ (`secondary`: ⌘↵) does to the selected row.
    pub fn outcome(&self, secondary: bool) -> Option<McpOutcome> {
        let entry = self.selected_entry()?;
        let name = entry.server.name.clone();
        match (&entry.origin, secondary) {
            (McpOrigin::Yours { .. }, true) => Some(McpOutcome::Remove(name)),
            (McpOrigin::Yours { .. } | McpOrigin::Store { .. }, false) => {
                Some(McpOutcome::Toggle(name))
            }
            (McpOrigin::Project(ProjectChoice::Allowed), false) => {
                Some(McpOutcome::Answer(name, false))
            }
            (McpOrigin::Project(_), false) => Some(McpOutcome::Answer(name, true)),
            (McpOrigin::AgentOwn { agent, scope }, false)
                if scope.as_deref() != Some("claude.ai") =>
            {
                Some(McpOutcome::Import(name, agent.clone()))
            }
            _ => None,
        }
    }

    /// The selected server's actions, as their buttons say them (tests).
    pub fn actions(&self) -> Vec<(String, McpOutcome)> {
        let Some(entry) = self.selected_entry() else {
            return Vec::new();
        };
        let name = entry.server.name.clone();
        let mut out = Vec::new();
        match &entry.origin {
            McpOrigin::Project(choice) => {
                if *choice != ProjectChoice::Allowed {
                    out.push(("Allow".to_owned(), McpOutcome::Answer(name.clone(), true)));
                }
                if *choice != ProjectChoice::NotAllowed {
                    out.push((
                        "Don't Allow".to_owned(),
                        McpOutcome::Answer(name.clone(), false),
                    ));
                }
            }
            McpOrigin::AgentOwn { agent, scope } => {
                if scope.as_deref() != Some("claude.ai") {
                    out.push(("Import".to_owned(), McpOutcome::Import(name, agent.clone())));
                }
                return out;
            }
            McpOrigin::Yours { .. } | McpOrigin::Store { .. } => {}
        }
        // Sign In and Sign Out are Glint's, for every agent.
        match entry.sign_in {
            Some(SignInStatus::NeedsSignIn) => {
                out.push(("Sign In".to_owned(), McpOutcome::SignIn(name.clone())));
            }
            Some(SignInStatus::SignedIn) => {
                out.push(("Sign Out".to_owned(), McpOutcome::SignOut(name.clone())));
            }
            Some(SignInStatus::SigningIn) | None => {}
        }
        if entry.server.transport.is_remote() && entry.switches() {
            out.push((
                "Use a Token…".to_owned(),
                McpOutcome::UseToken(name.clone()),
            ));
        }
        out.push((
            if entry.switches() {
                "Edit in settings.json".to_owned()
            } else {
                "Edit .mcp.json".to_owned()
            },
            McpOutcome::Edit(name.clone()),
        ));
        match &entry.origin {
            McpOrigin::Yours { .. } => out.push(("Remove".to_owned(), McpOutcome::Remove(name))),
            // Removing a connector's server is uninstalling its extension, on its page.
            McpOrigin::Store { extension, .. } => out.push((
                "Open Extension Page".to_owned(),
                McpOutcome::OpenExtension(extension.clone()),
            )),
            _ => {}
        }
        out
    }

    fn rebuild(&mut self, query: &str) {
        self.query = query.trim().to_owned();
        let query = self.query.as_str();
        self.rows = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(ix, entry)| {
                if query.is_empty() {
                    return Some((ix, Vec::new()));
                }
                fuzzy_match_paths([entry.server.name.as_str()], query, 1)
                    .into_iter()
                    .next()
                    .map(|found| (ix, found.highlight_ranges()))
            })
            .collect();
        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
    }

    fn run(&self, outcome: McpOutcome, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let closes = matches!(
            outcome,
            McpOutcome::Edit(_)
                | McpOutcome::AddServer
                | McpOutcome::ImportServers
                | McpOutcome::OpenExtension(_)
                | McpOutcome::BrowseConnectors
                | McpOutcome::UseToken(_)
        );
        if let Some(host) = self.host.clone() {
            window.defer(cx, move |window, cx| host(outcome, window, cx));
        }
        if closes {
            cx.emit(DismissEvent);
        }
    }

    fn render_tools(&self, entry: &McpEntry, cx: &mut Context<Picker<Self>>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let muted = |text: String| {
            div()
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(text)
                .into_any_element()
        };
        if entry.tools.is_empty() {
            return muted(
                tr!(
                    locale,
                    "Tools show once Claude Code or Codex has connected to it."
                )
                .to_owned(),
            );
        }
        let switches = entry.switches();
        let mut column = div().flex().flex_col().gap(px(4.));
        if let Some(read) = entry.tools_read {
            column = column.child(muted(tr!(locale, "Read {when}", when = ago(read, locale))));
        }
        for (ix, (tool, description)) in entry.tools.iter().enumerate() {
            let on = !entry.server.disabled_tools.contains(tool);
            let (server, name) = (entry.server.name.clone(), tool.clone());
            let row = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().text_color(t.text.primary).child(tool.clone()))
                        .children(description.clone().map(|description| {
                            div()
                                .text_size(t.font.ui_size_sm)
                                .text_color(t.text.faint)
                                .truncate()
                                .child(description)
                        })),
                )
                .when(switches, |row| {
                    row.child(Switch::new(("mcp-tool", ix)).checked(on).small().on_change(
                        cx.listener(move |picker, _: &bool, window, cx| {
                            picker.delegate.run(
                                McpOutcome::ToggleTool(server.clone(), name.clone()),
                                window,
                                cx,
                            );
                        }),
                    ))
                });
            column = column.child(row);
        }
        column = column.child(muted(
            tr!(
                locale,
                "Claude Code and Codex follow these switches; Cursor and other ACP agents use all of a server's tools."
            )
            .to_owned(),
        ));
        column.into_any_element()
    }
}

use gpui_kit::prelude::FluentBuilder as _;

/// "2 hours ago", from seconds since 1970.
fn ago(then: u64, locale: Locale) -> String {
    let now = chat_mcp::now_seconds();
    let seconds = now.saturating_sub(then);
    match seconds {
        0..=59 => tr!(locale, "just now").to_owned(),
        60..=3599 => trn!(locale, seconds / 60, "{n} minute ago", "{n} minutes ago"),
        3600..=86_399 => trn!(locale, seconds / 3600, "{n} hour ago", "{n} hours ago"),
        _ => trn!(locale, seconds / 86_400, "{n} day ago", "{n} days ago"),
    }
}

/// What the page says of Glint's sign-in: "Signed in for every agent", and after a sign-out which
/// open chats keep access until they are restarted.
pub fn sign_in_lines(entry: &McpEntry, locale: Locale) -> Vec<String> {
    let mut lines = Vec::new();
    if entry.sign_in == Some(SignInStatus::SignedIn) {
        lines.push(tr!(locale, "Signed in for every agent").to_owned());
    }
    for agent in &entry.keeps_access {
        lines.push(tr!(
            locale,
            "Chats with {agent} that are open keep access until they are restarted.",
            agent = agent
        ));
    }
    lines
}

/// An action's button words in `locale` (`label`: the English [`McpPicker::actions`]
/// gives).
fn shown(label: &str, outcome: &McpOutcome, locale: Locale) -> String {
    match outcome {
        McpOutcome::Answer(_, true) => tr!(locale, "Allow").to_owned(),
        McpOutcome::Answer(_, false) => tr!(locale, "Don't Allow").to_owned(),
        McpOutcome::Import(..) => tr!(locale, "Import").to_owned(),
        McpOutcome::SignIn(_) => tr!(locale, "Sign In").to_owned(),
        McpOutcome::UseToken(_) => tr!(locale, "Use a Token…").to_owned(),
        McpOutcome::SignOut(_) => tr!(locale, "Sign Out").to_owned(),
        McpOutcome::Edit(_) if label.contains("settings.json") => {
            tr!(locale, "Edit in settings.json").to_owned()
        }
        McpOutcome::Edit(_) => tr!(locale, "Edit .mcp.json").to_owned(),
        McpOutcome::Remove(_) => tr!(locale, "Remove").to_owned(),
        McpOutcome::OpenExtension(_) => tr!(locale, "Open Extension Page").to_owned(),
        _ => label.to_owned(),
    }
}

/// A server's initial, in place of a logo.
fn monogram(name: &str) -> AnyElement {
    // At the size of a row's icon there is room for one letter.
    let letter: String = glint_ui::initials(name).chars().take(1).collect();
    glint_ui::avatar_of(&letter).into_any_element()
}

impl PickerDelegate for McpPicker {
    fn modes(&self) -> Vec<SharedString> {
        vec![tr!(self.locale, "Installed").into()]
    }

    fn placeholder(&self) -> SharedString {
        tr!(self.locale, "Search MCP servers…").into()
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
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> Task<()> {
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
        let t = glint_theme::theme(cx).clone();
        let Some((entry_ix, ranges)) = self.rows.get(ix) else {
            return div().into_any_element();
        };
        let entry = &self.entries[*entry_ix];
        let row = PickerRow::new(HighlightedLabel::new(
            entry.server.name.clone(),
            ranges.clone(),
        ))
        .leading(monogram(&entry.server.name))
        .detail(entry.detail_in(self.locale));
        let end = entry.end_in(self.locale);
        match &entry.origin {
            McpOrigin::Yours { enabled, .. } | McpOrigin::Store { enabled, .. } => {
                let name = entry.server.name.clone();
                row.trailing(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(t.font.ui_size_sm)
                                .text_color(t.text.muted)
                                .child(end),
                        )
                        .child(
                            Switch::new(("mcp-enabled", ix))
                                .checked(*enabled)
                                .small()
                                .on_change(cx.listener(move |picker, _: &bool, window, cx| {
                                    picker.delegate.run(
                                        McpOutcome::Toggle(name.clone()),
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                )
                .into_any_element()
            }
            _ => row.selected(selected).trailing_text(end).into_any_element(),
        }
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
        let locale = glint_ui::locale(cx);
        // Three buttons: they wrap rather than lose the last in a narrow window.
        let foot = div()
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .pt(px(4.))
            .child(
                Button::new("mcp-add-server")
                    .outline()
                    .small()
                    .icon(glint_ui::IconName::Plus)
                    .label(tr!(locale, "Add Server…"))
                    .on_click(cx.listener(|picker, _, window, cx| {
                        picker.delegate.run(McpOutcome::AddServer, window, cx)
                    })),
            )
            .child(
                Button::new("mcp-import")
                    .outline()
                    .small()
                    .label(tr!(locale, "Import…"))
                    .on_click(cx.listener(|picker, _, window, cx| {
                        picker.delegate.run(McpOutcome::ImportServers, window, cx)
                    })),
            )
            .child(
                Button::new("mcp-browse-connectors")
                    .outline()
                    .small()
                    .label(tr!(locale, "Browse Connectors…"))
                    .on_click(cx.listener(|picker, _, window, cx| {
                        picker
                            .delegate
                            .run(McpOutcome::BrowseConnectors, window, cx)
                    })),
            );
        let Some(entry) = self.selected_entry().cloned() else {
            return Some(
                div()
                    .debug_selector(|| "mcp-servers-detail".into())
                    .px(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(div().text_color(t.text.muted).child(tr!(
                        locale,
                        "No MCP servers yet. Add one, or import them from other apps."
                    )))
                    .child(foot)
                    .into_any_element(),
            );
        };
        let actions = self.actions();
        let buttons = actions
            .into_iter()
            .enumerate()
            .map(|(ix, (label, outcome))| {
                let primary = matches!(
                    outcome,
                    McpOutcome::Answer(_, true) | McpOutcome::SignIn(..)
                );
                let button = Button::new(("mcp-action", ix))
                    .outline()
                    .small()
                    .label(shown(&label, &outcome, locale))
                    .on_click(cx.listener(move |picker, _, window, cx| {
                        picker.delegate.run(outcome.clone(), window, cx)
                    }));
                if primary { button.primary() } else { button }
            })
            .collect::<Vec<_>>();
        Some(
            div()
                .debug_selector(|| "mcp-servers-detail".into())
                .px(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .text_color(t.text.primary)
                        .font_weight(FontWeight::MEDIUM)
                        .child(entry.server.name.clone()),
                )
                .child(self.render_tools(&entry, cx))
                .children(sign_in_lines(&entry, locale).into_iter().map(|line| {
                    div()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.secondary)
                        .child(line)
                }))
                .children(entry.agents.iter().map(|line| {
                    div()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.secondary)
                        .child(line.clone())
                }))
                .child(div().flex().flex_wrap().gap(px(6.)).children(buttons))
                .child(foot)
                .into_any_element(),
        )
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        let Some(entry) = self.selected_entry() else {
            return Vec::new();
        };
        let locale = self.locale;
        match &entry.origin {
            McpOrigin::Yours { enabled, .. } => vec![
                KeyHint::new(
                    "enter",
                    if *enabled {
                        tr!(locale, "switch off")
                    } else {
                        tr!(locale, "switch on")
                    },
                ),
                KeyHint::new("secondary-enter", tr!(locale, "remove")),
            ],
            McpOrigin::Store { enabled, .. } => vec![KeyHint::new(
                "enter",
                if *enabled {
                    tr!(locale, "switch off")
                } else {
                    tr!(locale, "switch on")
                },
            )],
            McpOrigin::Project(ProjectChoice::Allowed) => {
                vec![KeyHint::new("enter", tr!(locale, "don't allow"))]
            }
            McpOrigin::Project(_) => vec![KeyHint::new("enter", tr!(locale, "allow"))],
            McpOrigin::AgentOwn { scope, .. } if scope.as_deref() != Some("claude.ai") => {
                vec![KeyHint::new("enter", tr!(locale, "import"))]
            }
            McpOrigin::AgentOwn { .. } => Vec::new(),
        }
    }

    fn empty_text(&self) -> SharedString {
        if self.entries.is_empty() {
            tr!(self.locale, "No MCP servers yet").into()
        } else {
            tr!(self.locale, "No server matches").into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_agent::mcp::Transport;

    /// Where the server `db` comes from, what its row says, what ↵ and ⌘↵ do to it, and its
    /// buttons. The window opens on the first server, and stays on the chosen one when its list
    /// changes.
    #[test]
    fn each_origins_row_says_and_does() {
        use McpOutcome::{Answer, Edit, Import, OpenExtension, Remove, Toggle, UseToken};
        let db = || "db".to_owned();
        let yours = |enabled, from: Option<&str>| McpOrigin::Yours {
            enabled,
            from: from.map(str::to_owned),
        };
        let agents = |scope: &str| McpOrigin::AgentOwn {
            agent: "Claude Code".into(),
            scope: Some(scope.into()),
        };
        let connector = McpOrigin::Store {
            enabled: true,
            extension: "glint.db".into(),
        };
        let allow = || ("Allow", Answer(db(), true));
        let refuse = || ("Don't Allow", Answer(db(), false));
        let project_file = || ("Edit .mcp.json", Edit(db()));
        let token = || ("Use a Token…", UseToken(db()));
        let settings = || ("Edit in settings.json", Edit(db()));
        let entry = |name: &str, origin| McpEntry {
            server: McpServer::remote(name, Transport::Http, "https://example.com/mcp"),
            origin,
            state: String::new(),
            agents: Vec::new(),
            needs_sign_in: Vec::new(),
            sign_in: None,
            keeps_access: Vec::new(),
            tools: Vec::new(),
            tools_read: None,
            why: None,
        };
        for (origin, from, end, enter, secondary, buttons) in [
            (
                yours(true, Some("import:claude-code")),
                "Imported from Claude Code",
                "Starts with a chat",
                Some(Toggle(db())),
                Some(Remove(db())),
                vec![token(), settings(), ("Remove", Remove(db()))],
            ),
            (
                yours(false, None),
                "Yours",
                "Off",
                Some(Toggle(db())),
                Some(Remove(db())),
                vec![token(), settings(), ("Remove", Remove(db()))],
            ),
            (
                McpOrigin::Project(ProjectChoice::Waiting),
                "This project",
                "Waiting for your answer",
                Some(Answer(db(), true)),
                None,
                vec![allow(), refuse(), project_file()],
            ),
            (
                McpOrigin::Project(ProjectChoice::NotAllowed),
                "This project",
                "Not allowed",
                Some(Answer(db(), true)),
                None,
                vec![allow(), project_file()],
            ),
            (
                McpOrigin::Project(ProjectChoice::Allowed),
                "This project",
                "Starts with a chat",
                Some(Answer(db(), false)),
                None,
                vec![refuse(), project_file()],
            ),
            (
                agents("user"),
                "Claude Code's own",
                "Starts with a chat",
                Some(Import(db(), "Claude Code".into())),
                None,
                vec![("Import", Import(db(), "Claude Code".into()))],
            ),
            (
                agents("claude.ai"),
                "claude.ai connector · works in Claude Code chats only",
                "Starts with a chat",
                None,
                None,
                Vec::new(),
            ),
            // A connector's server goes with its extension, on its page.
            (
                connector,
                "From the store",
                "Starts with a chat",
                Some(Toggle(db())),
                None,
                vec![
                    token(),
                    settings(),
                    ("Open Extension Page", OpenExtension("glint.db".into())),
                ],
            ),
        ] {
            let row = format!("{origin:?}");
            let entry = entry("db", origin);
            let detail = format!("https://example.com/mcp · {from}");
            assert_eq!(entry.detail(), detail, "{row}");
            assert_eq!(entry.end(), end, "{row}");
            let picker = McpPicker::new(None, vec![entry]);
            assert_eq!(picker.outcome(false), enter, "↵ on {row}");
            assert_eq!(picker.outcome(true), secondary, "⌘↵ on {row}");
            let actions = picker.actions();
            let shown: Vec<_> = actions
                .iter()
                .map(|(label, outcome)| (label.as_str(), outcome.clone()))
                .collect();
            assert_eq!(shown, buttons, "{row}");
        }

        let listed = |names: &[&str]| -> Vec<McpEntry> {
            let yours = names.iter().map(|name| entry(name, yours(true, None)));
            yours.collect()
        };
        let chosen = |picker: &McpPicker| picker.selected_entry().map(|e| e.server.name.clone());
        let mut picker = McpPicker::new(None, listed(&["db", "docs", "mail"]));
        assert_eq!(chosen(&picker).as_deref(), Some("db"));
        picker.select("mail");
        picker.set_entries(listed(&["docs", "mail"]));
        assert_eq!(chosen(&picker).as_deref(), Some("mail"));
        assert_eq!(picker.rows.len(), 2);
    }
}
