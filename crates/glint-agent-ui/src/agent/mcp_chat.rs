//! A chat's MCP servers: its own switches, its project's servers and the person's answers about
//! them, and what the chat shows of them: the "+" menu's MCP Servers submenu, and the cards above
//! the field (a project's servers waiting for an answer, a sign-in, a server's question).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use glint_agent::mcp::handover::NotGiven;
use glint_agent::mcp::question::{Answer, FieldKind, McpQuestion, QuestionKind};
use glint_agent::mcp::status::{Scope, ServerStatus, State};
use glint_agent::mcp::{McpServer, McpSignInStep, handover};
use glint_kit::button::Button;
use glint_kit::checkbox::Checkbox;
use glint_kit::field::{Field, FieldDescription, FieldLabel};
use glint_kit::input::Input;
use glint_ui::IconName;
use gpui_kit::base::input::InputState;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Styled as _, Task, Window, div, prelude::FluentBuilder as _,
    px,
};
use serde_json::{Map, Value};

use super::mcp::{self, ChatServers, ProjectChoice, ProjectServers};
use super::ready::{Card, CardText};
use super::{AgentEvent, AgentView};

/// How often a Claude Code sign-in asks the CLI again whether the server connected.
const SIGN_IN_POLL: Duration = Duration::from_secs(2);

/// What a chat keeps of its MCP servers.
#[derive(Default)]
pub(super) struct ChatMcp {
    /// Servers switched off for this chat, by name. Kept with the chat across restarts.
    off: Vec<String>,
    /// The chat folder's `.mcp.json`, as last read; `None` before, or with none.
    project: Option<ProjectServers>,
    /// The folder being read, in the background.
    reading: Option<(PathBuf, Task<()>)>,
    /// The folder last read (with or without a file), and whether it was trusted.
    read: Option<(PathBuf, bool)>,
    /// Sign-in cards put away for this chat (Not Now), by server.
    not_now: Vec<String>,
    /// The question card's fields, for the question it shows.
    form: Option<QuestionForm>,
    /// Asking Claude Code again while a sign-in waits.
    _poll: Option<Task<()>>,
    /// What the cards said, as last drawn (tests).
    said: Vec<CardText>,
}

/// The fields of the question card, made for one question.
struct QuestionForm {
    request_id: String,
    fields: Vec<FieldInput>,
    /// What Submit found wrong, shown on the card.
    wrong: Option<String>,
}

enum FieldInput {
    Text(Entity<InputState>),
    Bool(bool),
    Choice(Option<String>),
}

impl AgentView {
    // ----- what the chat gives its agent -----

    /// Hands the MCP servers to the chat's agent again, and reads its folder's `.mcp.json` when it
    /// is another folder.
    pub fn refresh_mcp(&mut self, cx: &mut Context<Self>) {
        self.read_project_servers(false, cx);
        self.refresh_mcp_now(cx);
        cx.notify();
    }

    /// Hands the servers over as known now: the person's, the project's allowed ones,
    /// less the chat's switches off.
    pub(super) fn refresh_mcp_now(&mut self, cx: &App) {
        let config = mcp::config(cx);
        if config.loading {
            // Set again when the reads end.
            return;
        }
        let chat = self.chat_servers(&config, cx);
        let env = |name: &str| config.env_var(name);
        let mut given = mcp::given(
            &config,
            &chat,
            self.session.cwd(),
            self.session.agent(),
            &env,
        );
        // Glint's own, for the chats its agent starts: under a name no other has, given or not.
        let taken: Vec<&str> = (given.servers.iter().map(|server| server.name.as_str()))
            .chain(given.not_given.iter().map(|not| not.server.as_str()))
            .collect();
        given.servers.extend(self.glints_server(&taken, cx));
        self.session.set_mcp(given);
    }

    fn chat_servers(&self, config: &mcp::McpConfig, cx: &App) -> ChatServers {
        let kept = mcp::kept(cx);
        let project = self.project_root();
        let allowed = self
            .mcp_project_servers(config)
            .iter()
            .filter(|server| mcp::choice(&kept, &project, server) == ProjectChoice::Allowed)
            .cloned()
            .collect();
        ChatServers {
            allowed,
            off: self.mcp.off.clone(),
        }
    }

    /// The project's servers this chat reads: none in an untrusted folder or with
    /// `glint.mcp.projectServers` off.
    fn mcp_project_servers(&self, config: &mcp::McpConfig) -> Vec<McpServer> {
        let trusted = self
            .mcp
            .read
            .as_ref()
            .is_some_and(|(folder, trusted)| folder == self.session.cwd() && *trusted);
        if !config.project_servers || !trusted {
            return Vec::new();
        }
        self.mcp
            .project
            .as_ref()
            .filter(|project| project.folder == self.session.cwd())
            .map(|project| project.servers.clone())
            .unwrap_or_default()
    }

