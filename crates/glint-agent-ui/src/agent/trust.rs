//! An ACP agent's chat starts only in a folder the person trusts. Started by another program,
//! Gemini CLI, OpenCode and Copilot run a folder's own hooks or MCP servers, Qwen Code's way to
//! leave them out is not checked in its ACP mode, and nothing is known of Cursor's agent; Glint
//! cannot switch that off for each of them. So in a folder the person has not trusted such a chat
//! does not start its agent: not when the agent is picked, not for a message (it waits), not to
//! read a past chat back (it waits too). A card above the field says why, with Trust Folder; the
//! cards and the agent picker still pick Claude Code or Codex, which start in any folder. Trusting
//! the folder starts what waited at once.
//!
//! Whether the folder is trusted is asked in the background ([`acp::starts_in`]): the app's
//! rule reads files. Until it answers, an ACP agent waits as it does in an untrusted folder,
//! without the card.

use std::path::{Path, PathBuf};

use glint_agent::{Agent, acp};
use glint_kit::button::Button;
use glint_ui::IconName;
use gpui_kit::{AnyElement, AppContext as _, Context, Task};

use super::ready::{Card, CardText};
use super::{AgentEvent, AgentView};

/// Whether the chat's folder lets its ACP agent start, and what waits for it.
#[derive(Default)]
pub(super) struct FolderTrust {
    /// The folder last asked about, and whether an ACP agent may start there.
    answer: Option<(PathBuf, bool)>,
    /// Asking about this folder, in the background.
    asking: Option<(PathBuf, Task<()>)>,
    /// The chat's agent is got ready once the folder is trusted, as a picked agent is.
    prepare: bool,
    /// A past chat that comes back once the folder is trusted: its agent and its session.
    reopen: Option<(Agent, String)>,
    /// What the card said when it was last drawn.
    said: Option<CardText>,
}

impl FolderTrust {
    /// The answer for `folder`, once known.
    fn answer_for(&self, folder: &Path) -> Option<bool> {
        self.answer
            .as_ref()
            .filter(|(asked, _)| asked == folder)
            .map(|(_, trusted)| *trusted)
    }
}

impl AgentView {
    /// What the card about the chat's folder trust says, as last drawn; `None` when there is
    /// no card (tests).
    pub fn trust_card(&self) -> Option<&CardText> {
        self.trust
            .said
            .as_ref()
            .filter(|_| self.offers_trust_card())
    }

    /// Whether `agent` may start in the chat's folder now: any agent but an ACP one, and an ACP
    /// one once the folder is known to be trusted. Otherwise the folder is asked about in the
    /// background (again, if it was untrusted: it may have been trusted in another window),
    /// and the answer is `false`.
    pub(super) fn may_start(&mut self, agent: Agent, cx: &mut Context<Self>) -> bool {
        if !agent.speaks_acp() || acp::starts_anywhere() {
            return true;
        }
        match self.trust.answer_for(self.session.cwd()) {
            Some(true) => true,
            Some(false) => {
                self.ask_trust(true, cx);
                false
            }
            None => {
                self.ask_trust(false, cx);
                false
            }
        }
    }

    /// Gets the chat's agent ready (Codex lists its models, an ACP agent shakes hands), or
    /// once the folder is trusted.
    pub(super) fn prepare_agent(&mut self, cx: &mut Context<Self>) {
        self.read_skills(cx);
        if self.may_start(self.session.agent(), cx) {
            self.session.prepare();
        } else {
            self.trust.prepare = true;
        }
    }

    /// Asks whether the chat's folder is trusted when its agent is an ACP one, so the card
    /// shows before anything is sent.
    pub(super) fn check_trust(&mut self, cx: &mut Context<Self>) {
        if self.session.agent().speaks_acp()
            && !acp::starts_anywhere()
            && self.trust.answer_for(self.session.cwd()).is_none()
        {
            self.ask_trust(false, cx);
        }
    }

    /// Holds the past chat `id` of `agent` until the folder is trusted, when reading it back
    /// (which starts the agent) may not happen now. The chat becomes that agent's, and keeps
    /// the conversation for the next save. `false`: it may be read back now.
    pub(super) fn hold_reopen(&mut self, agent: Agent, id: &str, cx: &mut Context<Self>) -> bool {
        if self.may_start(agent, cx) {
            return false;
        }
        if agent != self.session.agent() && self.is_blank() {
            self.switch_agent(agent, false, cx);
        }
        self.trust.reopen = Some((agent, id.to_string()));
        cx.notify();
        true
    }

    /// The session of the past chat that waits for the folder's trust, if it is `agent`'s.
    pub(super) fn reopen_waiting(&self, agent: Agent) -> Option<&str> {
        self.trust
            .reopen
            .as_ref()
            .filter(|(waiting, _)| *waiting == agent)
            .map(|(_, id)| id.as_str())
    }

    /// Whether a past chat waits for the folder's trust: the chat holds it, so it is not blank.
    pub(super) fn reopen_pending(&self) -> bool {
        self.trust.reopen.is_some()
    }

    /// Forgets what waited for the last agent (another one was picked). The answer stays:
    /// it is the folder's.
    pub(super) fn forget_trust_waits(&mut self) {
        self.trust.prepare = false;
        self.trust.reopen = None;
        self.trust.said = None;
    }

