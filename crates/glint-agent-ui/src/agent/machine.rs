//! A chat whose agent runs on another machine: how a task chat starts there, which machine it is,
//! and whether that one was lost.

use std::path::Path;

use glint_agent::remote::Remote;
use gpui_kit::Context;

use super::AgentView;

impl AgentView {
    /// Starts this blank chat on a task on another machine: its agent runs there, in `remote.cwd`,
    /// and `prompt` goes as the person's first message. `folder` is the chat's folder here: the
    /// mirror of the project's folder there, which the files the chat names are under. A chat that
    /// holds something already is left alone: `false`.
    pub fn start_remote_task(
        &mut self,
        folder: &Path,
        remote: Remote,
        prompt: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.holds_nothing() || self.has_worktree() {
            return false;
        }
        if !self.session.set_folder(folder, None) {
            return false;
        }
        self.session.set_remote(Some(remote));
        // An agent there cannot reach Glint's own MCP server here.
        self.refresh_mcp_now(cx);
        self.send(prompt, cx);
        cx.notify();
        true
    }

    /// Takes up, in this blank chat, a task's agent that went on in its session on a machine paired
    /// by code while Glint was closed: what it wrote since comes in, then the rest live. `false`
    /// when the chat holds something already.
    pub fn take_up_remote_task(
        &mut self,
        folder: &Path,
        remote: Remote,
        note: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.holds_nothing() || self.has_worktree() {
            return false;
        }
        if !self.session.set_folder(folder, None) {
            return false;
        }
        self.session.set_remote(Some(remote));
        // An agent there cannot reach Glint's own MCP server here.
        self.refresh_mcp_now(cx);
        let taken = self.session.take_up(note, std::time::Instant::now());
        cx.notify();
        taken
    }

    /// This chat's history as the handoff to another agent carries it, for a task moved to another
    /// machine: the whole transcript is written to its file off the main thread, and the history
    /// names it. `None` for a chat that holds nothing.
    pub fn handoff_history(&self, cx: &gpui_kit::App) -> Option<String> {
        if self.holds_nothing() {
            return None;
        }
        let id = self
            .session
            .session_id()
            .map(str::to_string)
            .unwrap_or_else(|| {
                let millis = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |since| since.as_millis());
                format!("moved-{millis}")
            });
        let file = glint_agent::handoff::file_in(&glint_agent::handoff::folder(), &id);
        let product = self.session.agent().product();
        let entries = self.session.thread().entries();
        let history = glint_agent::handoff::prepare(entries, product, &file).history;
        let transcript = glint_agent::handoff::transcript(entries, product, "Chat");
        cx.background_executor()
            .spawn(async move {
                if let Err(error) = glint_agent::handoff::write(&file, &transcript) {
                    log::warn!("agent chat: the moved chat was not written: {error}");
                }
            })
            .detach();
        Some(history)
    }

    /// Puts a moved task's history in front of this chat's first message, once.
    pub fn carry_history(&mut self, history: String) {
        self.session.carry_history(history);
    }

    /// Signs this blank chat's profile in on another machine: the sign-in runs there, its page
    /// opens here. `false` when the chat holds something already.
    pub fn sign_in_there(&mut self, remote: Remote, cx: &mut Context<Self>) -> bool {
        if !self.holds_nothing() {
            return false;
        }
        self.session.set_remote(Some(remote));
        // An agent there cannot reach Glint's own MCP server here.
        self.refresh_mcp_now(cx);
        self.start_sign_in(glint_agent::auth::LoginMethod::Claude, cx);
        true
    }

    /// Sets this chat to run its agent on another machine without starting it: the first message
    /// starts the agent there.
    pub fn set_machine(&mut self, remote: Remote, cx: &mut Context<Self>) {
        self.session.set_remote(Some(remote));
        // An agent there cannot reach Glint's own MCP server here.
        self.refresh_mcp_now(cx);
        cx.notify();
    }

    /// The other machine the chat's agent runs on, if it runs on one.
    pub fn remote(&self) -> Option<&Remote> {
        self.session.remote()
    }

    /// The name of that machine ("Home PC").
    pub fn machine_name(&self) -> Option<&str> {
        self.session.remote().map(|remote| remote.name.as_str())
    }

    /// Whether the connection to that machine was lost (its `ssh` ended): the runner waits
    /// for the machine and goes on in a new chat.
    pub fn lost_machine(&self) -> bool {
        self.session.lost_machine()
    }
}