    /// Reads the chat folder's `.mcp.json` and whether the folder is trusted, in the
    /// background, when that folder was not read yet (`again`: even if it was). What was
    /// read before stays in use until the new read ends.
    fn read_project_servers(&mut self, again: bool, cx: &mut Context<Self>) {
        let folder = self.session.cwd().to_path_buf();
        let done = !again
            && self
                .mcp
                .read
                .as_ref()
                .is_some_and(|(read, _)| *read == folder);
        let busy = self
            .mcp
            .reading
            .as_ref()
            .is_some_and(|(reading, _)| *reading == folder);
        if done || busy {
            return;
        }
        let asked = folder.clone();
        let read = cx.background_spawn(async move {
            let trusted =
                glint_agent::acp::starts_anywhere() || glint_agent::acp::starts_in(&asked);
            // Nothing in an untrusted folder is read: nothing of it would be used.
            let project = if trusted {
                mcp::read_project(&asked)
            } else {
                None
            };
            (trusted, project)
        });
        let asked = folder.clone();
        let task = cx.spawn(async move |this, cx| {
            let (trusted, project) = read.await;
            this.update(cx, |this, cx| {
                this.mcp.reading = None;
                this.mcp.read = Some((asked, trusted));
                this.mcp.project = project;
                this.refresh_mcp_now(cx);
                cx.notify();
            })
            .ok();
        });
        self.mcp.reading = Some((folder, task));
    }

    /// Reads the chat folder's `.mcp.json` again (the person may have changed it, or
    /// trusted the folder).
    pub fn reread_project_servers(&mut self, cx: &mut Context<Self>) {
        self.mcp.reading = None;
        self.read_project_servers(true, cx);
    }

    /// The servers switched off for this chat.
    pub fn mcp_switched_off(&self) -> &[String] {
        &self.mcp.off
    }

    /// Switches `server` on or off for this chat (the "+" menu's tick).
    pub fn toggle_mcp_for_chat(&mut self, server: &str, cx: &mut Context<Self>) {
        if let Some(at) = self.mcp.off.iter().position(|name| name == server) {
            self.mcp.off.remove(at);
        } else {
            self.mcp.off.push(server.to_owned());
        }
        self.refresh_mcp_now(cx);
        // Kept with the chat.
        cx.emit(AgentEvent::TitleChanged);
        cx.notify();
    }