    /// Asks again whether the chat's folder is trusted (Trust Folder): what waited starts once
    /// it is.
    pub(super) fn ask_trust_again(&mut self, cx: &mut Context<Self>) {
        self.trust.answer = None;
        if self.session.agent().speaks_acp() || self.trust.reopen.is_some() {
            self.ask_trust(true, cx);
        }
    }

    /// Asks in the background whether an ACP agent may start in the chat's folder. `fresh`:
    /// even while it is being asked (the answer under way may be older than a trust).
    fn ask_trust(&mut self, fresh: bool, cx: &mut Context<Self>) {
        let folder = self.session.cwd().to_path_buf();
        if !fresh
            && self
                .trust
                .asking
                .as_ref()
                .is_some_and(|(asked, _)| *asked == folder)
        {
            return;
        }
        let asked = folder.clone();
        let answer = cx.background_spawn(async move { acp::starts_in(&asked) });
        let asked = folder.clone();
        let task = cx.spawn(async move |this, cx| {
            let trusted = answer.await;
            this.update(cx, |this, cx| this.trust_answered(asked, trusted, cx))
                .ok();
        });
        self.trust.asking = Some((folder, task));
    }

    /// The folder `folder` is trusted, or not: what waited for it starts.
    fn trust_answered(&mut self, folder: PathBuf, trusted: bool, cx: &mut Context<Self>) {
        if self
            .trust
            .asking
            .as_ref()
            .is_some_and(|(asked, _)| *asked == folder)
        {
            self.trust.asking = None;
        }
        // The chat moved meanwhile (into its worktree): that folder is asked when it matters.
        if folder != self.session.cwd() {
            return;
        }
        self.trust.answer = Some((folder, trusted));
        if trusted {
            self.start_what_waited(cx);
        }
        cx.notify();
    }

    /// Starts what waited for the folder's trust: the agent got ready, a past chat read back,
    /// then the messages sent meanwhile (after the past chat, which they continue).
    fn start_what_waited(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.trust.prepare) && self.session.agent().speaks_acp() {
            self.session.prepare();
        }
        if let Some((agent, id)) = self.trust.reopen.take() {
            // The messages go once it is back (see `load_acp_thread`).
            self.load_acp_thread(agent, &id, cx);
            return;
        }
        self.send_waiting(cx);
    }

    /// Sends the messages that waited for the agent: now, or once an added agent is ready.
    pub(super) fn send_waiting(&mut self, cx: &mut Context<Self>) {
        if self.ready.waiting.is_empty() {
            return;
        }
        if !self.session.can_start() {
            // An added agent whose start is not known yet: they go once it is.
            self.get_ready(cx);
            return;
        }
        // Each with its own attachments; what the field holds for the next message stays.
        let field = std::mem::take(&mut self.attachments);
        for (text, attachments) in std::mem::take(&mut self.ready.waiting) {
            self.attachments = attachments;
            self.send(&text, cx);
        }
        self.attachments = field;
    }

    /// Whether the card says the chat's ACP agent waits for the folder's trust.
    pub(super) fn offers_trust_card(&self) -> bool {
        let waits = self.session.agent().speaks_acp() || self.trust.reopen.is_some();
        waits && self.trust.answer_for(self.session.cwd()) == Some(false)
    }

    /// The card that says why the chat's ACP agent does not start here, with Trust Folder.
    pub(super) fn render_trust_card(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let agent = self
            .trust
            .reopen
            .as_ref()
            .map_or(self.session.agent(), |(agent, _)| *agent);
        let folder = self
            .root
            .as_deref()
            .unwrap_or(self.session.cwd())
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        // What waits, each said: the field is empty and the thread shows neither.
        let mut waiting = Vec::new();
        if self.trust.reopen.is_some() {
            waiting.push(glint_l10n::tr!(
                locale,
                "This chat comes back once you trust this folder."
            ));
        }
        if !self.ready.waiting.is_empty() {
            waiting.push(glint_l10n::tr!(
                locale,
                "Your message goes once you trust this folder."
            ));
        }
        let mut card = Card::new(&t)
            .title(
                IconName::Lock,
                glint_l10n::tr!(locale, "Do you trust the authors of {folder}?", folder = folder),
            )
            .text(glint_l10n::tr!(
                locale,
                "{agent} can run this folder's hooks and servers, so it starts only in a trusted folder.",
                agent = agent.label()
            ));
        for waiting in waiting {
            card = card.text(waiting.to_string());
        }
        let card = card
            .text(
                glint_l10n::tr!(
                    locale,
                    "To work here without trusting it, pick Claude Code or Codex."
                )
                .to_string(),
            )
            .button(
                glint_l10n::tr!(locale, "Trust Folder"),
                Button::new("agent-trust-folder")
                    .primary()
                    .small()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(AgentEvent::TrustFolder))),
            );
        let mut said = card.said().clone();
        said.id = "agent-trust";
        self.trust.said = Some(said);
        card.into_element("agent-trust")
    }

    /// Shows the chat's folder as untrusted, as if the chat had asked (screenshots: no trust
    /// rule is given there, so every folder counts as trusted).
    pub fn show_untrusted(&mut self, cx: &mut Context<Self>) {
        self.trust.answer = Some((self.session.cwd().to_path_buf(), false));
        cx.notify();
    }
}
