//! Getting the chat's added agent ready: how it starts is found in the background
//! ([`agents::Preparation`]); what it lacks — Node.js, uv, its program, a build for this system,
//! the ACP registry — is a card above the field, laid out as the install card. A build is
//! downloaded only when the person asks (Download, or a message sent: it waits for the build);
//! picking an agent downloads nothing.

use glint_agent::Agent;
use glint_agent::acp::install::{self, Download, Hold, Outcome};
use glint_agent::acp::launch::{self, Missing, Via};
use glint_agent::acp::prepare;
use glint_agent::{Attachment, http};
use glint_kit::button::{Button, ButtonSize};
use glint_kit::progress::Progress;
use glint_platform::error::Shared;
use glint_ui::Says as _;
use glint_ui::{IconName, icon};
use gpui_kit::{
    AnyElement, AppContext as _, Context, InteractiveElement, IntoElement, ParentElement,
    SharedString, Styled, Task, div, px,
};

use super::AgentView;
use glint_tools::agents;

/// Where the chat's added agent stands.
#[derive(Default)]
pub(super) struct Readiness {
    /// What it lacks, after the last look.
    missing: Option<Missing>,
    /// Why the registry could not be read now (a kept copy may have served).
    registry_error: Option<Shared<glint_agent::registry::Error>>,
    /// `glint.agent.registry` is `""`.
    registry_off: bool,
    /// Looking at how it starts, in the background.
    looking: Option<Task<()>>,
    /// Its build, downloading.
    download: Option<Download>,
    /// Why the last download did not finish.
    failed: Option<String>,
    /// Messages sent before the agent was ready, in order: they go once it
    /// is. Stop keeps them; picking another agent puts them back in the field. They
    /// wait for the folder's trust too (see `trust.rs`).
    pub(super) waiting: Vec<(String, Vec<Attachment>)>,
    /// The size of the build the agent lacks, as its server gives it.
    size: Option<u64>,
    /// Asking the server for that size.
    sizing: Option<Task<()>>,
    /// Keeps the build's folder while this chat runs it.
    hold: Option<Hold>,
    /// Its start was noted (Past Chats then asks it for its chats).
    noted: bool,
    /// What the card said when it was last drawn.
    said: Option<CardText>,
    /// The person asked for the agent's build (it was just added from the
    /// registry): a build it lacks is downloaded once known.
    download_asked: bool,
}

/// What a card above the field says: its title, its sentences and its
/// buttons' labels, in order (tests read it).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CardText {
    /// The card's id (`agent-ready`, `agent-ready-download`, …).
    pub id: &'static str,
    /// Its title.
    pub title: String,
    /// Its sentences, and a command it shows.
    pub lines: Vec<String>,
    /// Its buttons' labels.
    pub buttons: Vec<String>,
}

impl CardText {
    /// Whether the title or a sentence holds `text`.
    pub fn says(&self, text: &str) -> bool {
        self.title.contains(text) || self.lines.iter().any(|line| line.contains(text))
    }
}

/// A megabyte, for the download card.
const MB: u64 = 1024 * 1024;

impl AgentView {
    /// What the chat's added agent lacks, after the last look (tests).
    pub fn lacks(&self) -> Option<&Missing> {
        self.ready.missing.as_ref()
    }

    /// Whether the chat's agent is downloading its build (tests).
    pub fn is_downloading(&self) -> bool {
        self.ready.download.is_some()
    }

    /// What the card about the chat's added agent says, as last drawn; `None`
    /// when there is no card (tests).
    pub fn ready_card(&self) -> Option<&CardText> {
        self.ready
            .said
            .as_ref()
            .filter(|_| self.offers_ready_card())
    }

    /// Shows `missing` as what the chat's added agent lacks, as if the chat
    /// had found it (screenshots and tests; a chat finds it by itself).
    pub fn show_lacking(&mut self, missing: Missing, cx: &mut Context<Self>) {
        self.ready.missing = Some(missing);
        cx.notify();
    }

    /// The message waiting for the agent to be ready (tests).
    pub fn waiting_message(&self) -> Option<&str> {
        self.ready.waiting.first().map(|(text, _)| text.as_str())
    }