    /// Takes the chat's switches back from what it kept.
    pub(super) fn restore_mcp(&mut self, state: &Value, cx: &mut Context<Self>) {
        self.mcp.off = state
            .get("mcpOff")
            .and_then(Value::as_array)
            .map(|names| {
                names
                    .iter()
                    .filter_map(|name| name.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        self.refresh_mcp_now(cx);
    }

    /// The project's servers and the person's answer about each, as this chat reads them.
    pub fn project_mcp_servers(&self, cx: &App) -> Vec<(McpServer, ProjectChoice)> {
        let config = mcp::config(cx);
        let kept = mcp::kept(cx);
        let project = self.project_root();
        self.mcp_project_servers(&config)
            .into_iter()
            .map(|server| {
                let choice = mcp::choice(&kept, &project, &server);
                (server, choice)
            })
            .collect()
    }

    /// Allow or Don't Allow a server of the chat's project: kept for the project, and
    /// every chat of it hands its servers over again.
    pub fn answer_project_server(&mut self, server: &str, allowed: bool, cx: &mut Context<Self>) {
        let config = mcp::config(cx);
        let Some(entry) = self
            .mcp_project_servers(&config)
            .into_iter()
            .find(|candidate| candidate.name == server)
        else {
            return;
        };
        let project = self.project_root();
        mcp::update_kept(cx, |kept| kept.answer(&project, &entry, allowed));
        // Every chat of the project hands over again: they observe what is kept.
        self.refresh_mcp_now(cx);
        cx.notify();
    }

    // ----- what happens as the agent reports -----

    /// What the session reported, for MCP: pages to open, statuses to keep, and a
    /// sign-in to watch.
    pub(super) fn pump_mcp(&mut self, cx: &mut Context<Self>) {
        for page in self.session.take_mcp_pages() {
            // Only a web page: the address comes from the server's own metadata.
            if mcp::is_web_page(&page) {
                cx.open_url(&page);
            } else {
                log::warn!("MCP sign-in: not opening {page:?}, not an http(s) page");
            }
        }
        let mut statuses = self.session.mcp_statuses();
        // Glint's own server is none of the person's: the MCP Servers window and its records say
        // nothing of it.
        if let Some(own) = self.glints_server_name() {
            statuses.retain(|status| status.name != own);
        }
        if !statuses.is_empty() && !self.session.agent().speaks_acp() {
            let agent = self.session.agent().product().to_owned();
            mcp::update_kept(cx, |kept| {
                kept.report(&agent, &statuses, mcp::now_seconds())
            });
        }
        self.watch_sign_in(cx);
    }

    /// While a Claude Code sign-in waits on the browser, asks the CLI every few seconds
    /// whether the server connected.
    fn watch_sign_in(&mut self, cx: &mut Context<Self>) {
        let waiting = matches!(
            self.session.mcp_sign_in_state(),
            Some(sign_in) if sign_in.step == McpSignInStep::Waiting
        );
        if !waiting {
            self.mcp._poll = None;
            return;
        }
        if self.mcp._poll.is_some() {
            return;
        }
        self.mcp._poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SIGN_IN_POLL).await;
                let asked = this
                    .update(cx, |this, _| this.session.poll_mcp(Instant::now()))
                    .unwrap_or(false);
                if !asked {
                    break;
                }
            }
            this.update(cx, |this, _| this.mcp._poll = None).ok();
        }));
    }

    /// Asks the chat's agent to sign in to `server` (Sign In).
    pub fn sign_in_to_mcp(&mut self, server: &str, cx: &mut Context<Self>) {
        self.session.mcp_sign_in(server);
        self.watch_sign_in(cx);
        cx.notify();
    }

    /// Asks Claude Code to forget its sign-in to `server` (Sign Out of Claude Code).
    pub fn sign_out_of_mcp(&mut self, server: &str, cx: &mut Context<Self>) {
        self.session.mcp_sign_out(server);
        cx.notify();
    }

    /// The servers this chat's agent was given, as it was given them.
    pub fn mcp_given_servers(&self) -> Vec<McpServer> {
        self.session.mcp().servers.clone()
    }

    /// Glint's servers this chat's agent was not given, each with why.
    pub fn mcp_not_given(&self) -> Vec<glint_agent::mcp::handover::NotGiven> {
        self.session.mcp_not_given()
    }

    /// What this chat's agent last reported about its MCP servers.
    pub fn mcp_statuses(&self) -> Vec<glint_agent::mcp::status::ServerStatus> {
        self.session.mcp_statuses()
    }

    /// Shows MCP statuses, a sign-in waiting and a question as an agent would send them,
    /// with no CLI running (screenshots and tests).
    pub fn stand_in_mcp(
        &mut self,
        statuses: Vec<ServerStatus>,
        waiting_for: Option<&str>,
        question: Option<McpQuestion>,
        cx: &mut Context<Self>,
    ) {
        self.session.stand_in_mcp(statuses, waiting_for, question);
        cx.notify();
    }

    /// Shows `servers` as expired in this chat, with no agent running (glint-shot scenes).
    pub fn stand_in_expired(&mut self, servers: Vec<String>, cx: &mut Context<Self>) {
        self.session.stand_in_expired(servers);
        cx.notify();
    }

    /// Stops waiting for a sign-in (Cancel).
    pub fn cancel_mcp_sign_in(&mut self, cx: &mut Context<Self>) {
        self.session.mcp_cancel_sign_in();
        self.mcp._poll = None;
        cx.notify();
    }

    /// Puts the sign-in card of `server` away for this chat (Not Now).
    pub fn not_now_mcp(&mut self, server: &str, cx: &mut Context<Self>) {
        if !self.mcp.not_now.iter().any(|name| name == server) {
            self.mcp.not_now.push(server.to_owned());
        }
        cx.notify();
    }

    /// Answers the question the card shows.
    pub fn answer_mcp_question(&mut self, answer: Answer, cx: &mut Context<Self>) {
        let Some(question) = self
            .session
            .thread()
            .pending_mcp_questions()
            .first()
            .cloned()
        else {
            return;
        };
        self.session
            .answer_mcp_question(&question.request_id, &answer);
        self.mcp.form = None;
        cx.notify();
    }

    /// What the MCP cards said, as last drawn (tests).
    pub fn mcp_cards(&self) -> &[CardText] {
        &self.mcp.said
    }

    // ----- what the chat shows -----

    /// The servers of Glint's list in this chat, for the "+" menu: each with whether it
    /// is on for the chat, its status, and why it is not given.
    pub fn mcp_menu_rows(&self, cx: &App) -> Vec<McpRow> {
        let locale = glint_ui::locale(cx);
        let config = mcp::config(cx);
        let agent = self.session.agent();
        let statuses = self.session.mcp_statuses();
        let not_given = self.session.mcp_not_given();
        let mut names: Vec<McpServer> = config.servers;
        for (server, choice) in self.project_mcp_servers(cx) {
            if choice == ProjectChoice::Allowed {
                names.retain(|yours| yours.name != server.name);
                names.push(server);
            }
        }
        names
            .into_iter()
            .map(|server| {
                let on = !self.mcp.off.contains(&server.name);
                let agent_name = mcp_agent_name(&server.name);
                let status = statuses
                    .iter()
                    .find(|status| status.scope == Scope::Glint && status.name == agent_name)
                    .cloned();
                let why = not_given
                    .iter()
                    .find(|missing| missing.server == server.name || missing.server == agent_name)
                    .cloned();
                // Glint signs in for every agent: the row says where that stands, whatever the
                // agent.
                let reported = status
                    .as_ref()
                    .is_some_and(|status| status.state == State::NeedsSignIn);
                let sign_in = mcp::sign_in_status(&server, reported, cx);
                let label = match (&status, &why) {
                    _ if !on => "Off".to_owned(),
                    (_, Some(why)) => why.reason.clone(),
                    _ if sign_in == Some(mcp::SignInStatus::SigningIn) => {
                        mcp::sign_in_label(mcp::SignInStatus::SigningIn, locale)
                    }
                    _ if sign_in == Some(mcp::SignInStatus::NeedsSignIn) => {
                        mcp::sign_in_label(mcp::SignInStatus::NeedsSignIn, locale)
                    }
                    (Some(status), None) => status.label(agent.product()),
                    _ if sign_in == Some(mcp::SignInStatus::SignedIn) => {
                        mcp::sign_in_label(mcp::SignInStatus::SignedIn, locale)
                    }
                    (None, None) => "Starts with the chat".to_owned(),
                };
                McpRow {
                    name: server.name.clone(),
                    on,
                    state: status.map(|status| status.state),
                    label,
                    not_given: why,
                    sign_in,
                    server,
                }
            })
            .collect()
    }

    /// The agent's own servers, as it reports them: shown after Glint's, with no switch.
    pub fn agent_mcp_servers(&self) -> Vec<ServerStatus> {
        self.session
            .mcp_statuses()
            .into_iter()
            .filter(|status| status.scope != Scope::Glint)
            .collect()
    }

    /// The "+" menu's MCP Servers submenu.
    pub(super) fn mcp_submenu(
        this: gpui_kit::WeakEntity<Self>,
        rows: Vec<McpRow>,
        own: Vec<ServerStatus>,
        agent: glint_agent::Agent,
        menu: glint_kit::menu::PopupMenu,
        locale: glint_l10n::Locale,
    ) -> glint_kit::menu::PopupMenu {
        use glint_kit::menu::PopupMenuItem;
        let mut menu = menu;
        if rows.is_empty() && own.is_empty() {
            menu = menu
                .item(PopupMenuItem::label(glint_l10n::tr!(
                    locale,
                    "No MCP servers yet."
                )))
                .item(
                    PopupMenuItem::new(glint_l10n::tr!(locale, "Add Server…")).on_click({
                        let this = this.clone();
                        move |_, _, cx| {
                            this.update(cx, |_, cx| cx.emit(AgentEvent::McpAddServer))
                                .ok();
                        }
                    }),
                )
                .item(
                    PopupMenuItem::new(glint_l10n::tr!(locale, "Import…")).on_click({
                        let this = this;
                        move |_, _, cx| {
                            this.update(cx, |_, cx| cx.emit(AgentEvent::McpImportServers))
                                .ok();
                        }
                    }),
                );
            return menu;
        }
        for row in rows {
            let name = row.name.clone();
            let toggle = this.clone();
            let dimmed = row.not_given.is_some() && row.on;
            let label = row.label.clone();
            let title = row.name.clone();
            let state = row.state.clone();
            menu = menu.item(
                PopupMenuItem::element(move |_, cx| {
                    let t = glint_theme::theme(cx);
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .min_w(px(220.))
                        .child(
                            div()
                                .flex_1()
                                .when(dimmed, |title| title.text_color(t.text.faint))
                                .child(title.clone()),
                        )
                        .child(status_dot(state.as_ref(), t))
                        .child(glint_ui::menu::note(label.clone(), cx))
                })
                .checked(row.on)
                .on_click(move |_, _, cx| {
                    toggle
                        .update(cx, |view, cx| view.toggle_mcp_for_chat(&name, cx))
                        .ok();
                }),
            );
            if row.on && row.sign_in == Some(mcp::SignInStatus::NeedsSignIn) {
                let server = row.server.clone();
                menu = menu.item(
                    PopupMenuItem::new(glint_l10n::tr!(
                        locale,
                        "Sign In to {server}",
                        server = row.name
                    ))
                    .on_click(move |_, _, cx| mcp::start_sign_in(&server, cx)),
                );
                let server = row.name;
                let token = this.clone();
                menu = menu.item(
                    PopupMenuItem::new(glint_l10n::tr!(locale, "Use a Token…")).on_click(
                        move |_, _, cx| {
                            token
                                .update(cx, |_, cx| {
                                    cx.emit(AgentEvent::McpUseToken(server.clone()))
                                })
                                .ok();
                        },
                    ),
                );
            }
        }
        if !own.is_empty() {
            let own_label = glint_l10n::tr!(locale, "{agent}'s own", agent = agent.product());
            menu = menu.separator().item(PopupMenuItem::label(own_label));
            for status in own {
                let label = status.label(agent.product());
                let title = status.name.clone();
                let state = status.state;
                menu = menu.item(
                    PopupMenuItem::element(move |_, cx| {
                        let t = glint_theme::theme(cx);
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .min_w(px(220.))
                            .child(div().flex_1().child(title.clone()))
                            .child(status_dot(Some(&state), t))
                            .child(glint_ui::menu::note(label.clone(), cx))
                    })
                    .disabled(true),
                );
            }
        }
        if agent.speaks_acp() {
            menu = menu.separator().item(PopupMenuItem::label(glint_l10n::tr!(
                locale,
                "{agent} uses all of a server's tools.",
                agent = agent.product()
            )));
        }
        menu.separator()
            .item(
                PopupMenuItem::new(glint_l10n::tr!(locale, "Manage MCP Servers…")).on_click({
                    let this = this;
                    move |_, _, cx| {
                        this.update(cx, |_, cx| cx.emit(AgentEvent::McpShowServers))
                            .ok();
                    }
                }),
            )
            // A long list scrolls rather than run over the status bar.
            .max_h(px(420.))
            .scrollable(true)
    }

    /// Whether a card about MCP servers shows above the field.
    pub(super) fn offers_mcp_card(&self, cx: &App) -> bool {
        !self.session.thread().pending_mcp_questions().is_empty()
            || self.mcp_sign_in_card(cx).is_some()
            || self
                .project_mcp_servers(cx)
                .iter()
                .any(|(_, choice)| *choice == ProjectChoice::Waiting)
    }

    /// The sign-in card this chat shows, if any: an ACP chat whose sign-in was refreshed since it
    /// started (Restart Chat), else a sign-in running, else the first of its servers that needs a
    /// sign-in and was not put away for the chat.
    pub fn mcp_sign_in_card(&self, cx: &App) -> Option<SignInCard> {
        let sign_ins = mcp::sign_ins(cx);
        // ACP agents report no server status, so the token handed to the session running
        // out is what says the chat lost access (the owner, 2026-12-16).
        let now = mcp::now_seconds();
        let expired = self
            .session
            .mcp_replaced_headers()
            .into_iter()
            .find(|(name, given)| {
                !self.mcp.not_now.contains(name)
                    && given
                        .as_deref()
                        .is_none_or(|header| sign_ins.header_expired(header, now))
            });
        if let Some((name, _)) = expired {
            return Some(SignInCard::Expired(name));
        }
        let acp = self.session.agent().speaks_acp();
        let rows: Vec<McpRow> = self
            .mcp_menu_rows(cx)
            .into_iter()
            .filter(|row| row.on && row.not_given.is_none())
            .collect();
        if let Some(row) = rows
            .iter()
            .find(|row| row.sign_in == Some(mcp::SignInStatus::SigningIn))
        {
            return Some(SignInCard::Waiting(row.server.clone()));
        }
        let needs = |server: McpServer| {
            let address = mcp::sign_in_address(&server);
            let again = address
                .as_ref()
                .is_some_and(|address| sign_ins.lost.contains(address));
            let error = address.and_then(|address| sign_ins.errors.get(&address).cloned());
            SignInCard::Needs {
                server,
                again,
                error,
            }
        };
        // What the agent reports first: the server of Glint's list it names, with Glint's own Sign
        // In.
        let reported = self.session.mcp_statuses().into_iter().find(|status| {
            status.scope == Scope::Glint
                && status.state == State::NeedsSignIn
                && !self.mcp.not_now.contains(&status.name)
                && !self.mcp.off.contains(&status.name)
        });
        if let Some(status) = reported {
            let config = mcp::config(cx);
            let server = rows
                .iter()
                .map(|row| &row.server)
                .chain(config.servers.iter())
                .chain(config.disabled.iter())
                .find(|server| mcp_agent_name(&server.name) == status.name)
                .cloned()
                .unwrap_or_else(|| McpServer::local(&status.name, "", &[]));
            return Some(needs(server));
        }
        // Then what Glint knows: a sign-in lost or failed; for an ACP agent, which cannot
        // sign in itself, any server that signs in with OAuth.
        rows.into_iter().find_map(|row| {
            if row.sign_in != Some(mcp::SignInStatus::NeedsSignIn)
                || self.mcp.not_now.contains(&row.name)
            {
                return None;
            }
            let address = mcp::sign_in_address(&row.server)?;
            let asks = sign_ins.lost.contains(&address)
                || sign_ins.errors.contains_key(&address)
                || (acp && row.server.sign_in == Some(glint_agent::mcp::SignIn::Oauth));
            asks.then(|| needs(row.server))
        })
    }

    /// Restart Chat: the ACP agent starts again with the sign-in as it is now, continuing the
    /// conversation.
    pub fn restart_for_sign_in(&mut self, cx: &mut Context<Self>) {
        self.session.restart_acp();
        cx.notify();
    }

    /// The cards about MCP servers: a server's question first (the turn waits on it),
    /// then a sign-in, then the project's servers waiting for an answer.
    pub(super) fn render_mcp_cards(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut cards = Vec::new();
        let mut said = Vec::new();
        if let Some(question) = self
            .session
            .thread()
            .pending_mcp_questions()
            .first()
            .cloned()
        {
            let (card, text) = self.render_question_card(&question, window, cx);
            cards.push(card);
            said.push(text);
        } else {
            self.mcp.form = None;
        }
        if let Some(sign_in) = self.mcp_sign_in_card(cx) {
            let (card, text) = self.render_sign_in_card(sign_in, cx);
            cards.push(card);
            said.push(text);
        }
        let waiting: Vec<McpServer> = self
            .project_mcp_servers(cx)
            .into_iter()
            .filter(|(_, choice)| *choice == ProjectChoice::Waiting)
            .map(|(server, _)| server)
            .collect();
        if !waiting.is_empty() {
            let (card, text) = self.render_project_card(&waiting, cx);
            cards.push(card);
            said.push(text);
        }
        self.mcp.said = said;
        cards
    }

    fn render_sign_in_card(
        &self,
        sign_in: SignInCard,
        cx: &mut Context<Self>,
    ) -> (AnyElement, CardText) {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let mut card = Card::new(&t);
        match sign_in {
            SignInCard::Waiting(server) => {
                let address = mcp::sign_in_address(&server).unwrap_or_default();
                let name = server.name;
                card = card
                    .title(
                        IconName::Clock,
                        glint_l10n::tr!(locale, "Waiting for {server}…", server = name),
                    )
                    .text(glint_l10n::tr!(
                        locale,
                        "Finish signing in to {server} in your browser.",
                        server = name
                    ))
                    .button(
                        glint_l10n::tr!(locale, "Cancel"),
                        Button::new("agent-mcp-sign-in-cancel")
                            .outline()
                            .small()
                            .on_click(move |_, _, cx| mcp::cancel_sign_in(&address, cx)),
                    );
            }
            SignInCard::Expired(name) => {
                let not_now = name.clone();
                card = card
                    .title(
                        IconName::Lock,
                        glint_l10n::tr!(
                            locale,
                            "{server}'s sign-in expired in this chat",
                            server = name
                        ),
                    )
                    .text(
                        glint_l10n::tr!(
                            locale,
                            "Restart the chat to use the new sign-in. The conversation stays."
                        )
                        .to_owned(),
                    )
                    .button(
                        glint_l10n::tr!(locale, "Restart Chat"),
                        Button::new("agent-mcp-restart-chat")
                            .primary()
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| this.restart_for_sign_in(cx))),
                    )
                    .button(
                        glint_l10n::tr!(locale, "Not Now"),
                        Button::new("agent-mcp-not-now").outline().small().on_click(
                            cx.listener(move |this, _, _, cx| this.not_now_mcp(&not_now, cx)),
                        ),
                    );
            }
            SignInCard::Needs {
                server,
                again,
                error,
            } => {
                let name = server.name.clone();
                card = card
                    .title(
                        IconName::Lock,
                        if again {
                            glint_l10n::tr!(
                                locale,
                                "{server} needs you to sign in again",
                                server = name
                            )
                        } else {
                            glint_l10n::tr!(locale, "{server} needs you to sign in", server = name)
                        },
                    )
                    .text(glint_l10n::tr!(locale, "One sign-in serves every agent.").to_owned());
                if let Some(why) = error {
                    card = card.error(glint_l10n::tr!(
                        locale,
                        "Could not sign in to {server}: {why}",
                        server = name,
                        why = why
                    ));
                }
                let (not_now, token) = (name.clone(), name);
                card = card
                    .button(
                        glint_l10n::tr!(locale, "Sign In"),
                        Button::new("agent-mcp-sign-in")
                            .primary()
                            .small()
                            .on_click(move |_, _, cx| mcp::start_sign_in(&server, cx)),
                    )
                    .button(
                        glint_l10n::tr!(locale, "Use a Token…"),
                        Button::new("agent-mcp-use-token")
                            .outline()
                            .small()
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(AgentEvent::McpUseToken(token.clone()))
                            })),
                    )
                    .button(
                        glint_l10n::tr!(locale, "Not Now"),
                        Button::new("agent-mcp-not-now").outline().small().on_click(
                            cx.listener(move |this, _, _, cx| this.not_now_mcp(&not_now, cx)),
                        ),
                    );
            }
        }
        let mut said = card.said().clone();
        said.id = "agent-mcp-sign-in";
        (card.into_element("agent-mcp-sign-in"), said)
    }

    fn render_project_card(
        &self,
        waiting: &[McpServer],
        cx: &mut Context<Self>,
    ) -> (AnyElement, CardText) {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let config = mcp::config(cx);
        let title = glint_l10n::trn!(
            locale,
            waiting.len(),
            "This project adds {n} MCP server",
            "This project adds {n} MCP servers",
            n = waiting.len()
        );
        let mut card = Card::new(&t).title(IconName::Server, title);
        for server in waiting {
            let mut lines = vec![mcp::runs(server)];
            if let Some(reads) = mcp::reads(server) {
                lines.push(reads);
            }
            let replaces = handover::replaced(server, &config.servers).map(|yours| {
                glint_l10n::tr!(
                    locale,
                    "Replaces your {name} ({runs})",
                    name = yours.name,
                    runs = mcp::runs(yours)
                )
            });
            let (allow, deny) = (server.name.clone(), server.name.clone());
            let row = div()
                .debug_selector({
                    let name = server.name.clone();
                    move || format!("agent-mcp-project-{name}")
                })
                .flex()
                .items_start()
                .gap(px(8.))
                .py(px(4.))
                .border_t_1()
                .border_color(t.border.subtle)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_color(t.text.primary)
                                .font_weight(FontWeight::MEDIUM)
                                .child(server.name.clone()),
                        )
                        .children(lines.iter().map(|line| {
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(t.font.ui_size_sm)
                                .text_color(t.text.muted)
                                .child(line.clone())
                        }))
                        .children(replaces.clone().map(|replaces| {
                            div()
                                .min_w_0()
                                .text_size(t.font.ui_size_sm)
                                .text_color(t.status.warning)
                                .child(replaces)
                        })),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .gap(px(6.))
                        .child(
                            Button::new(gpui_kit::SharedString::from(format!(
                                "agent-mcp-allow-{}",
                                server.name
                            )))
                            .primary()
                            .small()
                            .label(glint_l10n::tr!(locale, "Allow"))
                            .on_click(cx.listener(
                                move |this, _, _, cx| this.answer_project_server(&allow, true, cx),
                            )),
                        )
                        .child(
                            Button::new(gpui_kit::SharedString::from(format!(
                                "agent-mcp-deny-{}",
                                server.name
                            )))
                            .outline()
                            .small()
                            .label(glint_l10n::tr!(locale, "Don't Allow"))
                            .on_click(cx.listener(
                                move |this, _, _, cx| this.answer_project_server(&deny, false, cx),
                            )),
                        ),
                );
            card = card.row(server.name.clone(), lines, replaces, row);
        }
        let mut said = card.said().clone();
        said.id = "agent-mcp-project";
        said.buttons.push("Allow".into());
        said.buttons.push("Don't Allow".into());
        (card.into_element("agent-mcp-project"), said)
    }

    fn render_question_card(
        &mut self,
        question: &McpQuestion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, CardText) {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let mut card = Card::new(&t)
            .title(
                IconName::MessageCircle,
                glint_l10n::tr!(locale, "{server} asks", server = question.server),
            )
            .text(question.message.clone());
        match &question.kind {
            QuestionKind::Url(url) => {
                let host = glint_agent::http::host(url).unwrap_or_else(|| url.clone());
                let open = url.clone();
                card = card
                    .text(glint_l10n::tr!(locale, "Opens {host}", host = host))
                    .button(
                        glint_l10n::tr!(locale, "Open"),
                        Button::new("agent-mcp-question-open")
                            .primary()
                            .small()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if mcp::is_web_page(&open) {
                                    cx.open_url(&open);
                                }
                                this.answer_mcp_question(Answer::Accept(Map::new()), cx);
                            })),
                    )
                    .button(
                        glint_l10n::tr!(locale, "Decline"),
                        Button::new("agent-mcp-question-decline")
                            .outline()
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.answer_mcp_question(Answer::Decline, cx)
                            })),
                    );
            }
            QuestionKind::Form(fields) => {
                self.ensure_form(question, window, cx);
                for (ix, field) in fields.iter().enumerate() {
                    let label = if field.required {
                        format!("{} *", field.title)
                    } else {
                        field.title.clone()
                    };
                    let input = self.form_field(ix, &field.kind, &label, cx);
                    // A yes-or-no field says its title beside its box.
                    let boolean = matches!(field.kind, FieldKind::Bool);
                    let mut row = Field::new().child(input);
                    if !boolean {
                        row = row.label(FieldLabel::new().child(label.clone()));
                    }
                    if let Some(description) = field.description.clone() {
                        row = row.description(FieldDescription::new().child(description));
                    }
                    card = card.row(label, Vec::new(), None, row);
                }
                if let Some(wrong) = self.mcp.form.as_ref().and_then(|form| form.wrong.clone()) {
                    card = card.error(wrong);
                }
                card = card
                    .button(
                        glint_l10n::tr!(locale, "Submit"),
                        Button::new("agent-mcp-question-submit")
                            .primary()
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| this.submit_mcp_form(cx))),
                    )
                    .button(
                        glint_l10n::tr!(locale, "Decline"),
                        Button::new("agent-mcp-question-decline")
                            .outline()
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.answer_mcp_question(Answer::Decline, cx)
                            })),
                    )
                    .button(
                        glint_l10n::tr!(locale, "Cancel"),
                        Button::new("agent-mcp-question-cancel")
                            .outline()
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.answer_mcp_question(Answer::Cancel, cx)
                            })),
                    );
            }
        }
        let mut said = card.said().clone();
        said.id = "agent-mcp-question";
        (card.into_element("agent-mcp-question"), said)
    }

    /// Makes the form's fields for `question`, once.
    fn ensure_form(&mut self, question: &McpQuestion, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .mcp
            .form
            .as_ref()
            .is_some_and(|form| form.request_id == question.request_id)
        {
            return;
        }
        let QuestionKind::Form(fields) = &question.kind else {
            return;
        };
        let fields = fields
            .iter()
            .map(|field| {
                let default = field.default.clone();
                match &field.kind {
                    FieldKind::Bool => {
                        FieldInput::Bool(default.and_then(|v| v.as_bool()).unwrap_or(false))
                    }
                    FieldKind::Choice(_) => {
                        FieldInput::Choice(default.and_then(|v| v.as_str().map(str::to_owned)))
                    }
                    FieldKind::Text | FieldKind::Number { .. } => {
                        let text = match default {
                            Some(Value::String(text)) => text,
                            Some(Value::Number(number)) => number.to_string(),
                            _ => String::new(),
                        };
                        FieldInput::Text(
                            cx.new(|cx| InputState::new(window, cx).default_value(text)),
                        )
                    }
                }
            })
            .collect();
        self.mcp.form = Some(QuestionForm {
            request_id: question.request_id.clone(),
            fields,
            wrong: None,
        });
    }

    fn form_field(
        &self,
        ix: usize,
        kind: &FieldKind,
        label: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(input) = self.mcp.form.as_ref().and_then(|form| form.fields.get(ix)) else {
            return div().into_any_element();
        };
        match (input, kind) {
            (FieldInput::Text(state), _) => Input::new(state).w_full().into_any_element(),
            (FieldInput::Bool(value), _) => Checkbox::new(("agent-mcp-field", ix))
                .label(label.to_owned())
                .checked(*value)
                .on_change(cx.listener(move |this, checked: &bool, _, cx| {
                    if let Some(FieldInput::Bool(value)) = this
                        .mcp
                        .form
                        .as_mut()
                        .and_then(|form| form.fields.get_mut(ix))
                    {
                        *value = *checked;
                    }
                    cx.notify();
                }))
                .into_any_element(),
            (FieldInput::Choice(picked), FieldKind::Choice(options)) => div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .children(options.iter().enumerate().map(|(n, (value, label))| {
                    let value = value.clone();
                    let chosen = picked.as_deref() == Some(value.as_str());
                    let button = Button::new(("agent-mcp-choice", ix * 100 + n))
                        .outline()
                        .small()
                        .label(label.clone())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(FieldInput::Choice(picked)) = this
                                .mcp
                                .form
                                .as_mut()
                                .and_then(|form| form.fields.get_mut(ix))
                            {
                                *picked = Some(value.clone());
                            }
                            cx.notify();
                        }));
                    if chosen { button.primary() } else { button }
                }))
                .into_any_element(),
            _ => div().into_any_element(),
        }
    }

    /// Submit: the form's values, as the schema types them. A required field left empty
    /// keeps the card, saying so.
    fn submit_mcp_form(&mut self, cx: &mut Context<Self>) {
        let Some(question) = self
            .session
            .thread()
            .pending_mcp_questions()
            .first()
            .cloned()
        else {
            return;
        };
        let QuestionKind::Form(fields) = &question.kind else {
            return;
        };
        let Some(form) = &self.mcp.form else {
            return;
        };
        let mut content = Map::new();
        let mut wrong = None;
        for (field, input) in fields.iter().zip(&form.fields) {
            let value = match (input, &field.kind) {
                (FieldInput::Text(state), FieldKind::Number { integer }) => {
                    let text = state.read(cx).value().trim().to_owned();
                    if text.is_empty() {
                        None
                    } else {
                        let number = if *integer {
                            text.parse::<i64>().ok().map(Value::from)
                        } else {
                            text.parse::<f64>().ok().map(Value::from)
                        };
                        if number.is_none() {
                            wrong = Some(format!("{} is not a number", field.title));
                            break;
                        }
                        number
                    }
                }
                (FieldInput::Text(state), _) => {
                    let text = state.read(cx).value().to_string();
                    (!text.is_empty()).then_some(Value::String(text))
                }
                (FieldInput::Bool(value), _) => Some(Value::Bool(*value)),
                (FieldInput::Choice(picked), _) => picked.clone().map(Value::String),
            };
            match value {
                Some(value) => {
                    content.insert(field.name.clone(), value);
                }
                None if field.required => {
                    wrong = Some(format!("{} is required", field.title));
                    break;
                }
                None => {}
            }
        }
        if let Some(wrong) = wrong {
            if let Some(form) = self.mcp.form.as_mut() {
                form.wrong = Some(wrong);
            }
            cx.notify();
            return;
        }
        self.answer_mcp_question(Answer::Accept(content), cx);
    }
}

/// What a chat's sign-in card is about.
#[derive(Clone, Debug, PartialEq)]
pub enum SignInCard {
    /// Glint is signing in to the server: Waiting… with Cancel.
    Waiting(McpServer),
    /// The server needs a sign-in.
    Needs {
        /// The server, as Glint's list has it.
        server: McpServer,
        /// Its sign-in could not be kept fresh: "needs you to sign in again".
        again: bool,
        /// Why the last sign-in failed.
        error: Option<String>,
    },
    /// An ACP chat holds a sign-in refreshed since it started (its name): Restart Chat.
    Expired(String),
}

/// A row of the "+" menu's MCP Servers submenu.
#[derive(Clone, Debug, PartialEq)]
pub struct McpRow {
    /// The server's name in Glint's list.
    pub name: String,
    /// Whether it is on for this chat (the tick).
    pub on: bool,
    /// What the agent reported, if it did.
    pub state: Option<State>,
    /// The words at the right: its status, or why it is not given.
    pub label: String,
    /// Why it is not given, when it is not (the row is dimmed).
    pub not_given: Option<NotGiven>,
    /// Where Glint's sign-in to it stands, for a server Glint signs in to.
    pub sign_in: Option<mcp::SignInStatus>,
    /// The server, as Glint's list has it (Sign In starts from it).
    pub server: McpServer,
}

/// The name every agent knows a server of Glint's list by.
fn mcp_agent_name(name: &str) -> String {
    glint_agent::mcp::agent_name(name)
}

/// A status as a dot: green connected, amber starting or needing a sign-in, red failed,
/// grey otherwise.
fn status_dot(state: Option<&State>, t: &glint_theme::Theme) -> AnyElement {
    let color = match state {
        Some(State::Connected) => t.status.success,
        Some(State::Starting | State::NeedsSignIn) => t.status.warning,
        Some(State::Failed(_)) => t.status.error,
        _ => t.text.faint,
    };
    div()
        .flex_none()
        .size(px(6.))
        .rounded_full()
        .bg(color)
        .into_any_element()
}