    /// Whether `text` is among the messages waiting for the agent to be ready, or for the folder's
    /// trust, or for a snapshot of the chat's worktree.
    pub(super) fn holds_message(&self, text: &str) -> bool {
        self.ready
            .waiting
            .iter()
            .any(|(waiting, _)| waiting == text)
            || self.waits_for_snapshot(text)
    }

    /// Starts over for a newly picked agent. Messages that waited for the
    /// last one go back to the field, not to another agent.
    pub(super) fn forget_readiness(&mut self, cx: &mut Context<Self>) {
        self.take_waiting_back(cx);
        self.ready = Readiness::default();
    }

    /// Puts the messages that waited for the agent back into the field.
    pub(super) fn take_waiting_back(&mut self, cx: &mut Context<Self>) {
        for (text, attachments) in std::mem::take(&mut self.ready.waiting) {
            self.attachments.extend(attachments);
            self.back_to_field(&text, cx);
        }
    }

    /// Puts a message that did not go into the field, after any that came back before it.
    pub(super) fn back_to_field(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(text) = self.words_back(text, cx) else {
            return;
        };
        self.draft_back = Some(match self.draft_back.take() {
            Some(before) => format!("{before}\n\n{text}"),
            None => text,
        });
    }

    /// Finds how the chat's added agent starts, in the background, unless it
    /// is known or being found. Nothing is downloaded.
    pub(super) fn get_ready(&mut self, cx: &mut Context<Self>) {
        let agent = self.session.agent();
        if self.session.can_start() || self.ready.looking.is_some() {
            return;
        }
        let Some(preparation) = agents::preparation(agent, cx) else {
            return;
        };
        let found = cx.background_spawn(async move { preparation.prepare() });
        self.ready.looking = Some(cx.spawn(async move |this, cx| {
            let prepared = found.await;
            this.update(cx, |this, cx| {
                this.ready.looking = None;
                // Another agent was picked meanwhile.
                if this.session.agent() != agent {
                    return;
                }
                this.ready.registry_error = prepared.registry_error;
                this.ready.registry_off = prepared.registry_off;
                match prepared.launch {
                    Ok(launch) => {
                        this.ready.missing = None;
                        if let Via::Build { version, folder } = &launch.via {
                            this.ready.hold = Some(install::hold(folder));
                            if let Some((folders, _)) = agents::places(cx) {
                                let (id, keep) = (agent.as_str().to_string(), version.clone());
                                std::thread::spawn(move || {
                                    install::remove_older(&folders.cache, &id, &keep)
                                });
                            }
                        }
                        this.session.set_launch(launch);
                        // Each with its own attachments; what the field holds
                        // for the next message stays there.
                        let field = std::mem::take(&mut this.attachments);
                        for (text, attachments) in std::mem::take(&mut this.ready.waiting) {
                            this.attachments = attachments;
                            this.send(&text, cx);
                        }
                        this.attachments = field;
                    }
                    Err(missing) => {
                        let download = matches!(missing, Missing::Download { .. });
                        if let Missing::Download { build, .. } = &missing {
                            this.ask_size(build.archive.clone(), cx);
                        }
                        this.ready.missing = Some(missing);
                        // A message sent, or the agent just added, asks for
                        // the build.
                        if download && (!this.ready.waiting.is_empty() || this.ready.download_asked)
                        {
                            this.start_download(cx);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Gets the chat's added agent ready and downloads the build it lacks:
    /// the agent was just added from the ACP registry, which asks for it.
    pub fn get_ready_with_download(&mut self, cx: &mut Context<Self>) {
        self.ready.download_asked = true;
        if matches!(self.ready.missing, Some(Missing::Download { .. })) {
            self.start_download(cx);
        } else {
            self.get_ready(cx);
        }
    }

    /// Shows what the chat's added agent lacks as far as the disk says,
    /// asking nothing of the network (a chat that came back at startup).
    pub(super) fn look_on_disk(&mut self, cx: &mut Context<Self>) {
        let agent = self.session.agent();
        let Some(preparation) = agents::preparation(agent, cx) else {
            return;
        };
        let found = cx.background_spawn(async move { preparation.status() });
        self.ready.looking = Some(cx.spawn(async move |this, cx| {
            let status = found.await;
            this.update(cx, |this, cx| {
                this.ready.looking = None;
                if this.session.agent() == agent
                    && let Err(missing) = status
                {
                    this.ready.missing = Some(missing);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Holds a message sent before the chat's agent can start: it goes once
    /// it can, and asks for the build if one is missing. `false`: nothing to
    /// wait for.
    pub(super) fn hold_message(
        &mut self,
        text: &str,
        attachments: Vec<Attachment>,
        cx: &mut Context<Self>,
    ) -> bool {
        // An ACP agent starts only in a trusted folder: the message waits for Trust Folder
        // (the card says so), or for the answer of whether the folder is trusted. A past
        // chat that waits for it comes back first: the message continues it, after those
        // that waited with it, also while it is being read back.
        let behind_others = self.opening.is_some() && !self.ready.waiting.is_empty();
        if !self.may_start(self.session.agent(), cx) || self.reopen_pending() || behind_others {
            self.ready.waiting.push((text.to_string(), attachments));
            cx.notify();
            return true;
        }
        if self.session.can_start() || !matches!(self.session.agent(), Agent::Added(_)) {
            return false;
        }
        // Its agent was removed while the chat had not started it: nothing
        // starts, the message goes back to the field.
        if !agents::is_listed(self.session.agent(), cx) {
            // Several at once (a worktree chat's messages that waited for its worktree)
            // come back together, with one note.
            if self.draft_back.is_none() {
                let name = self.session.agent().label();
                // A worktree chat keeps its agent: another one gets a chat of its own.
                self.session.note_error(if self.chat_worktree().is_some() {
                    format!("{name} is no longer among your agents. Add it again to send this.")
                } else {
                    format!(
                        "{name} is no longer among your agents. Add it again, or pick another one, to send this."
                    )
                });
            }
            self.attachments.extend(attachments);
            self.back_to_field(text, cx);
            cx.notify();
            return true;
        }
        self.ready.waiting.push((text.to_string(), attachments));
        if matches!(self.ready.missing, Some(Missing::Download { .. })) {
            self.start_download(cx);
        } else {
            self.get_ready(cx);
        }
        cx.notify();
        true
    }

    /// Downloads the build the chat's agent lacks (the card's Download).
    pub fn start_download(&mut self, cx: &mut Context<Self>) {
        let Some(Missing::Download { version, build }) = &self.ready.missing else {
            return;
        };
        let Some((folders, _)) = agents::places(cx) else {
            return;
        };
        self.ready.failed = None;
        self.ready.download = Some(install::start(
            &folders.cache,
            self.session.agent().as_str(),
            version,
            build,
            self.sign_in.signal.clone(),
        ));
        cx.notify();
    }

    /// Ends the download; it leaves nothing behind (the card's Stop). A
    /// message waiting for it keeps waiting: Download sends it once the build
    /// is there.
    pub fn stop_download(&mut self, cx: &mut Context<Self>) {
        if let Some(download) = self.ready.download.take() {
            download.stop();
        }
        cx.notify();
    }

    /// Asks the build's server for its size, for the card (nothing is
    /// downloaded).
    fn ask_size(&mut self, archive: String, cx: &mut Context<Self>) {
        if self.ready.size.is_some() || self.ready.sizing.is_some() {
            return;
        }
        let asked = cx.background_spawn(async move { http::size(&archive) });
        self.ready.sizing = Some(cx.spawn(async move |this, cx| {
            let size = asked.await;
            this.update(cx, |this, cx| {
                this.ready.sizing = None;
                this.ready.size = size;
                cx.notify();
            })
            .ok();
        }));
    }

    /// Looks again at what the agent lacks (the cards' Check Again and Try
    /// Again): a download that failed starts again.
    pub fn check_again(&mut self, cx: &mut Context<Self>) {
        if self.ready.failed.take().is_some()
            && matches!(self.ready.missing, Some(Missing::Download { .. }))
        {
            self.start_download(cx);
            return;
        }
        self.ready.missing = None;
        self.get_ready(cx);
        self.check_added(cx);
        cx.notify();
    }

    /// Applies what the download did, and notes the agent's first start.
    pub(super) fn pump_ready(&mut self, cx: &mut Context<Self>) {
        if let Some(outcome) = self.ready.download.as_ref().and_then(Download::outcome) {
            self.ready.download = None;
            match outcome {
                Outcome::Done(_) => {
                    // Its build is there now: how it starts, again.
                    self.ready.missing = None;
                    self.get_ready(cx);
                    self.check_added(cx);
                }
                Outcome::Failed(why) => self.ready.failed = Some(why),
                Outcome::Stopped => {}
            }
            cx.notify();
        } else if self.ready.download.is_some() {
            // Its progress.
            cx.notify();
        }
        // A session opened: the agent started on this machine.
        if !self.ready.noted
            && matches!(self.session.agent(), Agent::Added(_))
            && self.session.thread().session_id().is_some()
            && let Some((folders, _)) = agents::places(cx)
        {
            self.ready.noted = true;
            let id = self.session.agent().as_str().to_string();
            std::thread::spawn(move || prepare::note_started(&folders, &id));
        }
    }

    /// Whether a card says what the chat's added agent lacks.
    pub(super) fn offers_ready_card(&self) -> bool {
        matches!(self.session.agent(), Agent::Added(_))
            && (self.ready.missing.is_some() || self.ready.download.is_some())
    }

    /// The card that says what the chat's added agent lacks, and what to do.
    pub(super) fn render_ready_card(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let agent = self.session.agent();
        let name = agent.label();
        let website = website_of(self.ready.missing.as_ref());
        let this_computer = glint_theme::platform(cx).this_computer();
        let mut card = Card::new(&t);
        if let Some(download) = &self.ready.download {
            let (received, total) = download.progress();
            let version = match &self.ready.missing {
                Some(Missing::Download { version, .. }) => version.clone(),
                _ => String::new(),
            };
            let percent = total.map_or(0., |total| received as f32 / total.max(1) as f32 * 100.);
            let amount = match total {
                Some(total) => format!("{} of {} MB", received / MB, total.div_ceil(MB)),
                None => format!("{} MB", received / MB),
            };
            card = card
                .title(IconName::Download, format!("Downloading {name} {version}"))
                .child(Progress::new("agent-ready-progress").value(percent))
                .text(amount)
                .when_text(
                    !self.ready.waiting.is_empty(),
                    format!("Your message goes once {name} is ready."),
                )
                .button(
                    "Stop",
                    Button::new("agent-ready-stop")
                        .outline()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| this.stop_download(cx))),
                );
            return self.show(card, "agent-ready-download");
        }
        if let Some(why) = self.ready.failed.clone() {
            let card = card
                .failed()
                .title(IconName::CircleAlert, format!("Download {name}"))
                .error(why)
                .button(
                    "Try Again",
                    Button::new("agent-ready-try")
                        .primary()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| this.check_again(cx))),
                );
            return self.show(card, "agent-ready-failed");
        }
        let check_again = || {
            Button::new("agent-ready-check")
                .ghost()
                .small()
                .on_click(cx.listener(|this, _, _, cx| this.check_again(cx)))
        };
        let guide = |url: &'static str| {
            Button::new("agent-ready-guide")
                .primary()
                .size(ButtonSize::Sm)
                .icon(IconName::ExternalLink)
                .says(url)
                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(url)))
        };
        let missing = self.ready.missing.clone();
        let card = match missing {
            None => card,
            Some(Missing::Node) => card
                .title(IconName::Download, "Install Node.js".into())
                .text(format!(
                    "{name} runs through npx, which comes with Node.js. Node.js is not installed on {this_computer}."
                ))
                .button("Install Guide", guide(launch::NODE_GUIDE))
                .button("Check Again", check_again()),
            Some(Missing::Uv) => {
                let command = launch::uv_install_command(glint_theme::platform(cx));
                card.title(IconName::Download, "Install uv".into())
                    .text(format!(
                        "{name} runs through uvx, which comes with uv. uv is not installed on {this_computer}."
                    ))
                    .command(command, cx)
                    .button("Install Guide", guide(launch::UV_GUIDE))
                    .button(
                        "Run in Terminal",
                        Button::new("agent-ready-run")
                            .outline()
                            .small()
                            .says("Runs the command above in the terminal")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(super::AgentEvent::RunInTerminal {
                                    command: command.to_string(),
                                })
                            })),
                    )
                    .button("Check Again", check_again())
            }
            Some(Missing::Program { command, key, .. }) => card
                .title(IconName::Download, format!("Install {name}"))
                .text(format!("\"{command}\" ({key}) was not found."))
                .website(website, cx)
                .button("Check Again", check_again()),
            Some(Missing::NoBuild { system, .. }) => card
                .title(
                    IconName::CircleAlert,
                    format!(
                        "{name} has no build for {}",
                        system.unwrap_or_else(|| "this system".into())
                    ),
                )
                .text(format!(
                    "The ACP registry lists no build of {name} for {this_computer}."
                ))
                .website(website, cx),
            Some(Missing::Unpackable { format, .. }) => card
                .title(IconName::CircleAlert, format!("{name} cannot be unpacked"))
                .text(format!("Glint cannot unpack .{format} archives yet."))
                .website(website, cx),
            Some(Missing::Download { build, .. }) => {
                let file = build
                    .archive
                    .split(['?', '#'])
                    .next()
                    .and_then(|path| path.rsplit('/').next())
                    .unwrap_or_default()
                    .to_string();
                let host = http::host(&build.archive).unwrap_or_default();
                let size = self
                    .ready
                    .size
                    .map_or_else(|| "size unknown".to_string(), size_text);
                card.title(IconName::Download, format!("Download {name}"))
                    .text(format!("{name} needs a download: {file}, {size}, from {host}."))
                    .button(
                        "Download",
                        Button::new("agent-ready-download")
                            .primary()
                            .size(ButtonSize::Sm)
                            .icon(IconName::Download)
                            .on_click(cx.listener(|this, _, _, cx| this.start_download(cx))),
                    )
            }
            Some(Missing::Registry) => {
                let why = if self.ready.registry_off {
                    "The ACP registry is off (glint.agent.registry).".to_string()
                } else {
                    format!(
                        "Glint could not read the ACP registry: {}.",
                        self.ready
                            .registry_error
                            .as_ref()
                            .map_or_else(|| "no copy of it was read yet".into(), ToString::to_string)
                    )
                };
                let off = self.ready.registry_off;
                card.failed()
                    .title(IconName::CircleAlert, "The ACP registry".into())
                    .error(why)
                    .when_button(!off, "Try Again", || {
                        Button::new("agent-ready-try")
                            .primary()
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| this.check_again(cx)))
                    })
            }
            Some(Missing::NotInRegistry) => card
                .failed()
                .title(IconName::CircleAlert, format!("{name} is not in the ACP registry"))
                .error(format!(
                    "\"{}\" is no agent of the ACP registry. Give it a \"command\" in glint.agent.servers.{}.",
                    agent.as_str(),
                    agent.as_str()
                )),
            Some(Missing::Moved(moved)) => card
                .failed()
                .title(IconName::CircleAlert, format!("{name} moved"))
                .error(format!(
                    "{name} now comes from {moved} in the ACP registry. Add it again to use that."
                )),
        };
        let card = card.when_text(
            !self.ready.waiting.is_empty(),
            format!("Your message goes once {name} is ready."),
        );
        self.show(card, "agent-ready")
    }

    /// Draws `card` as `id`, and keeps what it says.
    fn show(&mut self, card: Card, id: &'static str) -> AnyElement {
        let mut said = card.said.clone();
        said.id = id;
        self.ready.said = Some(said);
        card.into_element(id)
    }
}

/// A size as the download card says it: "64 KB", "37.8 MB".
fn size_text(bytes: u64) -> String {
    if bytes < MB {
        format!("{} KB", bytes.div_ceil(1024))
    } else {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    }
}

/// The registry's page of the agent a card is about, when it gives one.
fn website_of(missing: Option<&Missing>) -> Option<String> {
    match missing? {
        Missing::Program { website, .. }
        | Missing::NoBuild { website, .. }
        | Missing::Unpackable { website, .. } => website.clone(),
        _ => None,
    }
}

/// A card above the field, laid out as the install card: a title with its
/// icon, a sentence or two, a command to copy, buttons.
pub(super) struct Card {
    theme: glint_theme::Theme,
    said: CardText,
    failed: bool,
    title: Option<(IconName, String)>,
    body: Vec<AnyElement>,
    buttons: Vec<AnyElement>,
}

impl Card {
    pub(super) fn new(theme: &glint_theme::Theme) -> Self {
        Self {
            theme: theme.clone(),
            said: CardText::default(),
            failed: false,
            title: None,
            body: Vec::new(),
            buttons: Vec::new(),
        }
    }

    fn failed(mut self) -> Self {
        self.failed = true;
        self
    }

    /// What the card says so far.
    pub(super) fn said(&self) -> &CardText {
        &self.said
    }

    pub(super) fn title(mut self, icon_name: IconName, title: String) -> Self {
        self.said.title = title.clone();
        self.title = Some((icon_name, title));
        self
    }

    pub(super) fn text(mut self, text: String) -> Self {
        self.said.lines.push(text.clone());
        let t = &self.theme;
        self.body.push(
            div()
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(text)
                .into_any_element(),
        );
        self
    }

    fn when_text(self, show: bool, text: String) -> Self {
        if show { self.text(text) } else { self }
    }

    pub(super) fn error(mut self, text: String) -> Self {
        self.said.lines.push(text.clone());
        let t = &self.theme;
        self.body.push(
            div()
                .text_size(t.font.ui_size_sm)
                .text_color(t.status.error)
                .child(text)
                .into_any_element(),
        );
        self
    }

    /// A row of its own: a server of a project card, a field of a question. `title` and
    /// `lines` are what tests read of it.
    pub(super) fn row(
        mut self,
        title: String,
        lines: Vec<String>,
        note: Option<String>,
        row: impl IntoElement,
    ) -> Self {
        self.said.lines.push(title);
        self.said.lines.extend(lines);
        self.said.lines.extend(note);
        self.body.push(row.into_any_element());
        self
    }

    fn child(mut self, child: impl IntoElement) -> Self {
        self.body.push(child.into_any_element());
        self
    }

    /// The command, in a box with Copy.
    fn command(mut self, command: &'static str, cx: &gpui_kit::App) -> Self {
        self.said.lines.push(command.to_string());
        self.body.push(
            glint_tools::ui::command_box("agent-ready-copy", "$", command, cx).into_any_element(),
        );
        self
    }

    /// A button labelled `label`, found in tests as
    /// `agent-ready-button-<label>`.
    pub(super) fn button(mut self, label: &'static str, button: Button) -> Self {
        self.said.buttons.push(label.to_string());
        self.buttons.push(
            div()
                .debug_selector(move || format!("agent-ready-button-{label}"))
                .child(button.label(label))
                .into_any_element(),
        );
        self
    }

    fn when_button(self, show: bool, label: &'static str, button: impl FnOnce() -> Button) -> Self {
        if show {
            self.button(label, button())
        } else {
            self
        }
    }

    /// The agent's page (the registry's `website`), when there is one.
    fn website(self, website: Option<String>, cx: &Context<AgentView>) -> Self {
        let Some(url) = website else {
            return self;
        };
        let shown = SharedString::from(url.clone());
        self.button(
            "Website",
            Button::new("agent-ready-website")
                .primary()
                .size(ButtonSize::Sm)
                .icon(IconName::ExternalLink)
                .says(shown)
                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
        )
    }

    pub(super) fn into_element(self, id: &'static str) -> AnyElement {
        let t = &self.theme;
        let color = if self.failed {
            t.status.error
        } else {
            t.accent.primary
        };
        glint_ui::Card::new(id)
            .debug_selector(move || id.into())
            .asks(color)
            .when_some(self.title, |card, (icon_name, title)| {
                card.title(icon(icon_name, px(14.), color), title)
            })
            .children(self.body)
            .actions(self.buttons)
            .into_any_element()
    }
}

use gpui_kit::prelude::FluentBuilder as _;
